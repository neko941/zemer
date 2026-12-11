//! Archive creation (APPNOTE.TXT sections 4.3 and 4.5).

use std::{
    collections::BTreeSet,
    io::{self, Read, Seek, SeekFrom, Write},
    time::{SystemTime, UNIX_EPOCH},
};

use crate::{Crc32, Deflater, Method, ZipError};

const VERSION_DEFAULT: u16 = 20;
const VERSION_ZIP64: u16 = 45;
const HOST_UNIX: u16 = 3 << 8;
const FLAG_UTF8: u16 = 1 << 11;
/// Entries at least this large get ZIP64 sizes, leaving room for the small
/// growth DEFLATE allows on incompressible data.
const ZIP64_THRESHOLD: u64 = 0xFFF0_0000;

/// An MS-DOS date and time as stored in ZIP headers: two-second
/// resolution, years 1980 to 2107, no time zone.
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub struct DosDateTime {
    pub year: u16,
    pub month: u8,
    pub day: u8,
    pub hour: u8,
    pub minute: u8,
    pub second: u8,
}

impl Default for DosDateTime {
    fn default() -> Self {
        Self {
            year: 1980,
            month: 1,
            day: 1,
            hour: 0,
            minute: 0,
            second: 0,
        }
    }
}

impl DosDateTime {
    pub(crate) fn from_dos(date: u16, time: u16) -> Self {
        Self {
            year: 1980 + (date >> 9),
            month: ((date >> 5) & 0xF) as u8,
            day: (date & 0x1F) as u8,
            hour: (time >> 11) as u8,
            minute: ((time >> 5) & 0x3F) as u8,
            second: ((time & 0x1F) * 2) as u8,
        }
    }

    pub(crate) fn to_dos(self) -> (u16, u16) {
        let date = ((self.year.clamp(1980, 2107) - 1980) << 9)
            | (u16::from(self.month) << 5)
            | u16::from(self.day);
        let time = (u16::from(self.hour) << 11)
            | (u16::from(self.minute) << 5)
            | u16::from(self.second / 2);
        (date, time)
    }

    /// Converts a system time, read as UTC, clamping to the DOS range.
    pub fn from_system_time(time: SystemTime) -> Self {
        let seconds = time
            .duration_since(UNIX_EPOCH)
            .map_or(0, |duration| duration.as_secs());
        let days = (seconds / 86_400) as i64;
        let rem = seconds % 86_400;
        // Civil date from a day count (proleptic Gregorian calendar).
        let z = days + 719_468;
        let era = z.div_euclid(146_097);
        let doe = z - era * 146_097;
        let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
        let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
        let mp = (5 * doy + 2) / 153;
        let day = (doy - (153 * mp + 2) / 5 + 1) as u8;
        let month = if mp < 10 { mp + 3 } else { mp - 9 } as u8;
        let year = yoe + era * 400 + i64::from(month <= 2);
        if year < 1980 {
            return Self::default();
        }
        if year > 2107 {
            return Self {
                year: 2107,
                month: 12,
                day: 31,
                hour: 23,
                minute: 59,
                second: 58,
            };
        }
        Self {
            year: year as u16,
            month,
            day,
            hour: (rem / 3_600) as u8,
            minute: (rem / 60 % 60) as u8,
            second: (rem % 60) as u8,
        }
    }
}

struct CentralRecord {
    name: Vec<u8>,
    flags: u16,
    method: Method,
    modified: (u16, u16),
    crc32: u32,
    compressed_size: u64,
    size: u64,
    offset: u64,
    directory: bool,
}

/// Writes a ZIP archive. Local headers are patched in place once each
/// entry's CRC-32 and sizes are known, so the output must be seekable.
pub struct ZipWriter<W: Write + Seek> {
    inner: W,
    start: u64,
    records: Vec<CentralRecord>,
    names: BTreeSet<String>,
}

impl<W: Write + Seek> ZipWriter<W> {
    pub fn new(mut inner: W) -> Result<Self, ZipError> {
        let start = inner.stream_position()?;
        Ok(Self {
            inner,
            start,
            records: Vec::new(),
            names: BTreeSet::new(),
        })
    }

    fn position(&mut self) -> Result<u64, ZipError> {
        Ok(self.inner.stream_position()? - self.start)
    }

    fn check_name(&mut self, name: &str) -> Result<(), ZipError> {
        let trimmed = name.strip_suffix('/').unwrap_or(name);
        if trimmed.is_empty()
            || name.starts_with('/')
            || name.contains('\\')
            || name.contains('\0')
            || trimmed
                .split('/')
                .any(|part| part.is_empty() || part == "." || part == "..")
        {
            return Err(ZipError::UnsafePath(name.to_owned()));
        }
        if name.len() > usize::from(u16::MAX) {
            return Err(ZipError::Limit("entry name length"));
        }
        if !self.names.insert(trimmed.to_owned()) {
            return Err(ZipError::Invalid("duplicate entry name"));
        }
        Ok(())
    }

    /// Adds a directory entry; a trailing `/` is added if missing.
    pub fn add_directory(&mut self, name: &str, modified: DosDateTime) -> Result<(), ZipError> {
        let name = if name.ends_with('/') {
            name.to_owned()
        } else {
            format!("{name}/")
        };
        self.check_name(&name)?;
        let offset = self.position()?;
        let record = CentralRecord {
            flags: utf8_flag(&name),
            name: name.into_bytes(),
            method: Method::Stored,
            modified: modified.to_dos(),
            crc32: 0,
            compressed_size: 0,
            size: 0,
            offset,
            directory: true,
        };
        self.write_local_header(&record, false)?;
        self.records.push(record);
        Ok(())
    }

    /// Adds a file of exactly `size` bytes read from `data`.
    pub fn add_file<R: Read>(
        &mut self,
        name: &str,
        mut data: R,
        size: u64,
        modified: DosDateTime,
        method: Method,
    ) -> Result<(), ZipError> {
        if matches!(method, Method::Other(_)) {
            return Err(ZipError::Unsupported("compression method"));
        }
        if name.ends_with('/') {
            return Err(ZipError::UnsafePath(name.to_owned()));
        }
        self.check_name(name)?;
        let zip64 = size >= ZIP64_THRESHOLD;
        let offset = self.position()?;
        let mut record = CentralRecord {
            flags: utf8_flag(name),
            name: name.as_bytes().to_vec(),
            method,
            modified: modified.to_dos(),
            crc32: 0,
            compressed_size: 0,
            size: 0,
            offset,
            directory: false,
        };
        self.write_local_header(&record, zip64)?;
        let (crc32, compressed_size) = match method {
            Method::Deflated => {
                let mut deflater = Deflater::new(CountingWriter {
                    inner: &mut self.inner,
                    count: 0,
                });
                let crc32 = pump(&mut data, &mut deflater, size)?;
                (crc32, deflater.finish()?.count)
            }
            _ => (pump(&mut data, &mut self.inner, size)?, size),
        };
        if !zip64 && compressed_size > u64::from(u32::MAX) {
            return Err(ZipError::Limit("compressed entry outgrew its header"));
        }
        record.crc32 = crc32;
        record.size = size;
        record.compressed_size = compressed_size;
        let end = self.inner.stream_position()?;
        let header = self.start + offset;
        self.inner.seek(SeekFrom::Start(header + 14))?;
        self.inner.write_all(&crc32.to_le_bytes())?;
        if zip64 {
            let extra = header + 30 + record.name.len() as u64 + 4;
            self.inner.seek(SeekFrom::Start(extra))?;
            self.inner.write_all(&size.to_le_bytes())?;
            self.inner.write_all(&compressed_size.to_le_bytes())?;
        } else {
            self.inner
                .write_all(&(compressed_size as u32).to_le_bytes())?;
            self.inner.write_all(&(size as u32).to_le_bytes())?;
        }
        self.inner.seek(SeekFrom::Start(end))?;
        self.records.push(record);
        Ok(())
    }

    /// Writes the central directory and end records and returns the writer.
    pub fn finish(mut self, comment: &[u8]) -> Result<W, ZipError> {
        if comment.len() > usize::from(u16::MAX) {
            return Err(ZipError::Limit("archive comment length"));
        }
        let cd_offset = self.position()?;
        let mut directory = Vec::new();
        for record in &self.records {
            let mut zip64_extra = Vec::new();
            if record.size >= 0xFFFF_FFFF {
                zip64_extra.extend_from_slice(&record.size.to_le_bytes());
            }
            if record.compressed_size >= 0xFFFF_FFFF {
                zip64_extra.extend_from_slice(&record.compressed_size.to_le_bytes());
            }
            if record.offset >= 0xFFFF_FFFF {
                zip64_extra.extend_from_slice(&record.offset.to_le_bytes());
            }
            let version = if zip64_extra.is_empty() {
                VERSION_DEFAULT
            } else {
                VERSION_ZIP64
            };
            let clamp = |value: u64| value.min(0xFFFF_FFFF) as u32;
            directory.extend_from_slice(&0x0201_4B50_u32.to_le_bytes());
            directory.extend_from_slice(&(HOST_UNIX | VERSION_ZIP64).to_le_bytes());
            directory.extend_from_slice(&version.to_le_bytes());
            directory.extend_from_slice(&record.flags.to_le_bytes());
            directory.extend_from_slice(&record.method.code().to_le_bytes());
            directory.extend_from_slice(&record.modified.1.to_le_bytes());
            directory.extend_from_slice(&record.modified.0.to_le_bytes());
            directory.extend_from_slice(&record.crc32.to_le_bytes());
            directory.extend_from_slice(&clamp(record.compressed_size).to_le_bytes());
            directory.extend_from_slice(&clamp(record.size).to_le_bytes());
            directory.extend_from_slice(&(record.name.len() as u16).to_le_bytes());
            let extra_len = if zip64_extra.is_empty() {
                0
            } else {
                4 + zip64_extra.len()
            };
            directory.extend_from_slice(&(extra_len as u16).to_le_bytes());
            directory.extend_from_slice(&0_u16.to_le_bytes()); // comment length
            directory.extend_from_slice(&0_u16.to_le_bytes()); // disk number start
            directory.extend_from_slice(&0_u16.to_le_bytes()); // internal attributes
            let attributes: u32 = if record.directory {
                (0o040_755 << 16) | 0x10
            } else {
                0o100_644 << 16
            };
            directory.extend_from_slice(&attributes.to_le_bytes());
            directory.extend_from_slice(&clamp(record.offset).to_le_bytes());
            directory.extend_from_slice(&record.name);
            if !zip64_extra.is_empty() {
                directory.extend_from_slice(&1_u16.to_le_bytes());
                directory.extend_from_slice(&(zip64_extra.len() as u16).to_le_bytes());
                directory.extend_from_slice(&zip64_extra);
            }
        }
        self.inner.write_all(&directory)?;
        let cd_size = directory.len() as u64;
        let count = self.records.len() as u64;
        let mut end = Vec::new();
        if count >= 0xFFFF || cd_size >= 0xFFFF_FFFF || cd_offset >= 0xFFFF_FFFF {
            let record_offset = self.position()?;
            end.extend_from_slice(&0x0606_4B50_u32.to_le_bytes());
            end.extend_from_slice(&44_u64.to_le_bytes());
            end.extend_from_slice(&(HOST_UNIX | VERSION_ZIP64).to_le_bytes());
            end.extend_from_slice(&VERSION_ZIP64.to_le_bytes());
            end.extend_from_slice(&0_u32.to_le_bytes());
            end.extend_from_slice(&0_u32.to_le_bytes());
            end.extend_from_slice(&count.to_le_bytes());
            end.extend_from_slice(&count.to_le_bytes());
            end.extend_from_slice(&cd_size.to_le_bytes());
            end.extend_from_slice(&cd_offset.to_le_bytes());
            end.extend_from_slice(&0x0706_4B50_u32.to_le_bytes());
            end.extend_from_slice(&0_u32.to_le_bytes());
            end.extend_from_slice(&record_offset.to_le_bytes());
            end.extend_from_slice(&1_u32.to_le_bytes());
        }
        let count16 = count.min(0xFFFF) as u16;
        end.extend_from_slice(&0x0605_4B50_u32.to_le_bytes());
        end.extend_from_slice(&0_u16.to_le_bytes());
        end.extend_from_slice(&0_u16.to_le_bytes());
        end.extend_from_slice(&count16.to_le_bytes());
        end.extend_from_slice(&count16.to_le_bytes());
        end.extend_from_slice(&(cd_size.min(0xFFFF_FFFF) as u32).to_le_bytes());
        end.extend_from_slice(&(cd_offset.min(0xFFFF_FFFF) as u32).to_le_bytes());
        end.extend_from_slice(&(comment.len() as u16).to_le_bytes());
        end.extend_from_slice(comment);
        self.inner.write_all(&end)?;
        self.inner.flush()?;
        Ok(self.inner)
    }

    fn write_local_header(&mut self, record: &CentralRecord, zip64: bool) -> Result<(), ZipError> {
        let mut header = Vec::with_capacity(30 + record.name.len() + 20);
        header.extend_from_slice(&0x0403_4B50_u32.to_le_bytes());
        let version = if zip64 {
            VERSION_ZIP64
        } else {
            VERSION_DEFAULT
        };
        header.extend_from_slice(&version.to_le_bytes());
        header.extend_from_slice(&record.flags.to_le_bytes());
        header.extend_from_slice(&record.method.code().to_le_bytes());
        header.extend_from_slice(&record.modified.1.to_le_bytes());
        header.extend_from_slice(&record.modified.0.to_le_bytes());
        header.extend_from_slice(&record.crc32.to_le_bytes());
        if zip64 {
            header.extend_from_slice(&[0xFF; 8]);
        } else {
            header.extend_from_slice(&(record.compressed_size as u32).to_le_bytes());
            header.extend_from_slice(&(record.size as u32).to_le_bytes());
        }
        header.extend_from_slice(&(record.name.len() as u16).to_le_bytes());
        header.extend_from_slice(&(if zip64 { 20_u16 } else { 0 }).to_le_bytes());
        header.extend_from_slice(&record.name);
        if zip64 {
            header.extend_from_slice(&1_u16.to_le_bytes());
            header.extend_from_slice(&16_u16.to_le_bytes());
            header.extend_from_slice(&record.size.to_le_bytes());
            header.extend_from_slice(&record.compressed_size.to_le_bytes());
        }
        self.inner.write_all(&header)?;
        Ok(())
    }
}

fn utf8_flag(name: &str) -> u16 {
    if name.is_ascii() { 0 } else { FLAG_UTF8 }
}

struct CountingWriter<W> {
    inner: W,
    count: u64,
}

impl<W: Write> Write for CountingWriter<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let written = self.inner.write(buf)?;
        self.count += written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// Copies exactly `size` bytes from `data` to `out`, returning their CRC-32.
fn pump<R: Read, W: Write>(data: &mut R, out: &mut W, size: u64) -> Result<u32, ZipError> {
    let mut crc = Crc32::new();
    let mut read = 0_u64;
    let mut buffer = vec![0_u8; 64 * 1024];
    loop {
        let count = match data.read(&mut buffer) {
            Ok(0) => break,
            Ok(count) => count,
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error.into()),
        };
        read += count as u64;
        if read > size {
            return Err(ZipError::Invalid("input is longer than its declared size"));
        }
        crc.update(&buffer[..count]);
        out.write_all(&buffer[..count])?;
    }
    if read != size {
        return Err(ZipError::Invalid("input is shorter than its declared size"));
    }
    Ok(crc.value())
}
