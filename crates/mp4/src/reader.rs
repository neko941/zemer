//! The movie header, sample tables and fragments of an ISO base media file.

use std::collections::HashMap;
use std::io::{self, Read, Seek, SeekFrom};

use zemer_core::{AudioError, Metadata};

use crate::boxes::{Children, Cursor, FileBox, find, find_path, read_file_box, skip_file_box};
use crate::meta::{Tags, read_meta};

/// The largest `moov` or `moof` box read into memory.
const MAX_HEADER_BOX: u64 = 128 * 1024 * 1024;
/// The most samples one track may hold.
const MAX_SAMPLES: usize = 1 << 27;
/// The largest single sample read.
const MAX_SAMPLE_SIZE: u32 = 64 * 1024 * 1024;

/// The codec of an audio track, from its sample entry.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AudioCodec {
    /// MPEG-4 or MPEG-2 AAC (`mp4a` with an AAC object type indication).
    Aac {
        /// The `objectTypeIndication` of the decoder configuration: 0x40 for
        /// MPEG-4 audio, 0x66 to 0x68 for MPEG-2 AAC.
        object_type_indication: u8,
        /// The decoder-specific information: an MPEG-4 AudioSpecificConfig.
        decoder_config: Vec<u8>,
    },
    /// MPEG-1 or MPEG-2 audio layers 1 to 3 (`mp4a` with indication 0x69 or
    /// 0x6B, or `.mp3`).
    MpegAudio,
    /// Apple Lossless (`alac`), with its magic cookie.
    Alac(Vec<u8>),
    /// FLAC (`fLaC`).
    Flac,
    /// Opus (`Opus`).
    Opus,
    /// AC-3 (`ac-3`).
    Ac3,
    /// Enhanced AC-3 (`ec-3`).
    Eac3,
    /// Any other sample entry type.
    Other([u8; 4]),
}

impl AudioCodec {
    /// A short lowercase name for reports, such as `aac` or `alac`.
    pub fn name(&self) -> String {
        match self {
            Self::Aac { .. } => "aac".to_owned(),
            Self::MpegAudio => "mpeg-audio".to_owned(),
            Self::Alac(_) => "alac".to_owned(),
            Self::Flac => "flac".to_owned(),
            Self::Opus => "opus".to_owned(),
            Self::Ac3 => "ac-3".to_owned(),
            Self::Eac3 => "e-ac-3".to_owned(),
            Self::Other(fourcc) => String::from_utf8_lossy(fourcc).trim().to_owned(),
        }
    }
}

/// Where a sample's bytes are and how long it plays.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Sample {
    pub offset: u64,
    pub size: u32,
    /// Duration in the track's timescale.
    pub duration: u32,
}

/// Encoder delay and valid length, in output sample frames.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Gapless {
    /// Leading frames to drop.
    pub priming: u64,
    /// Frames to keep after the priming, when known.
    pub length: Option<u64>,
}

/// One audio (`soun`) track.
#[derive(Clone, Debug)]
pub struct AudioTrack {
    pub id: u32,
    /// Units per second of sample durations and of the media duration.
    pub timescale: u32,
    /// Media duration in the timescale, from `mdhd`.
    pub duration: u64,
    pub codec: AudioCodec,
    /// Sample rate from the sample entry, or the timescale when the entry
    /// gives none.
    pub sample_rate: u32,
    /// Channel count from the sample entry.
    pub channels: u16,
    /// Sample size in bits from the sample entry; 16 for most lossy codecs.
    pub bits_per_sample: u16,
    /// ISO 639-2 language code from `mdhd`, such as `eng` or `und`.
    pub language: String,
    samples: Vec<Sample>,
    /// The first non-empty edit: media start time in the track timescale
    /// and segment duration in the movie timescale.
    edit: Option<(u64, u64)>,
    movie_timescale: u32,
    itunes_smpb: Option<(u64, u64, u64)>,
}

impl AudioTrack {
    /// The track's samples in decoding order.
    pub fn samples(&self) -> &[Sample] {
        &self.samples
    }

    /// The sum of the sample durations, in the track timescale.
    pub fn total_duration(&self) -> u64 {
        self.samples
            .iter()
            .map(|sample| u64::from(sample.duration))
            .sum()
    }

    /// Frames to trim for gapless playback at `output_rate`, from the edit
    /// list, or from the `iTunSMPB` tag when the file has no edit.
    pub fn gapless(&self, output_rate: u32) -> Option<Gapless> {
        if let Some((media_time, segment)) = self.edit {
            if self.timescale == 0 || self.movie_timescale == 0 {
                return None;
            }
            let priming = rescale(media_time, self.timescale, output_rate);
            let length = (segment > 0).then(|| rescale(segment, self.movie_timescale, output_rate));
            return Some(Gapless { priming, length });
        }
        self.itunes_smpb.map(|(priming, _padding, length)| Gapless {
            priming,
            length: Some(length),
        })
    }
}

fn rescale(value: u64, from: u32, to: u32) -> u64 {
    ((u128::from(value) * u128::from(to) + u128::from(from) / 2) / u128::from(from)) as u64
}

/// Reader of the audio tracks of an ISO base media file.
pub struct Mp4Reader<R> {
    input: R,
    major_brand: Option<[u8; 4]>,
    tracks: Vec<AudioTrack>,
    metadata: Metadata,
    fragmented: bool,
}

/// Per-track defaults from `trex`, used by fragments.
#[derive(Clone, Copy, Default)]
struct TrackDefaults {
    duration: u32,
    size: u32,
}

impl<R: Read + Seek> Mp4Reader<R> {
    /// Reads the file's top-level boxes, the movie header and any movie
    /// fragments. Sample data is read later, on request.
    pub fn new(mut input: R) -> Result<Self, AudioError> {
        input.seek(SeekFrom::Start(0))?;
        let mut major_brand = None;
        let mut moov = None;
        let mut moofs: Vec<(u64, Vec<u8>)> = Vec::new();
        let mut first = true;
        while let Some(file_box) = read_file_box(&mut input)? {
            if first
                && !matches!(
                    &file_box.kind,
                    b"ftyp" | b"moov" | b"free" | b"skip" | b"wide" | b"mdat"
                )
            {
                return Err(AudioError::InvalidFormat("not an MP4 file"));
            }
            first = false;
            match &file_box.kind {
                b"ftyp" => {
                    let body = read_body(&mut input, &file_box, 4096)?;
                    if body.len() >= 4 {
                        major_brand = Some([body[0], body[1], body[2], body[3]]);
                    }
                }
                b"moov" if moov.is_none() => {
                    moov = Some(read_body(&mut input, &file_box, MAX_HEADER_BOX)?)
                }
                b"moof" => moofs.push((
                    file_box.start,
                    read_body(&mut input, &file_box, MAX_HEADER_BOX)?,
                )),
                _ => {}
            }
            if !skip_file_box(&mut input, &file_box)? {
                break;
            }
        }
        let moov = moov.ok_or(AudioError::InvalidFormat(
            "MP4 file has no movie header (moov)",
        ))?;
        let movie_timescale = match find(&moov, b"mvhd")? {
            Some(mvhd) => {
                let mut cursor = Cursor::new(mvhd);
                let (version, _) = cursor.version_flags()?;
                cursor.skip(if version == 1 { 16 } else { 8 })?;
                cursor.u32()?
            }
            None => 0,
        };
        let mut defaults = HashMap::new();
        if let Some(mvex) = find(&moov, b"mvex")? {
            for child in Children::new(mvex) {
                let (kind, body) = child?;
                if &kind == b"trex" {
                    let mut cursor = Cursor::new(body);
                    cursor.version_flags()?;
                    let track_id = cursor.u32()?;
                    cursor.u32()?;
                    let duration = cursor.u32()?;
                    let size = cursor.u32()?;
                    defaults.insert(track_id, TrackDefaults { duration, size });
                }
            }
        }
        let tags = match find_path(&moov, &[b"udta", b"meta"])? {
            Some(meta) => read_meta(meta).unwrap_or_default(),
            None => match find(&moov, b"meta")? {
                Some(meta) => read_meta(meta).unwrap_or_default(),
                None => Tags::default(),
            },
        };
        let mut tracks = Vec::new();
        for child in Children::new(&moov) {
            let (kind, trak) = child?;
            if &kind == b"trak" {
                if let Some(track) = read_track(trak, movie_timescale, tags.itunes_smpb)? {
                    tracks.push(track);
                }
            }
        }
        let fragmented = !moofs.is_empty();
        for (start, moof) in &moofs {
            read_fragment(*start, moof, &mut tracks, &defaults)?;
        }
        if tracks.is_empty() {
            return Err(AudioError::Unsupported("MP4 file has no audio track"));
        }
        Ok(Self {
            input,
            major_brand,
            tracks,
            metadata: tags.metadata,
            fragmented,
        })
    }

    /// The major brand from `ftyp`, such as `M4A ` or `isom`.
    pub fn major_brand(&self) -> Option<[u8; 4]> {
        self.major_brand
    }

    /// Whether the samples came from movie fragments (`moof`).
    pub fn is_fragmented(&self) -> bool {
        self.fragmented
    }

    /// The audio tracks, in file order.
    pub fn tracks(&self) -> &[AudioTrack] {
        &self.tracks
    }

    /// Tags and cover art from the movie's `ilst`.
    pub fn metadata(&self) -> &Metadata {
        &self.metadata
    }

    /// Reads sample `sample` of track `track` into `buf`, replacing its
    /// contents. Returns `false` past the last sample.
    pub fn read_sample(
        &mut self,
        track: usize,
        sample: usize,
        buf: &mut Vec<u8>,
    ) -> Result<bool, AudioError> {
        let Some(found) = self
            .tracks
            .get(track)
            .and_then(|track| track.samples.get(sample))
            .copied()
        else {
            return Ok(false);
        };
        if found.size > MAX_SAMPLE_SIZE {
            return Err(AudioError::InvalidData("MP4 sample is too large"));
        }
        buf.clear();
        buf.resize(found.size as usize, 0);
        self.input.seek(SeekFrom::Start(found.offset))?;
        self.input.read_exact(buf).map_err(|error| {
            if error.kind() == io::ErrorKind::UnexpectedEof {
                AudioError::InvalidData("MP4 sample runs past the end of the file")
            } else {
                error.into()
            }
        })?;
        Ok(true)
    }

    pub fn into_inner(self) -> R {
        self.input
    }
}

fn read_body<R: Read + Seek>(
    input: &mut R,
    file_box: &FileBox,
    limit: u64,
) -> Result<Vec<u8>, AudioError> {
    let end = match file_box.end {
        Some(end) => end,
        None => input.seek(SeekFrom::End(0))?,
    };
    let len = end.saturating_sub(file_box.body);
    if len > limit {
        return Err(AudioError::Unsupported("MP4 header box is too large"));
    }
    input.seek(SeekFrom::Start(file_box.body))?;
    let mut body = Vec::new();
    body.try_reserve_exact(len as usize)
        .map_err(|_| AudioError::InvalidData("MP4 header box is too large"))?;
    input.by_ref().take(len).read_to_end(&mut body)?;
    if (body.len() as u64) < len {
        return Err(AudioError::InvalidData(
            "MP4 box runs past the end of the file",
        ));
    }
    Ok(body)
}

/// Reads a `trak` box. Returns `None` for tracks that are not audio.
fn read_track(
    trak: &[u8],
    movie_timescale: u32,
    itunes_smpb: Option<(u64, u64, u64)>,
) -> Result<Option<AudioTrack>, AudioError> {
    let Some(mdia) = find(trak, b"mdia")? else {
        return Ok(None);
    };
    match find(mdia, b"hdlr")? {
        Some(hdlr) if hdlr.len() >= 12 && &hdlr[8..12] == b"soun" => {}
        _ => return Ok(None),
    }
    let id = match find(trak, b"tkhd")? {
        Some(tkhd) => {
            let mut cursor = Cursor::new(tkhd);
            let (version, _) = cursor.version_flags()?;
            cursor.skip(if version == 1 { 16 } else { 8 })?;
            cursor.u32()?
        }
        None => 0,
    };
    let mdhd =
        find(mdia, b"mdhd")?.ok_or(AudioError::InvalidData("MP4 track has no media header"))?;
    let mut cursor = Cursor::new(mdhd);
    let (version, _) = cursor.version_flags()?;
    let (timescale, duration) = if version == 1 {
        cursor.skip(16)?;
        (cursor.u32()?, cursor.u64()?)
    } else {
        cursor.skip(8)?;
        (cursor.u32()?, u64::from(cursor.u32()?))
    };
    let language = cursor
        .u16()
        .map(decode_language)
        .unwrap_or_else(|_| "und".to_owned());
    if timescale == 0 {
        return Err(AudioError::InvalidData("MP4 track timescale is zero"));
    }
    let stbl = find_path(mdia, &[b"minf", b"stbl"])?
        .ok_or(AudioError::InvalidData("MP4 track has no sample table"))?;
    let stsd = find(stbl, b"stsd")?.ok_or(AudioError::InvalidData(
        "MP4 track has no sample description",
    ))?;
    let entry = read_sample_entry(stsd)?;
    let samples = read_sample_table(stbl)?;
    let edit = match find_path(trak, &[b"edts", b"elst"])? {
        Some(elst) => read_edit(elst)?,
        None => None,
    };
    Ok(Some(AudioTrack {
        id,
        timescale,
        duration,
        codec: entry.codec,
        sample_rate: if entry.sample_rate > 0 {
            entry.sample_rate
        } else {
            timescale
        },
        channels: entry.channels,
        bits_per_sample: entry.bits_per_sample,
        language,
        samples,
        edit,
        movie_timescale,
        itunes_smpb,
    }))
}

fn decode_language(packed: u16) -> String {
    let letters: String = [10, 5, 0]
        .iter()
        .map(|shift| (((packed >> shift) & 0x1f) as u8 + 0x60) as char)
        .collect();
    if letters.chars().all(|letter| letter.is_ascii_lowercase()) {
        letters
    } else {
        "und".to_owned()
    }
}

struct SampleEntry {
    codec: AudioCodec,
    sample_rate: u32,
    channels: u16,
    bits_per_sample: u16,
}

fn read_sample_entry(stsd: &[u8]) -> Result<SampleEntry, AudioError> {
    let mut cursor = Cursor::new(stsd);
    cursor.version_flags()?;
    let count = cursor.u32()?;
    if count == 0 {
        return Err(AudioError::InvalidData("MP4 sample description is empty"));
    }
    let (kind, entry) = Children::new(cursor.rest())
        .next()
        .ok_or(AudioError::InvalidData("MP4 sample description is empty"))??;
    let mut cursor = Cursor::new(entry);
    cursor.skip(8)?; // reserved and data reference index
    let version = cursor.u16()?;
    cursor.skip(6)?; // revision and vendor
    let mut channels = cursor.u16()?;
    let bits_per_sample = cursor.u16()?;
    cursor.skip(4)?; // compression id and packet size
    let mut sample_rate = cursor.u32()? >> 16;
    match version {
        1 => cursor.skip(16)?,
        2 => {
            cursor.skip(4)?;
            sample_rate = f64::from_bits(cursor.u64()?) as u32;
            channels = cursor.u32()? as u16;
            cursor.skip(20)?;
        }
        _ => {}
    }
    let children = cursor.rest();
    let codec = match &kind {
        b"mp4a" => {
            let esds = match find(children, b"esds")? {
                Some(esds) => Some(esds),
                None => match find(children, b"wave")? {
                    Some(wave) => find(wave, b"esds")?,
                    None => None,
                },
            };
            match esds {
                Some(esds) => read_esds(esds)?,
                None => AudioCodec::Other(kind),
            }
        }
        b".mp3" => AudioCodec::MpegAudio,
        b"alac" => {
            let cookie = find(children, b"alac")?
                .map(<[u8]>::to_vec)
                .unwrap_or_default();
            AudioCodec::Alac(cookie)
        }
        b"fLaC" => AudioCodec::Flac,
        b"Opus" => AudioCodec::Opus,
        b"ac-3" => AudioCodec::Ac3,
        b"ec-3" => AudioCodec::Eac3,
        _ => AudioCodec::Other(kind),
    };
    Ok(SampleEntry {
        codec,
        sample_rate,
        channels,
        bits_per_sample,
    })
}

/// Reads a descriptor tag and its variable-length size.
fn read_descriptor<'a>(cursor: &mut Cursor<'a>) -> Result<(u8, &'a [u8]), AudioError> {
    let tag = cursor.u8()?;
    let mut len = 0_usize;
    for _ in 0..4 {
        let byte = cursor.u8()?;
        len = (len << 7) | usize::from(byte & 0x7f);
        if byte & 0x80 == 0 {
            break;
        }
    }
    // Some writers give a length past the end of esds; keep what is there.
    let len = len.min(cursor.remaining());
    Ok((tag, cursor.bytes(len)?))
}

fn read_esds(esds: &[u8]) -> Result<AudioCodec, AudioError> {
    let mut cursor = Cursor::new(esds);
    cursor.version_flags()?;
    let (tag, es) = read_descriptor(&mut cursor)?;
    if tag != 0x03 {
        return Err(AudioError::InvalidData("MP4 esds has no ES descriptor"));
    }
    let mut cursor = Cursor::new(es);
    cursor.u16()?; // ES_ID
    let flags = cursor.u8()?;
    if flags & 0x80 != 0 {
        cursor.u16()?;
    }
    if flags & 0x40 != 0 {
        let len = cursor.u8()?;
        cursor.skip(usize::from(len))?;
    }
    if flags & 0x20 != 0 {
        cursor.u16()?;
    }
    while cursor.remaining() > 0 {
        let (tag, body) = read_descriptor(&mut cursor)?;
        if tag != 0x04 {
            continue;
        }
        let mut config = Cursor::new(body);
        let object_type_indication = config.u8()?;
        config.skip(12)?; // stream type, buffer size and bitrates
        let mut decoder_config = Vec::new();
        while config.remaining() > 0 {
            let (tag, body) = read_descriptor(&mut config)?;
            if tag == 0x05 {
                decoder_config = body.to_vec();
                break;
            }
        }
        return Ok(match object_type_indication {
            0x40 | 0x66..=0x68 => AudioCodec::Aac {
                object_type_indication,
                decoder_config,
            },
            0x69 | 0x6b => AudioCodec::MpegAudio,
            0xa5 => AudioCodec::Ac3,
            0xa6 => AudioCodec::Eac3,
            _ => AudioCodec::Other(*b"mp4a"),
        });
    }
    Err(AudioError::InvalidData(
        "MP4 esds has no decoder configuration",
    ))
}

fn read_edit(elst: &[u8]) -> Result<Option<(u64, u64)>, AudioError> {
    let mut cursor = Cursor::new(elst);
    let (version, _) = cursor.version_flags()?;
    let count = cursor.u32()?;
    for _ in 0..count {
        let (segment, media_time) = if version == 1 {
            (cursor.u64()?, cursor.u64()? as i64)
        } else {
            (u64::from(cursor.u32()?), i64::from(cursor.u32()? as i32))
        };
        cursor.u32()?; // media rate
        if media_time >= 0 {
            return Ok(Some((media_time as u64, segment)));
        }
    }
    Ok(None)
}

fn read_sample_table(stbl: &[u8]) -> Result<Vec<Sample>, AudioError> {
    let sizes = read_sizes(stbl)?;
    let offsets = read_chunk_offsets(stbl)?;
    let durations = read_durations(stbl, sizes.len())?;
    let mut samples = Vec::new();
    samples
        .try_reserve_exact(sizes.len())
        .map_err(|_| AudioError::InvalidData("MP4 sample table is too large"))?;
    let stsc = match find(stbl, b"stsc")? {
        Some(stsc) => stsc,
        None if sizes.is_empty() => return Ok(samples),
        None => {
            return Err(AudioError::InvalidData(
                "MP4 track has no sample-to-chunk table",
            ));
        }
    };
    let mut cursor = Cursor::new(stsc);
    cursor.version_flags()?;
    let entries = cursor.u32()? as usize;
    let mut runs = Vec::new();
    for _ in 0..entries.min(cursor.remaining() / 12) {
        let first_chunk = cursor.u32()?;
        let per_chunk = cursor.u32()?;
        cursor.u32()?;
        if first_chunk == 0 {
            return Err(AudioError::InvalidData(
                "MP4 sample-to-chunk table is invalid",
            ));
        }
        runs.push((first_chunk as usize - 1, per_chunk as usize));
    }
    let mut next = 0_usize;
    for (index, &(first, per_chunk)) in runs.iter().enumerate() {
        let last = runs
            .get(index + 1)
            .map_or(offsets.len(), |&(first, _)| first)
            .min(offsets.len());
        for &chunk_offset in offsets.get(first..last).unwrap_or(&[]) {
            let mut offset = chunk_offset;
            for _ in 0..per_chunk {
                let Some(&size) = sizes.get(next) else {
                    return Ok(samples);
                };
                samples.push(Sample {
                    offset,
                    size,
                    duration: durations[next],
                });
                offset = offset
                    .checked_add(u64::from(size))
                    .ok_or(AudioError::InvalidData("MP4 sample offset overflows"))?;
                next += 1;
            }
        }
    }
    Ok(samples)
}

fn read_sizes(stbl: &[u8]) -> Result<Vec<u32>, AudioError> {
    if let Some(stsz) = find(stbl, b"stsz")? {
        let mut cursor = Cursor::new(stsz);
        cursor.version_flags()?;
        let constant = cursor.u32()?;
        let count = cursor.u32()? as usize;
        check_count(count)?;
        if constant != 0 {
            return Ok(vec![constant; count]);
        }
        if cursor.remaining() / 4 < count {
            return Err(AudioError::InvalidData(
                "MP4 sample size table is truncated",
            ));
        }
        return (0..count).map(|_| cursor.u32()).collect();
    }
    if let Some(stz2) = find(stbl, b"stz2")? {
        let mut cursor = Cursor::new(stz2);
        cursor.version_flags()?;
        cursor.skip(3)?;
        let field = cursor.u8()?;
        let count = cursor.u32()? as usize;
        check_count(count)?;
        let data = cursor.rest();
        return match field {
            4 if data.len() * 2 >= count => Ok((0..count)
                .map(|index| {
                    u32::from((data[index / 2] >> if index % 2 == 0 { 4 } else { 0 }) & 0x0f)
                })
                .collect()),
            8 if data.len() >= count => {
                Ok(data[..count].iter().map(|&size| u32::from(size)).collect())
            }
            16 if data.len() >= count * 2 => Ok(data
                .chunks_exact(2)
                .take(count)
                .map(|pair| u32::from(u16::from_be_bytes([pair[0], pair[1]])))
                .collect()),
            _ => Err(AudioError::InvalidData(
                "MP4 compact sample size table is invalid",
            )),
        };
    }
    Ok(Vec::new())
}

fn check_count(count: usize) -> Result<(), AudioError> {
    if count > MAX_SAMPLES {
        return Err(AudioError::Unsupported("MP4 track has too many samples"));
    }
    Ok(())
}

fn read_chunk_offsets(stbl: &[u8]) -> Result<Vec<u64>, AudioError> {
    let (data, large) = match (find(stbl, b"stco")?, find(stbl, b"co64")?) {
        (Some(stco), _) => (stco, false),
        (None, Some(co64)) => (co64, true),
        (None, None) => return Ok(Vec::new()),
    };
    let mut cursor = Cursor::new(data);
    cursor.version_flags()?;
    let count = cursor.u32()? as usize;
    check_count(count)?;
    let width = if large { 8 } else { 4 };
    if cursor.remaining() / width < count {
        return Err(AudioError::InvalidData(
            "MP4 chunk offset table is truncated",
        ));
    }
    (0..count)
        .map(|_| {
            if large {
                cursor.u64()
            } else {
                cursor.u32().map(u64::from)
            }
        })
        .collect()
}

fn read_durations(stbl: &[u8], count: usize) -> Result<Vec<u32>, AudioError> {
    let mut durations = Vec::with_capacity(count);
    if let Some(stts) = find(stbl, b"stts")? {
        let mut cursor = Cursor::new(stts);
        cursor.version_flags()?;
        let entries = cursor.u32()?;
        for _ in 0..entries {
            if durations.len() >= count || cursor.remaining() < 8 {
                break;
            }
            let run = cursor.u32()? as usize;
            let delta = cursor.u32()?;
            let run = run.min(count - durations.len());
            durations.extend(std::iter::repeat_n(delta, run));
        }
    }
    let last = durations.last().copied().unwrap_or(0);
    durations.resize(count, last);
    Ok(durations)
}

/// Adds the samples of one movie fragment to the tracks it describes.
fn read_fragment(
    moof_start: u64,
    moof: &[u8],
    tracks: &mut [AudioTrack],
    defaults: &HashMap<u32, TrackDefaults>,
) -> Result<(), AudioError> {
    for child in Children::new(moof) {
        let (kind, traf) = child?;
        if &kind != b"traf" {
            continue;
        }
        let tfhd =
            find(traf, b"tfhd")?.ok_or(AudioError::InvalidData("MP4 fragment has no tfhd"))?;
        let mut cursor = Cursor::new(tfhd);
        let (_, flags) = cursor.version_flags()?;
        let track_id = cursor.u32()?;
        let base = if flags & 0x1 != 0 {
            cursor.u64()?
        } else {
            moof_start
        };
        if flags & 0x2 != 0 {
            cursor.u32()?;
        }
        let track_defaults = defaults.get(&track_id).copied().unwrap_or_default();
        let default_duration = if flags & 0x8 != 0 {
            cursor.u32()?
        } else {
            track_defaults.duration
        };
        let default_size = if flags & 0x10 != 0 {
            cursor.u32()?
        } else {
            track_defaults.size
        };
        let Some(track) = tracks.iter_mut().find(|track| track.id == track_id) else {
            continue;
        };
        let mut data_end = base;
        for child in Children::new(traf) {
            let (kind, trun) = child?;
            if &kind != b"trun" {
                continue;
            }
            let mut cursor = Cursor::new(trun);
            let (_, flags) = cursor.version_flags()?;
            let count = cursor.u32()? as usize;
            if track.samples.len() + count > MAX_SAMPLES {
                return Err(AudioError::Unsupported("MP4 track has too many samples"));
            }
            let mut offset = if flags & 0x1 != 0 {
                let relative = i64::from(cursor.u32()? as i32);
                base.checked_add_signed(relative)
                    .ok_or(AudioError::InvalidData(
                        "MP4 fragment data offset is invalid",
                    ))?
            } else {
                data_end
            };
            if flags & 0x4 != 0 {
                cursor.u32()?;
            }
            track
                .samples
                .try_reserve(count)
                .map_err(|_| AudioError::InvalidData("MP4 fragment is too large"))?;
            for _ in 0..count {
                let duration = if flags & 0x100 != 0 {
                    cursor.u32()?
                } else {
                    default_duration
                };
                let size = if flags & 0x200 != 0 {
                    cursor.u32()?
                } else {
                    default_size
                };
                if flags & 0x400 != 0 {
                    cursor.u32()?;
                }
                if flags & 0x800 != 0 {
                    cursor.u32()?;
                }
                track.samples.push(Sample {
                    offset,
                    size,
                    duration,
                });
                offset = offset
                    .checked_add(u64::from(size))
                    .ok_or(AudioError::InvalidData("MP4 sample offset overflows"))?;
            }
            data_end = offset;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_codes() {
        // "eng": e=5, n=14, g=7.
        assert_eq!(decode_language((5 << 10) | (14 << 5) | 7), "eng");
        assert_eq!(decode_language(0), "und");
    }

    #[test]
    fn rescale_rounds() {
        assert_eq!(rescale(1024, 44100, 44100), 1024);
        assert_eq!(rescale(2048, 22050, 44100), 4096);
        assert_eq!(rescale(1000, 1000, 48000), 48000);
    }
}
