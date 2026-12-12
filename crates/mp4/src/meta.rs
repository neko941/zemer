//! iTunes-style `ilst` tags.

use zemer_core::{AudioError, Metadata, Picture};

use crate::boxes::{Children, Cursor, find};

/// Tags, cover art and the `iTunSMPB` gapless value read from a `meta` box.
#[derive(Default)]
pub(crate) struct Tags {
    pub metadata: Metadata,
    /// `(priming, padding, length)` from `iTunSMPB`, in output samples.
    pub itunes_smpb: Option<(u64, u64, u64)>,
}

/// Well-known data types of an `ilst` `data` box.
const TYPE_UTF8: u32 = 1;
const TYPE_UTF16: u32 = 2;
const TYPE_JPEG: u32 = 13;
const TYPE_PNG: u32 = 14;
const TYPE_BMP: u32 = 27;

/// Pictures larger than this are skipped.
const MAX_PICTURE: usize = 16 * 1024 * 1024;

/// Reads the payload of a `meta` box, which is a full box in MP4 files and a
/// plain container in some QuickTime files.
pub(crate) fn read_meta(body: &[u8]) -> Result<Tags, AudioError> {
    let children = if body.len() >= 4 && body[..4] == [0, 0, 0, 0] {
        &body[4..]
    } else {
        body
    };
    let mut tags = Tags::default();
    if let Some(ilst) = find(children, b"ilst")? {
        for item in Children::new(ilst) {
            let (kind, item) = item?;
            // A damaged item should not hide the other tags.
            let _ = read_item(&kind, item, &mut tags);
        }
    }
    Ok(tags)
}

fn text_key(kind: &[u8; 4]) -> Option<&'static str> {
    Some(match kind {
        b"\xa9nam" => "TITLE",
        b"\xa9ART" => "ARTIST",
        b"aART" => "ALBUMARTIST",
        b"\xa9alb" => "ALBUM",
        b"\xa9day" => "DATE",
        b"\xa9gen" => "GENRE",
        b"\xa9cmt" => "COMMENT",
        b"\xa9wrt" => "COMPOSER",
        b"\xa9too" => "ENCODER",
        b"\xa9enc" => "ENCODEDBY",
        b"cprt" | b"\xa9cpy" => "COPYRIGHT",
        b"\xa9lyr" => "LYRICS",
        b"\xa9grp" => "GROUPING",
        b"desc" => "DESCRIPTION",
        b"soal" => "ALBUMSORT",
        b"soar" => "ARTISTSORT",
        b"sonm" => "TITLESORT",
        b"soaa" => "ALBUMARTISTSORT",
        b"soco" => "COMPOSERSORT",
        b"\xa9wrk" => "WORK",
        b"\xa9mvn" => "MOVEMENTNAME",
        _ => return None,
    })
}

/// One `data` box of an item: its type and value.
fn data_boxes(item: &[u8]) -> impl Iterator<Item = (u32, &[u8])> {
    Children::new(item).filter_map(|child| {
        let (kind, body) = child.ok()?;
        if &kind != b"data" || body.len() < 8 {
            return None;
        }
        let data_type = u32::from_be_bytes([body[0], body[1], body[2], body[3]]) & 0x00ff_ffff;
        // Four bytes of locale follow the type.
        Some((data_type, &body[8..]))
    })
}

fn decode_text(data_type: u32, value: &[u8]) -> Option<String> {
    match data_type {
        TYPE_UTF8 | 0 => Some(
            String::from_utf8_lossy(value)
                .trim_end_matches('\0')
                .to_owned(),
        ),
        TYPE_UTF16 => {
            let units: Vec<u16> = value
                .chunks_exact(2)
                .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
                .collect();
            Some(
                String::from_utf16_lossy(&units)
                    .trim_end_matches('\0')
                    .to_owned(),
            )
        }
        _ => None,
    }
}

fn read_item(kind: &[u8; 4], item: &[u8], tags: &mut Tags) -> Result<(), AudioError> {
    if let Some(key) = text_key(kind) {
        for (data_type, value) in data_boxes(item) {
            if let Some(text) = decode_text(data_type, value) {
                if !text.is_empty() {
                    tags.metadata.insert(key, text);
                }
            }
        }
        return Ok(());
    }
    match kind {
        b"trkn" | b"disk" => {
            let (number_key, total_key) = if kind == b"trkn" {
                ("TRACKNUMBER", "TRACKTOTAL")
            } else {
                ("DISCNUMBER", "DISCTOTAL")
            };
            if let Some((_, value)) = data_boxes(item).next() {
                let mut cursor = Cursor::new(value);
                cursor.skip(2)?;
                let number = cursor.u16()?;
                let total = cursor.u16().unwrap_or(0);
                if number > 0 {
                    tags.metadata.insert(number_key, number.to_string());
                }
                if total > 0 {
                    tags.metadata.insert(total_key, total.to_string());
                }
            }
        }
        b"tmpo" => {
            if let Some((_, value)) = data_boxes(item).next() {
                if value.len() >= 2 {
                    let bpm = u16::from_be_bytes([value[0], value[1]]);
                    tags.metadata.insert("BPM", bpm.to_string());
                }
            }
        }
        b"cpil" => {
            if let Some((_, [flag, ..])) = data_boxes(item).next() {
                tags.metadata
                    .insert("COMPILATION", if *flag != 0 { "1" } else { "0" });
            }
        }
        b"gnre" => {
            // ID3v1 genre index plus one.
            if let Some((_, value)) = data_boxes(item).next() {
                if value.len() >= 2 {
                    let index = u16::from_be_bytes([value[0], value[1]]);
                    if let Some(name) = index
                        .checked_sub(1)
                        .and_then(|index| ID3V1_GENRES.get(usize::from(index)))
                    {
                        tags.metadata.insert("GENRE", *name);
                    }
                }
            }
        }
        b"covr" => {
            for (data_type, value) in data_boxes(item) {
                if value.is_empty() || value.len() > MAX_PICTURE {
                    continue;
                }
                let media_type = match data_type {
                    TYPE_JPEG => "image/jpeg",
                    TYPE_PNG => "image/png",
                    TYPE_BMP => "image/bmp",
                    _ if value.starts_with(&[0xff, 0xd8]) => "image/jpeg",
                    _ if value.starts_with(b"\x89PNG") => "image/png",
                    _ => continue,
                };
                // Picture type 3 is the front cover, as in ID3v2 and FLAC.
                tags.metadata
                    .add_picture(Picture::new(3, media_type, "", 0, 0, 0, 0, value));
            }
        }
        b"----" => read_freeform(item, tags)?,
        _ => {}
    }
    Ok(())
}

/// Reads a `----` item: a `mean` namespace, a `name` and a value.
fn read_freeform(item: &[u8], tags: &mut Tags) -> Result<(), AudioError> {
    let mut name = None;
    let mut values = Vec::new();
    for child in Children::new(item) {
        let (kind, body) = child?;
        match &kind {
            b"name" if body.len() >= 4 => {
                name = Some(String::from_utf8_lossy(&body[4..]).into_owned());
            }
            b"data" if body.len() >= 8 => {
                let data_type =
                    u32::from_be_bytes([body[0], body[1], body[2], body[3]]) & 0xff_ffff;
                if let Some(text) = decode_text(data_type, &body[8..]) {
                    values.push(text);
                }
            }
            _ => {}
        }
    }
    let Some(name) = name else {
        return Ok(());
    };
    if name == "iTunSMPB" {
        if let Some(value) = values.first() {
            tags.itunes_smpb = parse_itunes_smpb(value);
        }
        return Ok(());
    }
    if name.is_empty() || name.starts_with("iTunNORM") || name.starts_with("iTunes_CDDB") {
        return Ok(());
    }
    for value in values.into_iter().filter(|value| !value.is_empty()) {
        tags.metadata.insert(&name, value);
    }
    Ok(())
}

/// Parses `iTunSMPB`: hexadecimal fields of which the second is the encoder
/// delay, the third the padding and the fourth the original sample count.
fn parse_itunes_smpb(value: &str) -> Option<(u64, u64, u64)> {
    let fields: Vec<u64> = value
        .split_ascii_whitespace()
        .map(|field| u64::from_str_radix(field, 16))
        .collect::<Result<_, _>>()
        .ok()?;
    if fields.len() < 4 || fields[3] == 0 {
        return None;
    }
    Some((fields[1], fields[2], fields[3]))
}

/// ID3v1 genres 0-79, as used by the `gnre` item.
const ID3V1_GENRES: [&str; 80] = [
    "Blues",
    "Classic Rock",
    "Country",
    "Dance",
    "Disco",
    "Funk",
    "Grunge",
    "Hip-Hop",
    "Jazz",
    "Metal",
    "New Age",
    "Oldies",
    "Other",
    "Pop",
    "R&B",
    "Rap",
    "Reggae",
    "Rock",
    "Techno",
    "Industrial",
    "Alternative",
    "Ska",
    "Death Metal",
    "Pranks",
    "Soundtrack",
    "Euro-Techno",
    "Ambient",
    "Trip-Hop",
    "Vocal",
    "Jazz+Funk",
    "Fusion",
    "Trance",
    "Classical",
    "Instrumental",
    "Acid",
    "House",
    "Game",
    "Sound Clip",
    "Gospel",
    "Noise",
    "AlternRock",
    "Bass",
    "Soul",
    "Punk",
    "Space",
    "Meditative",
    "Instrumental Pop",
    "Instrumental Rock",
    "Ethnic",
    "Gothic",
    "Darkwave",
    "Techno-Industrial",
    "Electronic",
    "Pop-Folk",
    "Eurodance",
    "Dream",
    "Southern Rock",
    "Comedy",
    "Cult",
    "Gangsta",
    "Top 40",
    "Christian Rap",
    "Pop/Funk",
    "Jungle",
    "Native American",
    "Cabaret",
    "New Wave",
    "Psychadelic",
    "Rave",
    "Showtunes",
    "Trailer",
    "Lo-Fi",
    "Tribal",
    "Acid Punk",
    "Acid Jazz",
    "Polka",
    "Retro",
    "Musical",
    "Rock & Roll",
    "Hard Rock",
];

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn itunes_smpb_fields() {
        let value = " 00000000 00000840 000001CA 00000000000F6A36 00000000 00000000";
        assert_eq!(parse_itunes_smpb(value), Some((0x840, 0x1ca, 0xf6a36)));
        assert_eq!(parse_itunes_smpb("junk"), None);
    }
}
