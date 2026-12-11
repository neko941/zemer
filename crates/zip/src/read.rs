//! Reading, testing and safe extraction (APPNOTE.TXT sections 4.3 and 4.4).

use std::{
    collections::BTreeMap,
    fs::{self, OpenOptions},
    io::{self, Read, Seek, SeekFrom, Write},
    path::{Path, PathBuf},
};

use crate::{Crc32, Method, ZipError, inflate::inflate, write::DosDateTime};

const LOCAL_HEADER: u32 = 0x0403_4B50;
const CENTRAL_HEADER: u32 = 0x0201_4B50;
const END_OF_CENTRAL_DIRECTORY: u32 = 0x0605_4B50;
const ZIP64_END: u32 = 0x0606_4B50;
const ZIP64_LOCATOR: u32 = 0x0706_4B50;
const MAX_COMMENT: u64 = 0xFFFF;
const MAX_CENTRAL_DIRECTORY: u64 = 512 * 1024 * 1024;
const MAX_ENTRIES: u64 = 2_000_000;
const FLAG_ENCRYPTED: u16 = 1;
const FLAG_STRONG_ENCRYPTION: u16 = 1 << 6;
const FLAG_UTF8: u16 = 1 << 11;
const HOST_UNIX: u8 = 3;
const UNIX_TYPE_MASK: u32 = 0o170_000;
const UNIX_SYMLINK: u32 = 0o120_000;

fn u16_at(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}

fn u32_at(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes(bytes[offset..offset + 4].try_into().expect("four bytes"))
}

fn u64_at(bytes: &[u8], offset: usize) -> u64 {
    u64::from_le_bytes(bytes[offset..offset + 8].try_into().expect("eight bytes"))
}

/// One entry from the central directory.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ZipEntry {
    name: String,
    name_is_exact: bool,
    method: Method,
    flags: u16,
    crc32: u32,
    compressed_size: u64,
    size: u64,
    header_offset: u64,
    modified: DosDateTime,
    made_by_host: u8,
    external_attributes: u32,
}

impl ZipEntry {
    /// The entry's name. Names that are neither marked UTF-8 nor valid UTF-8
    /// are shown with replacement characters and cannot be extracted.
    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn is_directory(&self) -> bool {
        self.name.ends_with('/')
    }

    pub fn method(&self) -> Method {
        self.method
    }

    pub fn is_encrypted(&self) -> bool {
        self.flags & (FLAG_ENCRYPTED | FLAG_STRONG_ENCRYPTION) != 0
    }

    pub fn crc32(&self) -> u32 {
        self.crc32
    }

    pub fn compressed_size(&self) -> u64 {
        self.compressed_size
    }

    /// Uncompressed size in bytes.
    pub fn size(&self) -> u64 {
        self.size
    }

    /// The MS-DOS modification time stored in the entry. ZIP does not
    /// record a time zone.
    pub fn modified(&self) -> DosDateTime {
        self.modified
    }

    /// The Unix mode, when the archive was made on a Unix system.
    pub fn unix_mode(&self) -> Option<u32> {
        (self.made_by_host == HOST_UNIX && self.external_attributes >> 16 != 0)
            .then_some(self.external_attributes >> 16)
    }

    pub fn is_symlink(&self) -> bool {
        self.unix_mode()
            .is_some_and(|mode| mode & UNIX_TYPE_MASK == UNIX_SYMLINK)
    }
}

/// How [`ZipArchive::extract_to`] treats files that already exist.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ExtractOptions {
    /// Replace existing files. Without it, extraction fails before writing
    /// anything if any output file already exists.
    pub overwrite: bool,
}

/// A ZIP archive opened for reading.
pub struct ZipArchive<R> {
    reader: R,
    /// Bytes before the archive proper, such as a self-extractor stub.
    base: u64,
    entries: Vec<ZipEntry>,
    comment: Vec<u8>,
}

struct EndRecord {
    position: u64,
    entries: u64,
    cd_size: u64,
    cd_offset: u64,
    comment: Vec<u8>,
}

impl<R: Read + Seek> ZipArchive<R> {
    pub fn new(mut reader: R) -> Result<Self, ZipError> {
        let length = reader.seek(SeekFrom::End(0))?;
        let end = find_end_record(&mut reader, length)?;
        if end.cd_size > MAX_CENTRAL_DIRECTORY {
            return Err(ZipError::Limit("central directory size"));
        }
        if end.entries > MAX_ENTRIES {
            return Err(ZipError::Limit("entry count"));
        }
        let cd_start = end
            .position
            .checked_sub(end.cd_size)
            .ok_or(ZipError::Invalid("central directory size exceeds the file"))?;
        let base = cd_start
            .checked_sub(end.cd_offset)
            .ok_or(ZipError::Invalid(
                "central directory offset exceeds the file",
            ))?;
        reader.seek(SeekFrom::Start(cd_start))?;
        let mut directory = vec![0; end.cd_size as usize];
        reader.read_exact(&mut directory)?;
        let entries = parse_central_directory(&directory, end.entries)?;
        Ok(Self {
            reader,
            base,
            entries,
            comment: end.comment,
        })
    }

    pub fn entries(&self) -> &[ZipEntry] {
        &self.entries
    }

    pub fn comment(&self) -> &[u8] {
        &self.comment
    }

    /// Decompresses one entry into `output`, checking its size and CRC-32.
    pub fn copy_entry<W: Write>(&mut self, index: usize, output: &mut W) -> Result<u64, ZipError> {
        let entry = self
            .entries
            .get(index)
            .ok_or(ZipError::Invalid("entry index out of range"))?
            .clone();
        if entry.is_encrypted() {
            return Err(ZipError::Unsupported("encrypted entries"));
        }
        let header_at = self
            .base
            .checked_add(entry.header_offset)
            .ok_or(ZipError::Invalid("local header offset overflow"))?;
        self.reader.seek(SeekFrom::Start(header_at))?;
        let mut header = [0_u8; 30];
        self.reader.read_exact(&mut header)?;
        if u32_at(&header, 0) != LOCAL_HEADER {
            return Err(ZipError::Invalid("missing local file header"));
        }
        if u16_at(&header, 8) != entry.method.code() {
            return Err(ZipError::Invalid(
                "local and central headers disagree on the method",
            ));
        }
        let skip = i64::from(u16_at(&header, 26)) + i64::from(u16_at(&header, 28));
        self.reader.seek(SeekFrom::Current(skip))?;
        let data = (&mut self.reader).take(entry.compressed_size);
        let mut checked = CrcWriter {
            inner: output,
            crc: Crc32::new(),
            written: 0,
        };
        match entry.method {
            Method::Stored => {
                if entry.compressed_size != entry.size {
                    return Err(ZipError::Invalid("stored entry sizes differ"));
                }
                let copied = io::copy(&mut { data }, &mut checked)?;
                if copied != entry.size {
                    return Err(ZipError::Invalid("entry data ends early"));
                }
            }
            Method::Deflated => {
                inflate(data, &mut checked, entry.size)?;
            }
            Method::Other(_) => return Err(ZipError::Unsupported("compression method")),
        }
        if checked.written != entry.size {
            return Err(ZipError::Invalid(
                "decompressed size differs from the header",
            ));
        }
        if checked.crc.value() != entry.crc32 {
            return Err(ZipError::Invalid("CRC-32 mismatch"));
        }
        Ok(checked.written)
    }

    /// Decompresses every file entry and checks its size and CRC-32.
    pub fn test(&mut self) -> Result<(), ZipError> {
        for index in 0..self.entries.len() {
            if !self.entries[index].is_directory() {
                self.copy_entry(index, &mut io::sink())?;
            }
        }
        Ok(())
    }

    /// Extracts every entry beneath `output_dir`, creating it if needed.
    ///
    /// Entry names are checked before anything is written: absolute paths,
    /// `..` components, names Windows cannot create, names that collide
    /// (ignoring case), and symbolic links are refused. Each file is written
    /// to a temporary name and renamed once its CRC-32 checks out. If
    /// extraction fails, files this call created are removed; files it
    /// replaced with `overwrite` cannot be restored.
    pub fn extract_to(
        &mut self,
        output_dir: &Path,
        options: ExtractOptions,
    ) -> Result<u64, ZipError> {
        let plan = self.plan_extraction()?;
        let root_existed = output_dir.exists();
        if root_existed {
            if !fs::symlink_metadata(output_dir)?.is_dir() {
                return Err(ZipError::Exists(output_dir.display().to_string()));
            }
            for (index, relative) in &plan {
                let target = output_dir.join(relative);
                if let Ok(metadata) = fs::symlink_metadata(&target) {
                    let is_dir_entry = self.entries[*index].is_directory();
                    if metadata.file_type().is_symlink()
                        || is_dir_entry != metadata.is_dir()
                        || (!is_dir_entry && !options.overwrite)
                    {
                        return Err(ZipError::Exists(target.display().to_string()));
                    }
                }
            }
        } else {
            fs::create_dir_all(output_dir)?;
        }
        let mut created = Vec::new();
        let result = self.extract_planned(output_dir, &plan, options, &mut created);
        if result.is_err() {
            if root_existed {
                for path in created.iter().rev() {
                    let _ = fs::remove_file(path).or_else(|_| fs::remove_dir(path));
                }
            } else {
                let _ = fs::remove_dir_all(output_dir);
            }
        }
        result
    }

    fn plan_extraction(&self) -> Result<Vec<(usize, PathBuf)>, ZipError> {
        let mut seen: BTreeMap<String, bool> = BTreeMap::new();
        let mut plan = Vec::with_capacity(self.entries.len());
        for (index, entry) in self.entries.iter().enumerate() {
            if !entry.name_is_exact {
                return Err(ZipError::UnsafePath(entry.name.clone()));
            }
            if entry.is_symlink() {
                return Err(ZipError::Unsupported("symbolic link entries"));
            }
            let components = safe_components(&entry.name)?;
            let is_dir = entry.is_directory();
            let mut key = String::new();
            for (depth, component) in components.iter().enumerate() {
                if depth > 0 {
                    key.push('/');
                }
                key.push_str(&component.to_lowercase());
                let leaf = depth + 1 == components.len();
                let this_is_dir = !leaf || is_dir;
                match seen.get(&key) {
                    // A file may not share a name, ignoring case, with any
                    // other file or directory. Directories may repeat.
                    Some(&existing_dir) if !this_is_dir || !existing_dir => {
                        return Err(ZipError::UnsafePath(entry.name.clone()));
                    }
                    Some(_) => {}
                    None => {
                        seen.insert(key.clone(), this_is_dir);
                    }
                }
            }
            plan.push((index, components.iter().collect()));
        }
        Ok(plan)
    }

    fn extract_planned(
        &mut self,
        root: &Path,
        plan: &[(usize, PathBuf)],
        options: ExtractOptions,
        created: &mut Vec<PathBuf>,
    ) -> Result<u64, ZipError> {
        let mut files = 0;
        for (index, relative) in plan {
            let target = root.join(relative);
            if self.entries[*index].is_directory() {
                create_dirs(root, relative, created)?;
                continue;
            }
            if let Some(parent) = relative.parent() {
                create_dirs(root, parent, created)?;
            }
            let parent = target.parent().expect("target has a parent");
            let temporary = parent.join(format!(".zemer-partial-{}-{index}", std::process::id()));
            let mut file = OpenOptions::new()
                .write(true)
                .create_new(true)
                .open(&temporary)?;
            let copied = self.copy_entry(*index, &mut file).and_then(|_| {
                file.sync_all()?;
                Ok(())
            });
            drop(file);
            if let Err(error) = copied {
                let _ = fs::remove_file(&temporary);
                return Err(error);
            }
            let existed = match fs::symlink_metadata(&target) {
                Ok(metadata) if metadata.is_file() && options.overwrite => true,
                Ok(_) => {
                    let _ = fs::remove_file(&temporary);
                    return Err(ZipError::Exists(target.display().to_string()));
                }
                Err(_) => false,
            };
            if existed && cfg!(windows) {
                fs::remove_file(&target)?;
            }
            if let Err(error) = fs::rename(&temporary, &target) {
                let _ = fs::remove_file(&temporary);
                return Err(error.into());
            }
            if !existed {
                created.push(target);
            }
            files += 1;
        }
        Ok(files)
    }
}

struct CrcWriter<'a, W> {
    inner: &'a mut W,
    crc: Crc32,
    written: u64,
}

impl<W: Write> Write for CrcWriter<'_, W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let written = self.inner.write(buf)?;
        self.crc.update(&buf[..written]);
        self.written += written as u64;
        Ok(written)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

/// Creates each missing directory along `relative`, refusing to pass
/// through symbolic links or files.
fn create_dirs(root: &Path, relative: &Path, created: &mut Vec<PathBuf>) -> Result<(), ZipError> {
    let mut path = root.to_path_buf();
    for component in relative.components() {
        path.push(component);
        match fs::symlink_metadata(&path) {
            Ok(metadata) if metadata.is_dir() => {}
            Ok(_) => return Err(ZipError::Exists(path.display().to_string())),
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                fs::create_dir(&path)?;
                created.push(path.clone());
            }
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

/// Splits an entry name into components that are safe to create on both
/// Windows and Unix.
fn safe_components(name: &str) -> Result<Vec<String>, ZipError> {
    let unsafe_path = || ZipError::UnsafePath(name.to_owned());
    if name.starts_with('/') || name.starts_with('\\') {
        return Err(unsafe_path());
    }
    let mut components = Vec::new();
    for component in name.split(['/', '\\']) {
        if component.is_empty() || component == "." {
            continue;
        }
        if component == ".." || !portable_component(component) {
            return Err(unsafe_path());
        }
        components.push(component.to_owned());
    }
    if components.is_empty() {
        return Err(unsafe_path());
    }
    Ok(components)
}

fn portable_component(component: &str) -> bool {
    if component.ends_with(['.', ' '])
        || component
            .chars()
            .any(|c| c < ' ' || matches!(c, '<' | '>' | ':' | '"' | '|' | '?' | '*'))
    {
        return false;
    }
    let stem = component
        .split('.')
        .next()
        .unwrap_or("")
        .to_ascii_uppercase();
    let reserved = matches!(stem.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || ((stem.starts_with("COM") || stem.starts_with("LPT"))
            && stem.len() == 4
            && stem.as_bytes()[3].is_ascii_digit()
            && stem.as_bytes()[3] != b'0');
    !reserved
}

fn find_end_record<R: Read + Seek>(reader: &mut R, length: u64) -> Result<EndRecord, ZipError> {
    let tail_len = length.min(22 + MAX_COMMENT);
    if tail_len < 22 {
        return Err(ZipError::Invalid("file is too short"));
    }
    let tail_start = length - tail_len;
    reader.seek(SeekFrom::Start(tail_start))?;
    let mut tail = vec![0; tail_len as usize];
    reader.read_exact(&mut tail)?;
    let found = (0..=tail.len() - 22).rev().find(|&at| {
        u32_at(&tail, at) == END_OF_CENTRAL_DIRECTORY
            && at + 22 + usize::from(u16_at(&tail, at + 20)) == tail.len()
    });
    let at = found.ok_or(ZipError::Invalid(
        "end of central directory record not found",
    ))?;
    let record = &tail[at..];
    let disk = u16_at(record, 4);
    let cd_disk = u16_at(record, 6);
    let mut end = EndRecord {
        position: tail_start + at as u64,
        entries: u64::from(u16_at(record, 10)),
        cd_size: u64::from(u32_at(record, 12)),
        cd_offset: u64::from(u32_at(record, 16)),
        comment: record[22..].to_vec(),
    };
    if u16_at(record, 8) != u16_at(record, 10) {
        return Err(ZipError::Unsupported("split or spanned archives"));
    }

    let locator_at = end.position.checked_sub(20);
    let mut locator = [0_u8; 20];
    let has_locator = match locator_at {
        Some(position) => {
            reader.seek(SeekFrom::Start(position))?;
            reader.read_exact(&mut locator)?;
            u32_at(&locator, 0) == ZIP64_LOCATOR
        }
        None => false,
    };
    if has_locator {
        if u32_at(&locator, 4) != 0 || u32_at(&locator, 16) > 1 {
            return Err(ZipError::Unsupported("split or spanned archives"));
        }
        // The locator records the ZIP64 end record's offset from the start
        // of the archive. Data prepended to the archive shifts that, so also
        // look directly before the locator, where a record without an
        // extensible data sector ends.
        let locator_position = locator_at.expect("locator position");
        let mut record = [0_u8; 56];
        let mut record_at = None;
        for candidate in [u64_at(&locator, 8), locator_position.saturating_sub(56)] {
            if candidate
                .checked_add(56)
                .is_none_or(|end| end > locator_position)
            {
                continue;
            }
            reader.seek(SeekFrom::Start(candidate))?;
            reader.read_exact(&mut record)?;
            if u32_at(&record, 0) == ZIP64_END {
                record_at = Some(candidate);
                break;
            }
        }
        let record_at = record_at.ok_or(ZipError::Invalid(
            "missing ZIP64 end of central directory record",
        ))?;
        if u32_at(&record, 16) != 0
            || u32_at(&record, 20) != 0
            || u64_at(&record, 24) != u64_at(&record, 32)
        {
            return Err(ZipError::Unsupported("split or spanned archives"));
        }
        end.position = record_at;
        end.entries = u64_at(&record, 32);
        end.cd_size = u64_at(&record, 40);
        end.cd_offset = u64_at(&record, 48);
    } else if disk != 0 || cd_disk != 0 {
        return Err(ZipError::Unsupported("split or spanned archives"));
    }
    Ok(end)
}

fn parse_central_directory(directory: &[u8], count: u64) -> Result<Vec<ZipEntry>, ZipError> {
    let mut entries = Vec::with_capacity(count.min(65_536) as usize);
    let mut offset = 0;
    for _ in 0..count {
        let header = directory
            .get(offset..offset + 46)
            .ok_or(ZipError::Invalid("central directory ends early"))?;
        if u32_at(header, 0) != CENTRAL_HEADER {
            return Err(ZipError::Invalid("bad central directory signature"));
        }
        let name_len = usize::from(u16_at(header, 28));
        let extra_len = usize::from(u16_at(header, 30));
        let comment_len = usize::from(u16_at(header, 32));
        let end = offset + 46 + name_len + extra_len + comment_len;
        if end > directory.len() {
            return Err(ZipError::Invalid("central directory entry overruns"));
        }
        let name_bytes = &directory[offset + 46..offset + 46 + name_len];
        let extra = &directory[offset + 46 + name_len..offset + 46 + name_len + extra_len];
        let flags = u16_at(header, 8);
        let mut size = u64::from(u32_at(header, 24));
        let mut compressed_size = u64::from(u32_at(header, 20));
        let mut header_offset = u64::from(u32_at(header, 42));
        let disk_start = u16_at(header, 34);
        let mut unicode_name = None;
        for (id, data) in extra_fields(extra)? {
            match id {
                0x0001 => {
                    let mut cursor = 0;
                    let mut take = |value: &mut u64| -> Result<(), ZipError> {
                        let bytes = data
                            .get(cursor..cursor + 8)
                            .ok_or(ZipError::Invalid("short ZIP64 extra field"))?;
                        *value = u64_at(bytes, 0);
                        cursor += 8;
                        Ok(())
                    };
                    if size == 0xFFFF_FFFF {
                        take(&mut size)?;
                    }
                    if compressed_size == 0xFFFF_FFFF {
                        take(&mut compressed_size)?;
                    }
                    if header_offset == 0xFFFF_FFFF {
                        take(&mut header_offset)?;
                    }
                }
                // Info-ZIP Unicode Path (APPNOTE 4.6.9): used only when its
                // CRC-32 matches the header's name bytes.
                0x7075
                    if data.len() >= 5
                        && data[0] == 1
                        && u32_at(data, 1) == crate::crc32(name_bytes) =>
                {
                    if let Ok(name) = std::str::from_utf8(&data[5..]) {
                        unicode_name = Some(name.to_owned());
                    }
                }
                _ => {}
            }
        }
        if disk_start != 0 && disk_start != 0xFFFF {
            return Err(ZipError::Unsupported("split or spanned archives"));
        }
        let (name, name_is_exact) = if let Some(name) = unicode_name {
            (name, true)
        } else if flags & FLAG_UTF8 != 0 || name_bytes.is_ascii() {
            match std::str::from_utf8(name_bytes) {
                Ok(name) => (name.to_owned(), true),
                Err(_) => (String::from_utf8_lossy(name_bytes).into_owned(), false),
            }
        } else {
            // Without the UTF-8 flag the name is in IBM code page 437, but
            // many tools write UTF-8 anyway; accept names that decode.
            match std::str::from_utf8(name_bytes) {
                Ok(name) => (name.to_owned(), true),
                Err(_) => (String::from_utf8_lossy(name_bytes).into_owned(), false),
            }
        };
        entries.push(ZipEntry {
            name,
            name_is_exact,
            method: Method::from_code(u16_at(header, 10)),
            flags,
            crc32: u32_at(header, 16),
            compressed_size,
            size,
            header_offset,
            modified: DosDateTime::from_dos(u16_at(header, 14), u16_at(header, 12)),
            made_by_host: (u16_at(header, 4) >> 8) as u8,
            external_attributes: u32_at(header, 38),
        });
        offset = end;
    }
    Ok(entries)
}

fn extra_fields(mut extra: &[u8]) -> Result<Vec<(u16, &[u8])>, ZipError> {
    let mut fields = Vec::new();
    while extra.len() >= 4 {
        let id = u16_at(extra, 0);
        let len = usize::from(u16_at(extra, 2));
        let data = extra
            .get(4..4 + len)
            .ok_or(ZipError::Invalid("extra field overruns its header"))?;
        fields.push((id, data));
        extra = &extra[4 + len..];
    }
    Ok(fields)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_components_reject_escapes_and_unportable_names() {
        assert_eq!(safe_components("a/b/c.txt").unwrap(), ["a", "b", "c.txt"]);
        assert_eq!(safe_components("a\\b").unwrap(), ["a", "b"]);
        assert_eq!(safe_components("./a//b/").unwrap(), ["a", "b"]);
        for name in [
            "/etc/passwd",
            "\\x",
            "../x",
            "a/../../x",
            "C:/x",
            "a/con.txt",
            "a/LPT1",
            "trailing.",
            "bad|name",
            "",
            "./",
        ] {
            assert!(safe_components(name).is_err(), "{name}");
        }
        assert!(safe_components("COM10").is_ok());
    }
}
