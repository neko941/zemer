//! ISO 9660 image creation (ECMA-119, 4th edition) with an optional Joliet
//! supplementary tree.
//!
//! The primary tree uses interchange level 1 identifiers (8.3 names made of
//! d-characters), so any ISO 9660 reader can list it. The Joliet tree keeps
//! the original names as UCS-2 (up to 64 code units), which is what Windows,
//! macOS and Linux show when it is present. Both trees point at the same file
//! extents. Files of 4 GiB or more are stored as multi-extent files.

use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use crate::{IsoError, LOGICAL_BLOCK_SIZE};

const BLOCK: usize = LOGICAL_BLOCK_SIZE as usize;
/// Largest extent that still fits the 32-bit data length and ends on a block.
const MAX_EXTENT: u64 = 0xFFFF_F800;
/// ECMA-119 6.8.2.1: the hierarchy has at most eight levels, root included.
const MAX_DIRECTORY_DEPTH: usize = 7;
const MAX_DIRECTORIES: usize = 65_535;
const MAX_JOLIET_UNITS: usize = 64;

/// Where the bytes of a file in the image come from.
pub enum IsoFileSource {
    Path(PathBuf),
    Bytes(Vec<u8>),
}

/// Settings for a new image.
#[derive(Clone, Debug)]
pub struct IsoBuildOptions {
    /// Volume label. The primary descriptor gets it as upper-case
    /// d-characters (32 at most); the Joliet descriptor keeps up to 16 UCS-2
    /// characters of it.
    pub volume_id: String,
    /// Write a Joliet supplementary volume descriptor and tree.
    pub joliet: bool,
    /// Volume creation and modification time.
    pub created: SystemTime,
}

impl Default for IsoBuildOptions {
    fn default() -> Self {
        Self {
            volume_id: "CDROM".to_owned(),
            joliet: true,
            created: SystemTime::now(),
        }
    }
}

/// What [`IsoBuilder::write`] wrote.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct IsoWriteSummary {
    pub blocks: u32,
    pub directories: usize,
    pub files: usize,
}

struct DirNode {
    modified: SystemTime,
    dirs: BTreeMap<String, usize>,
    files: BTreeMap<String, usize>,
    folded: BTreeSet<String>,
    depth: usize,
}

struct FileNode {
    modified: SystemTime,
    size: u64,
    source: IsoFileSource,
}

/// Collects a directory tree and writes it as an ISO 9660 image.
pub struct IsoBuilder {
    options: IsoBuildOptions,
    dirs: Vec<DirNode>,
    files: Vec<FileNode>,
}

impl IsoBuilder {
    pub fn new(options: IsoBuildOptions) -> Result<Self, IsoError> {
        if options.volume_id.trim().is_empty() {
            return Err(IsoError::Invalid("volume identifier is empty"));
        }
        Ok(Self {
            dirs: vec![DirNode {
                modified: options.created,
                dirs: BTreeMap::new(),
                files: BTreeMap::new(),
                folded: BTreeSet::new(),
                depth: 0,
            }],
            files: Vec::new(),
            options,
        })
    }

    /// Builds an image tree from everything below `source`. Symbolic links
    /// and special files are refused, so the image holds what is on disk.
    pub fn from_directory(source: &Path, options: IsoBuildOptions) -> Result<Self, IsoError> {
        let metadata = fs::symlink_metadata(source)?;
        if !metadata.is_dir() {
            return Err(IsoError::Invalid("source is not a directory"));
        }
        let mut builder = Self::new(options)?;
        builder.dirs[0].modified = metadata.modified().unwrap_or(builder.options.created);
        let mut pending = vec![(source.to_path_buf(), Vec::<String>::new())];
        while let Some((directory, path)) = pending.pop() {
            let mut names = Vec::new();
            for entry in fs::read_dir(&directory)? {
                let entry = entry?;
                let name = entry
                    .file_name()
                    .into_string()
                    .map_err(|_| IsoError::Unsupported("file name is not valid Unicode"))?;
                names.push((name, entry.path()));
            }
            names.sort();
            for (name, full) in names {
                let metadata = fs::symlink_metadata(&full)?;
                let modified = metadata.modified().unwrap_or(builder.options.created);
                let mut child = path.clone();
                child.push(name);
                let parts = child.iter().map(String::as_str).collect::<Vec<_>>();
                if metadata.file_type().is_symlink() {
                    return Err(IsoError::Unsupported("symbolic links cannot be stored"));
                } else if metadata.is_dir() {
                    builder.add_directory(&parts, modified)?;
                    pending.push((full, child));
                } else if metadata.is_file() {
                    builder.add_file(
                        &parts,
                        IsoFileSource::Path(full),
                        metadata.len(),
                        modified,
                    )?;
                } else {
                    return Err(IsoError::Unsupported("special files cannot be stored"));
                }
            }
        }
        Ok(builder)
    }

    /// Adds a directory, creating missing parents with the same time.
    pub fn add_directory(&mut self, path: &[&str], modified: SystemTime) -> Result<(), IsoError> {
        self.directory_index(path, modified, true).map(|_| ())
    }

    /// Adds a file of `size` bytes; missing parent directories are created.
    pub fn add_file(
        &mut self,
        path: &[&str],
        source: IsoFileSource,
        size: u64,
        modified: SystemTime,
    ) -> Result<(), IsoError> {
        let (name, parents) = path
            .split_last()
            .ok_or(IsoError::Invalid("file path is empty"))?;
        validate_input_name(name)?;
        if let IsoFileSource::Bytes(bytes) = &source {
            if bytes.len() as u64 != size {
                return Err(IsoError::Invalid("file size does not match its bytes"));
            }
        }
        let parent = self.directory_index(parents, self.options.created, false)?;
        let folded = name.to_lowercase();
        if !self.dirs[parent].folded.insert(folded) {
            return Err(IsoError::Invalid(
                "two entries in a directory differ only by case",
            ));
        }
        let index = self.files.len();
        self.files.push(FileNode {
            modified,
            size,
            source,
        });
        self.dirs[parent].files.insert((*name).to_owned(), index);
        Ok(())
    }

    fn directory_index(
        &mut self,
        path: &[&str],
        modified: SystemTime,
        set_time: bool,
    ) -> Result<usize, IsoError> {
        let mut current = 0;
        for (position, name) in path.iter().enumerate() {
            validate_input_name(name)?;
            if let Some(&existing) = self.dirs[current].dirs.get(*name) {
                current = existing;
                if set_time && position + 1 == path.len() {
                    self.dirs[current].modified = modified;
                }
                continue;
            }
            if !self.dirs[current].folded.insert(name.to_lowercase()) {
                return Err(IsoError::Invalid(
                    "two entries in a directory differ only by case",
                ));
            }
            let depth = self.dirs[current].depth + 1;
            if depth > MAX_DIRECTORY_DEPTH {
                return Err(IsoError::Limit(
                    "ISO 9660 allows at most 8 directory levels",
                ));
            }
            if self.dirs.len() == MAX_DIRECTORIES {
                return Err(IsoError::Limit("ISO 9660 allows at most 65535 directories"));
            }
            let index = self.dirs.len();
            self.dirs.push(DirNode {
                modified,
                dirs: BTreeMap::new(),
                files: BTreeMap::new(),
                folded: BTreeSet::new(),
                depth,
            });
            self.dirs[current].dirs.insert((*name).to_owned(), index);
            current = index;
        }
        Ok(current)
    }

    /// Writes the image. Output is sequential, so any writer works.
    pub fn write<W: Write>(self, output: W) -> Result<IsoWriteSummary, IsoError> {
        self.write_with_extent_limit(output, MAX_EXTENT)
    }

    pub(crate) fn write_with_extent_limit<W: Write>(
        mut self,
        output: W,
        extent_limit: u64,
    ) -> Result<IsoWriteSummary, IsoError> {
        let primary = View::build(&self, Scheme::Primary);
        let joliet = self
            .options
            .joliet
            .then(|| View::build(&self, Scheme::Joliet));

        // Layout: system area, descriptors, path tables, directories, files.
        let mut next = 16_u64;
        next += 1; // primary volume descriptor
        if joliet.is_some() {
            next += 1;
        }
        next += 1; // terminator
        let mut primary_layout = primary.layout(&mut next);
        let mut joliet_layout = joliet.as_ref().map(|view| view.layout(&mut next));
        primary.place_directories(&mut primary_layout, &self, extent_limit, &mut next)?;
        if let (Some(view), Some(layout)) = (&joliet, &mut joliet_layout) {
            view.place_directories(layout, &self, extent_limit, &mut next)?;
        }
        let mut file_blocks = vec![0_u32; self.files.len()];
        for (index, file) in self.files.iter().enumerate() {
            if file.size == 0 {
                continue;
            }
            file_blocks[index] = block_u32(next)?;
            next = next
                .checked_add(file.size.div_ceil(LOGICAL_BLOCK_SIZE))
                .ok_or(IsoError::Limit("image size"))?;
        }
        let total_blocks = block_u32(next)?;

        let mut out = Counting {
            inner: output,
            written: 0,
        };
        out.write_all(&vec![0; 16 * BLOCK])?;
        let volume = VolumeInfo {
            total_blocks,
            created: self.options.created,
            volume_id: &self.options.volume_id,
        };
        out.write_all(&descriptor(
            &volume,
            &primary_layout,
            &self,
            Scheme::Primary,
        ))?;
        if let Some(layout) = &joliet_layout {
            out.write_all(&descriptor(&volume, layout, &self, Scheme::Joliet))?;
        }
        let mut terminator = vec![0_u8; BLOCK];
        terminator[0] = 255;
        terminator[1..6].copy_from_slice(b"CD001");
        terminator[6] = 1;
        out.write_all(&terminator)?;

        primary.write_tables(&primary_layout, &mut out)?;
        if let (Some(view), Some(layout)) = (&joliet, &joliet_layout) {
            view.write_tables(layout, &mut out)?;
        }
        primary.write_directories(&primary_layout, &self, &file_blocks, extent_limit, &mut out)?;
        if let (Some(view), Some(layout)) = (&joliet, &joliet_layout) {
            view.write_directories(layout, &self, &file_blocks, extent_limit, &mut out)?;
        }
        let files = std::mem::take(&mut self.files);
        let mut buffer = vec![0_u8; 64 * 1024];
        for (index, file) in files.into_iter().enumerate() {
            if file.size == 0 {
                continue;
            }
            if out.written != u64::from(file_blocks[index]) * LOGICAL_BLOCK_SIZE {
                return Err(IsoError::Invalid("internal layout mismatch"));
            }
            let copied = match file.source {
                IsoFileSource::Bytes(bytes) => {
                    out.write_all(&bytes)?;
                    bytes.len() as u64
                }
                IsoFileSource::Path(path) => {
                    let mut reader = File::open(&path)?.take(file.size);
                    let mut copied = 0_u64;
                    loop {
                        let count = reader.read(&mut buffer)?;
                        if count == 0 {
                            break;
                        }
                        out.write_all(&buffer[..count])?;
                        copied += count as u64;
                    }
                    copied
                }
            };
            if copied != file.size {
                return Err(IsoError::Invalid(
                    "a source file changed size while the image was written",
                ));
            }
            pad_to_block(&mut out)?;
        }
        if out.written != u64::from(total_blocks) * LOGICAL_BLOCK_SIZE {
            return Err(IsoError::Invalid("internal layout mismatch"));
        }
        out.inner.flush()?;
        Ok(IsoWriteSummary {
            blocks: total_blocks,
            directories: self.dirs.len() - 1,
            files: file_blocks.len(),
        })
    }
}

fn validate_input_name(name: &str) -> Result<(), IsoError> {
    if name.is_empty()
        || name == "."
        || name == ".."
        || name.contains(['/', '\\', '\0'])
        || name.chars().any(char::is_control)
    {
        return Err(IsoError::Invalid("entry name is empty or not portable"));
    }
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Scheme {
    Primary,
    Joliet,
}

#[derive(Clone, Copy)]
enum Target {
    Dir(usize),
    File(usize),
}

struct Listed {
    identifier: Vec<u8>,
    target: Target,
}

/// One naming of the tree: identifiers per directory, sorted as recorded.
struct View {
    /// Identifier of each directory as its parent lists it (root: [0]).
    identifiers: Vec<Vec<u8>>,
    parents: Vec<usize>,
    listings: Vec<Vec<Listed>>,
    /// Directories in path table order (breadth first, sorted).
    order: Vec<usize>,
}

struct Layout {
    table_size: u32,
    l_table: u32,
    m_table: u32,
    numbers: Vec<u16>,
    extents: Vec<u32>,
    sizes: Vec<u32>,
}

impl View {
    fn build(builder: &IsoBuilder, scheme: Scheme) -> Self {
        let count = builder.dirs.len();
        let mut identifiers = vec![Vec::new(); count];
        let mut parents = vec![0; count];
        let mut listings: Vec<Vec<Listed>> = (0..count).map(|_| Vec::new()).collect();
        identifiers[0] = vec![0];
        for (index, dir) in builder.dirs.iter().enumerate() {
            let mut used = BTreeSet::new();
            let mut listed = Vec::new();
            let mut names = dir
                .dirs
                .iter()
                .map(|(name, &child)| (name, Target::Dir(child)))
                .chain(
                    dir.files
                        .iter()
                        .map(|(name, &file)| (name, Target::File(file))),
                )
                .collect::<Vec<_>>();
            names.sort_by(|a, b| a.0.cmp(b.0));
            for (name, target) in names {
                let is_dir = matches!(target, Target::Dir(_));
                let identifier = match scheme {
                    Scheme::Primary => primary_identifier(name, is_dir, &mut used),
                    Scheme::Joliet => joliet_identifier(name, &mut used),
                };
                if let Target::Dir(child) = target {
                    identifiers[child] = identifier.clone();
                    parents[child] = index;
                }
                listed.push(Listed { identifier, target });
            }
            listed.sort_by(|a, b| compare_identifiers(scheme, &a.identifier, &b.identifier));
            listings[index] = listed;
        }
        let mut order = vec![0];
        let mut cursor = 0;
        while cursor < order.len() {
            let dir = order[cursor];
            cursor += 1;
            for entry in &listings[dir] {
                if let Target::Dir(child) = entry.target {
                    order.push(child);
                }
            }
        }
        Self {
            identifiers,
            parents,
            listings,
            order,
        }
    }

    fn table_size(&self) -> u32 {
        self.order
            .iter()
            .map(|&dir| {
                let length = self.identifiers[dir].len();
                (8 + length + length % 2) as u32
            })
            .sum()
    }

    fn layout(&self, next: &mut u64) -> Layout {
        let table_size = self.table_size();
        let table_blocks = u64::from(table_size).div_ceil(LOGICAL_BLOCK_SIZE);
        let l_table = *next as u32;
        *next += table_blocks;
        let m_table = *next as u32;
        *next += table_blocks;
        let mut numbers = vec![0_u16; self.identifiers.len()];
        for (position, &dir) in self.order.iter().enumerate() {
            numbers[dir] = (position + 1) as u16;
        }
        Layout {
            table_size,
            l_table,
            m_table,
            numbers,
            extents: vec![0; self.identifiers.len()],
            sizes: vec![0; self.identifiers.len()],
        }
    }

    fn records_lengths(&self, dir: usize, builder: &IsoBuilder, extent_limit: u64) -> Vec<usize> {
        let mut lengths = vec![34, 34];
        for entry in &self.listings[dir] {
            let length = record_length(entry.identifier.len());
            let copies = match entry.target {
                Target::File(file) => extent_count(builder.files[file].size, extent_limit),
                Target::Dir(_) => 1,
            };
            lengths.extend(std::iter::repeat_n(length, copies as usize));
        }
        lengths
    }

    fn place_directories(
        &self,
        layout: &mut Layout,
        builder: &IsoBuilder,
        extent_limit: u64,
        next: &mut u64,
    ) -> Result<(), IsoError> {
        for &dir in &self.order {
            let mut blocks = 1_u64;
            let mut used = 0_usize;
            for length in self.records_lengths(dir, builder, extent_limit) {
                if used + length > BLOCK {
                    blocks += 1;
                    used = 0;
                }
                used += length;
            }
            let size = blocks
                .checked_mul(LOGICAL_BLOCK_SIZE)
                .and_then(|size| u32::try_from(size).ok())
                .ok_or(IsoError::Limit("directory is too large"))?;
            layout.extents[dir] = block_u32(*next)?;
            layout.sizes[dir] = size;
            *next += blocks;
        }
        Ok(())
    }

    fn write_tables<W: Write>(
        &self,
        layout: &Layout,
        out: &mut Counting<W>,
    ) -> Result<(), IsoError> {
        for big_endian in [false, true] {
            let mut table = Vec::with_capacity(layout.table_size as usize);
            for &dir in &self.order {
                let identifier = &self.identifiers[dir];
                let parent = layout.numbers[self.parents[dir]];
                table.push(identifier.len() as u8);
                table.push(0);
                if big_endian {
                    table.extend_from_slice(&layout.extents[dir].to_be_bytes());
                    table.extend_from_slice(&parent.to_be_bytes());
                } else {
                    table.extend_from_slice(&layout.extents[dir].to_le_bytes());
                    table.extend_from_slice(&parent.to_le_bytes());
                }
                table.extend_from_slice(identifier);
                if identifier.len() % 2 == 1 {
                    table.push(0);
                }
            }
            let expected = if big_endian {
                layout.m_table
            } else {
                layout.l_table
            };
            if out.written != u64::from(expected) * LOGICAL_BLOCK_SIZE {
                return Err(IsoError::Invalid("internal layout mismatch"));
            }
            out.write_all(&table)?;
            pad_to_block(out)?;
        }
        Ok(())
    }

    fn write_directories<W: Write>(
        &self,
        layout: &Layout,
        builder: &IsoBuilder,
        file_blocks: &[u32],
        extent_limit: u64,
        out: &mut Counting<W>,
    ) -> Result<(), IsoError> {
        for &dir in &self.order {
            if out.written != u64::from(layout.extents[dir]) * LOGICAL_BLOCK_SIZE {
                return Err(IsoError::Invalid("internal layout mismatch"));
            }
            let parent = self.parents[dir];
            let mut records = vec![
                directory_record(
                    &[0],
                    layout.extents[dir],
                    layout.sizes[dir],
                    0x02,
                    builder.dirs[dir].modified,
                ),
                directory_record(
                    &[1],
                    layout.extents[parent],
                    layout.sizes[parent],
                    0x02,
                    builder.dirs[parent].modified,
                ),
            ];
            for entry in &self.listings[dir] {
                match entry.target {
                    Target::Dir(child) => records.push(directory_record(
                        &entry.identifier,
                        layout.extents[child],
                        layout.sizes[child],
                        0x02,
                        builder.dirs[child].modified,
                    )),
                    Target::File(file) => {
                        let node = &builder.files[file];
                        let count = extent_count(node.size, extent_limit);
                        let mut remaining = node.size;
                        for part in 0..count {
                            let length = remaining.min(extent_limit);
                            remaining -= length;
                            let block = if node.size == 0 {
                                0
                            } else {
                                file_blocks[file]
                                    + (part * (extent_limit / LOGICAL_BLOCK_SIZE)) as u32
                            };
                            let flags = if part + 1 < count { 0x80 } else { 0 };
                            records.push(directory_record(
                                &entry.identifier,
                                block,
                                length as u32,
                                flags,
                                node.modified,
                            ));
                        }
                    }
                }
            }
            let mut used = 0;
            for record in records {
                if used + record.len() > BLOCK {
                    out.write_all(&vec![0; BLOCK - used])?;
                    used = 0;
                }
                out.write_all(&record)?;
                used += record.len();
            }
            pad_to_block(out)?;
            let end =
                u64::from(layout.extents[dir]) * LOGICAL_BLOCK_SIZE + u64::from(layout.sizes[dir]);
            if out.written != end {
                return Err(IsoError::Invalid("internal layout mismatch"));
            }
        }
        Ok(())
    }
}

fn extent_count(size: u64, extent_limit: u64) -> u64 {
    size.div_ceil(extent_limit).max(1)
}

fn record_length(identifier_length: usize) -> usize {
    33 + identifier_length + usize::from(identifier_length % 2 == 0)
}

fn directory_record(
    identifier: &[u8],
    extent: u32,
    length: u32,
    flags: u8,
    modified: SystemTime,
) -> Vec<u8> {
    let mut record = vec![0_u8; record_length(identifier.len())];
    record[0] = record.len() as u8;
    put_both_u32(&mut record[2..10], extent);
    put_both_u32(&mut record[10..18], length);
    record[18..25].copy_from_slice(&record_date(modified));
    record[25] = flags;
    put_both_u16(&mut record[28..32], 1);
    record[32] = identifier.len() as u8;
    record[33..33 + identifier.len()].copy_from_slice(identifier);
    record
}

struct VolumeInfo<'a> {
    total_blocks: u32,
    created: SystemTime,
    volume_id: &'a str,
}

fn descriptor(
    volume: &VolumeInfo<'_>,
    layout: &Layout,
    builder: &IsoBuilder,
    scheme: Scheme,
) -> Vec<u8> {
    let joliet = scheme == Scheme::Joliet;
    let mut block = vec![0_u8; BLOCK];
    block[0] = if joliet { 2 } else { 1 };
    block[1..6].copy_from_slice(b"CD001");
    block[6] = 1;
    let text = |field: &mut [u8], value: &str| {
        if joliet {
            fill_joliet(field, value);
        } else {
            fill_ascii(field, value);
        }
    };
    text(&mut block[8..40], "");
    let volume_id = if joliet {
        volume.volume_id.to_owned()
    } else {
        d_characters(volume.volume_id, 32)
    };
    text(&mut block[40..72], &volume_id);
    put_both_u32(&mut block[80..88], volume.total_blocks);
    if joliet {
        block[88..91].copy_from_slice(b"%/E");
    }
    put_both_u16(&mut block[120..124], 1);
    put_both_u16(&mut block[124..128], 1);
    put_both_u16(&mut block[128..132], LOGICAL_BLOCK_SIZE as u16);
    put_both_u32(&mut block[132..140], layout.table_size);
    block[140..144].copy_from_slice(&layout.l_table.to_le_bytes());
    block[148..152].copy_from_slice(&layout.m_table.to_be_bytes());
    let root = directory_record(
        &[0],
        layout.extents[0],
        layout.sizes[0],
        0x02,
        builder.dirs[0].modified,
    );
    block[156..190].copy_from_slice(&root);
    text(&mut block[190..318], "");
    text(&mut block[318..446], "");
    text(&mut block[446..574], "");
    text(&mut block[574..702], "ZEMER");
    text(&mut block[702..739], "");
    text(&mut block[739..776], "");
    text(&mut block[776..813], "");
    let created = volume_date(Some(volume.created));
    block[813..830].copy_from_slice(&created);
    block[830..847].copy_from_slice(&created);
    block[847..864].copy_from_slice(&volume_date(None));
    block[864..881].copy_from_slice(&volume_date(None));
    block[881] = 1;
    block
}

fn fill_ascii(field: &mut [u8], value: &str) {
    field.fill(b' ');
    let bytes = value.as_bytes();
    let count = bytes.len().min(field.len());
    field[..count].copy_from_slice(&bytes[..count]);
}

fn fill_joliet(field: &mut [u8], value: &str) {
    for pair in field.chunks_mut(2) {
        if pair.len() == 2 {
            pair.copy_from_slice(&[0, b' ']);
        } else {
            pair[0] = 0;
        }
    }
    for (index, unit) in joliet_units(value)
        .into_iter()
        .take(field.len() / 2)
        .enumerate()
    {
        field[index * 2..index * 2 + 2].copy_from_slice(&unit.to_be_bytes());
    }
}

fn joliet_units(value: &str) -> Vec<u16> {
    value
        .chars()
        .map(|character| {
            if character.is_control()
                || matches!(character, '*' | '/' | ':' | ';' | '?' | '\\')
                || u32::from(character) > 0xFFFF
            {
                u16::from(b'_')
            } else {
                u32::from(character) as u16
            }
        })
        .collect()
}

fn d_characters(value: &str, limit: usize) -> String {
    let mut mapped = value
        .chars()
        .map(|character| {
            if character.is_ascii_alphanumeric() {
                character.to_ascii_uppercase()
            } else {
                '_'
            }
        })
        .collect::<String>();
    mapped.truncate(limit);
    if mapped.is_empty() {
        mapped.push('_');
    }
    mapped
}

/// Level 1 identifier: up to eight d-characters, a dot and up to three more
/// for files (with version ";1"); eight d-characters for directories.
fn primary_identifier(name: &str, directory: bool, used: &mut BTreeSet<String>) -> Vec<u8> {
    let (base, extension) = match name.rsplit_once('.') {
        Some((base, extension)) if !directory && !base.is_empty() => {
            (d_characters(base, 8), d_characters(extension, 3))
        }
        _ => (d_characters(name, 8), String::new()),
    };
    let join = |base: &str| {
        if directory {
            base.to_owned()
        } else {
            format!("{base}.{extension}")
        }
    };
    let mut candidate = join(&base);
    let mut counter = 1_u32;
    while used.contains(&candidate) {
        let suffix = format!("_{counter}");
        let keep = 8 - suffix.len().min(8);
        let prefix = base.get(..keep.min(base.len())).unwrap_or(&base);
        candidate = join(&format!("{prefix}{suffix}"));
        counter += 1;
    }
    used.insert(candidate.clone());
    if directory {
        candidate.into_bytes()
    } else {
        format!("{candidate};1").into_bytes()
    }
}

/// Joliet identifier: the name in UCS-2 big-endian, at most 64 units.
fn joliet_identifier(name: &str, used: &mut BTreeSet<String>) -> Vec<u8> {
    let units = joliet_units(name);
    let dot = units.iter().rposition(|&unit| unit == u16::from(b'.'));
    let (base, extension) = match dot {
        Some(position) if position > 0 && units.len() - position <= 16 => {
            (units[..position].to_vec(), units[position..].to_vec())
        }
        _ => (units.clone(), Vec::new()),
    };
    let build = |suffix: &str| {
        let suffix = suffix.encode_utf16().collect::<Vec<_>>();
        let room = MAX_JOLIET_UNITS - extension.len() - suffix.len();
        let mut result = base[..base.len().min(room)].to_vec();
        result.extend_from_slice(&suffix);
        result.extend_from_slice(&extension);
        result
    };
    let mut candidate = build("");
    let mut counter = 1_u32;
    let fold = |units: &[u16]| String::from_utf16_lossy(units).to_lowercase();
    while used.contains(&fold(&candidate)) {
        candidate = build(&format!("_{counter}"));
        counter += 1;
    }
    used.insert(fold(&candidate));
    candidate
        .iter()
        .flat_map(|unit| unit.to_be_bytes())
        .collect()
}

fn compare_identifiers(scheme: Scheme, a: &[u8], b: &[u8]) -> Ordering {
    match scheme {
        Scheme::Joliet => a.cmp(b),
        Scheme::Primary => {
            // ECMA-119 9.3: compare names, then extensions, each padded with
            // spaces; versions are all 1.
            let split = |identifier: &[u8]| {
                let identifier = identifier
                    .split(|&byte| byte == b';')
                    .next()
                    .unwrap_or(identifier);
                match identifier.iter().position(|&byte| byte == b'.') {
                    Some(dot) => (identifier[..dot].to_vec(), identifier[dot + 1..].to_vec()),
                    None => (identifier.to_vec(), Vec::new()),
                }
            };
            let (a_name, a_extension) = split(a);
            let (b_name, b_extension) = split(b);
            compare_padded(&a_name, &b_name)
                .then_with(|| compare_padded(&a_extension, &b_extension))
        }
    }
}

fn compare_padded(a: &[u8], b: &[u8]) -> Ordering {
    let length = a.len().max(b.len());
    for index in 0..length {
        let left = a.get(index).copied().unwrap_or(b' ');
        let right = b.get(index).copied().unwrap_or(b' ');
        match left.cmp(&right) {
            Ordering::Equal => {}
            other => return other,
        }
    }
    Ordering::Equal
}

struct Civil {
    year: i64,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
    second: u32,
    hundredths: u32,
}

fn civil(time: SystemTime) -> Civil {
    let (seconds, hundredths) = match time.duration_since(UNIX_EPOCH) {
        Ok(duration) => (duration.as_secs() as i64, duration.subsec_millis() / 10),
        Err(error) => {
            let duration = error.duration();
            let mut seconds = -(duration.as_secs() as i64);
            let mut hundredths = 0;
            if duration.subsec_nanos() > 0 {
                seconds -= 1;
                hundredths = 99 - duration.subsec_millis() / 10;
            }
            (seconds, hundredths.min(99))
        }
    };
    let days = seconds.div_euclid(86_400);
    let of_day = seconds.rem_euclid(86_400) as u32;
    // Days since 1970-01-01 to a proleptic Gregorian date, counting in
    // 400-year eras that start on 0000-03-01.
    let shifted = days + 719_468;
    let era = shifted.div_euclid(146_097);
    let day_of_era = shifted.rem_euclid(146_097);
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_index = (5 * day_of_year + 2) / 153;
    let day = (day_of_year - (153 * month_index + 2) / 5 + 1) as u32;
    let month = if month_index < 10 {
        month_index + 3
    } else {
        month_index - 9
    } as u32;
    let year = year_of_era + era * 400 + i64::from(month <= 2);
    Civil {
        year,
        month,
        day,
        hour: of_day / 3_600,
        minute: of_day / 60 % 60,
        second: of_day % 60,
        hundredths,
    }
}

/// ECMA-119 9.1.5: seven bytes, years since 1900, all in UTC.
fn record_date(time: SystemTime) -> [u8; 7] {
    let date = civil(time);
    if date.year < 1900 {
        return [0, 1, 1, 0, 0, 0, 0];
    }
    if date.year > 2155 {
        return [255, 12, 31, 23, 59, 59, 0];
    }
    [
        (date.year - 1900) as u8,
        date.month as u8,
        date.day as u8,
        date.hour as u8,
        date.minute as u8,
        date.second as u8,
        0,
    ]
}

/// ECMA-119 8.4.26.1: sixteen digits and a UTC offset; all zero means unset.
fn volume_date(time: Option<SystemTime>) -> [u8; 17] {
    let mut field = [b'0'; 17];
    field[16] = 0;
    if let Some(time) = time {
        let date = civil(time);
        if (1..=9999).contains(&date.year) {
            let text = format!(
                "{:04}{:02}{:02}{:02}{:02}{:02}{:02}",
                date.year,
                date.month,
                date.day,
                date.hour,
                date.minute,
                date.second,
                date.hundredths
            );
            field[..16].copy_from_slice(text.as_bytes());
        }
    }
    field
}

fn put_both_u16(field: &mut [u8], value: u16) {
    field[..2].copy_from_slice(&value.to_le_bytes());
    field[2..4].copy_from_slice(&value.to_be_bytes());
}

fn put_both_u32(field: &mut [u8], value: u32) {
    field[..4].copy_from_slice(&value.to_le_bytes());
    field[4..8].copy_from_slice(&value.to_be_bytes());
}

fn block_u32(block: u64) -> Result<u32, IsoError> {
    u32::try_from(block).map_err(|_| IsoError::Limit("image is larger than 8 TiB"))
}

struct Counting<W> {
    inner: W,
    written: u64,
}

impl<W: Write> Write for Counting<W> {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        let count = self.inner.write(bytes)?;
        self.written += count as u64;
        Ok(count)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.inner.flush()
    }
}

fn pad_to_block<W: Write>(out: &mut Counting<W>) -> io::Result<()> {
    let rest = (out.written % LOGICAL_BLOCK_SIZE) as usize;
    if rest != 0 {
        out.write_all(&vec![0; BLOCK - rest])?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::{io::Cursor, time::Duration};

    use super::*;
    use crate::IsoImage;

    fn at(seconds: u64) -> SystemTime {
        UNIX_EPOCH + Duration::from_secs(seconds)
    }

    fn options(joliet: bool) -> IsoBuildOptions {
        IsoBuildOptions {
            volume_id: "Zemer test".to_owned(),
            joliet,
            created: at(1_765_432_100),
        }
    }

    fn sample(joliet: bool) -> IsoBuilder {
        let mut builder = IsoBuilder::new(options(joliet)).unwrap();
        let time = at(1_700_000_000);
        builder
            .add_file(
                &["readme.txt"],
                IsoFileSource::Bytes(b"hello".to_vec()),
                5,
                time,
            )
            .unwrap();
        builder
            .add_file(
                &["Music", "Track 01 – intro.flac"],
                IsoFileSource::Bytes(vec![7; 5000]),
                5000,
                time,
            )
            .unwrap();
        builder
            .add_file(
                &["Music", "Track 01 – outro.flac"],
                IsoFileSource::Bytes(vec![9; 2048]),
                2048,
                time,
            )
            .unwrap();
        builder
            .add_file(
                &["Music", "empty"],
                IsoFileSource::Bytes(Vec::new()),
                0,
                time,
            )
            .unwrap();
        builder.add_directory(&["Music", "Art"], time).unwrap();
        builder
    }

    fn contents(image: &mut IsoImage<Cursor<Vec<u8>>>) -> Vec<(String, bool, Vec<u8>)> {
        // Copied first: reading each file needs `image` mutably.
        let entries = image.entries().to_vec();
        let mut result = entries
            .into_iter()
            .map(|entry| {
                let mut bytes = Vec::new();
                if !entry.is_directory() {
                    image.copy_file(&entry, &mut bytes).unwrap();
                }
                (entry.path().join("/"), entry.is_directory(), bytes)
            })
            .collect::<Vec<_>>();
        result.sort();
        result
    }

    #[test]
    fn joliet_tree_keeps_original_names() {
        let mut bytes = Vec::new();
        let summary = sample(true).write(&mut bytes).unwrap();
        assert_eq!(
            bytes.len() as u64,
            u64::from(summary.blocks) * LOGICAL_BLOCK_SIZE
        );
        assert_eq!(summary.files, 4);
        assert_eq!(summary.directories, 2);
        let mut image = IsoImage::new(Cursor::new(bytes)).unwrap();
        assert_eq!(image.volume_id(), "Zemer test");
        let listed = contents(&mut image);
        let names = listed
            .iter()
            .map(|item| item.0.as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            names,
            [
                "Music",
                "Music/Art",
                "Music/Track 01 – intro.flac",
                "Music/Track 01 – outro.flac",
                "Music/empty",
                "readme.txt",
            ]
        );
        assert_eq!(listed[2].2, vec![7; 5000]);
        assert_eq!(listed[3].2, vec![9; 2048]);
        assert!(listed[4].2.is_empty());
        assert_eq!(listed[5].2, b"hello");
    }

    #[test]
    fn primary_tree_uses_level_one_names() {
        let mut bytes = Vec::new();
        sample(false).write(&mut bytes).unwrap();
        let mut image = IsoImage::new(Cursor::new(bytes)).unwrap();
        assert_eq!(image.volume_id(), "ZEMER_TEST");
        let names = contents(&mut image)
            .into_iter()
            .map(|item| item.0)
            .collect::<Vec<_>>();
        assert_eq!(
            names,
            [
                "MUSIC",
                "MUSIC/ART",
                "MUSIC/EMPTY",
                "MUSIC/TRACK_01.FLA",
                "MUSIC/TRACK__1.FLA",
                "README.TXT",
            ]
        );
    }

    #[test]
    fn descriptors_and_path_tables_agree() {
        let mut bytes = Vec::new();
        sample(true).write(&mut bytes).unwrap();
        let block = |index: usize| &bytes[index * BLOCK..(index + 1) * BLOCK];
        assert_eq!(&block(16)[..7], b"\x01CD001\x01");
        assert_eq!(&block(17)[..7], b"\x02CD001\x01");
        assert_eq!(&block(17)[88..91], b"%/E");
        assert_eq!(&block(18)[..7], b"\xffCD001\x01");
        assert_eq!(&block(16)[813..830], b"2025121105482000\0");
        for descriptor in [16, 17] {
            let descriptor = block(descriptor);
            let size = u32::from_le_bytes(descriptor[132..136].try_into().unwrap()) as usize;
            let l = u32::from_le_bytes(descriptor[140..144].try_into().unwrap()) as usize;
            let m = u32::from_be_bytes(descriptor[148..152].try_into().unwrap()) as usize;
            let l_table = &bytes[l * BLOCK..l * BLOCK + size];
            let m_table = &bytes[m * BLOCK..m * BLOCK + size];
            let root_extent = u32::from_le_bytes(descriptor[158..162].try_into().unwrap());
            let mut offset = 0;
            let mut records = Vec::new();
            while offset < size {
                let length = usize::from(l_table[offset]);
                assert_eq!(m_table[offset], l_table[offset]);
                let extent_l =
                    u32::from_le_bytes(l_table[offset + 2..offset + 6].try_into().unwrap());
                let extent_m =
                    u32::from_be_bytes(m_table[offset + 2..offset + 6].try_into().unwrap());
                let parent_l =
                    u16::from_le_bytes(l_table[offset + 6..offset + 8].try_into().unwrap());
                let parent_m =
                    u16::from_be_bytes(m_table[offset + 6..offset + 8].try_into().unwrap());
                assert_eq!((extent_l, parent_l), (extent_m, parent_m));
                records.push((
                    extent_l,
                    parent_l,
                    l_table[offset + 8..offset + 8 + length].to_vec(),
                ));
                offset += 8 + length + length % 2;
            }
            assert_eq!(offset, size);
            assert_eq!(records.len(), 3);
            assert_eq!(records[0], (root_extent, 1, vec![0]));
            assert_eq!(records[1].1, 1);
            assert_eq!(records[2].1, 2);
        }
    }

    #[test]
    fn large_files_use_multiple_extents() {
        let mut builder = IsoBuilder::new(options(true)).unwrap();
        let data = (0..10_000_u32).map(|value| value as u8).collect::<Vec<_>>();
        builder
            .add_file(
                &["big.bin"],
                IsoFileSource::Bytes(data.clone()),
                10_000,
                at(0),
            )
            .unwrap();
        let mut bytes = Vec::new();
        builder.write_with_extent_limit(&mut bytes, 4096).unwrap();
        let mut image = IsoImage::new(Cursor::new(bytes)).unwrap();
        let listed = contents(&mut image);
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].0, "big.bin");
        assert_eq!(listed[0].2, data);
    }

    #[test]
    fn many_entries_spill_directories_over_blocks() {
        let mut builder = IsoBuilder::new(options(true)).unwrap();
        for index in 0..300 {
            let name = format!("a rather long file name number {index:03}.txt");
            builder
                .add_file(
                    &["dir", &name],
                    IsoFileSource::Bytes(vec![index as u8]),
                    1,
                    at(0),
                )
                .unwrap();
        }
        let mut bytes = Vec::new();
        builder.write(&mut bytes).unwrap();
        let mut image = IsoImage::new(Cursor::new(bytes)).unwrap();
        let listed = contents(&mut image);
        assert_eq!(listed.len(), 301);
        assert_eq!(listed[1].0, "dir/a rather long file name number 000.txt");
        assert_eq!(listed[300].2, vec![43]);
    }

    #[test]
    fn rejects_case_collisions_and_deep_trees() {
        let mut builder = IsoBuilder::new(options(true)).unwrap();
        builder
            .add_file(&["A.txt"], IsoFileSource::Bytes(Vec::new()), 0, at(0))
            .unwrap();
        assert!(
            builder
                .add_file(&["a.TXT"], IsoFileSource::Bytes(Vec::new()), 0, at(0))
                .is_err()
        );
        assert!(
            builder
                .add_directory(&["1", "2", "3", "4", "5", "6", "7"], at(0))
                .is_ok()
        );
        assert!(matches!(
            builder.add_directory(&["1", "2", "3", "4", "5", "6", "7", "8"], at(0)),
            Err(IsoError::Limit(_))
        ));
        assert!(
            builder
                .add_file(&["x", ".."], IsoFileSource::Bytes(Vec::new()), 0, at(0))
                .is_err()
        );
    }

    #[test]
    fn long_joliet_names_are_shortened_and_kept_unique() {
        let mut used = BTreeSet::new();
        let long = format!("{}.wav", "x".repeat(80));
        let first = joliet_identifier(&long, &mut used);
        let second = joliet_identifier(&format!("{}y.wav", "x".repeat(80)), &mut used);
        assert_eq!(first.len(), 128);
        assert_eq!(second.len(), 128);
        assert_ne!(first, second);
        let decoded = String::from_utf16(
            &second
                .chunks(2)
                .map(|pair| u16::from_be_bytes([pair[0], pair[1]]))
                .collect::<Vec<_>>(),
        )
        .unwrap();
        assert!(decoded.ends_with("_1.wav"));
        let emoji = joliet_identifier("song🎵.mp3", &mut used);
        assert_eq!(emoji.len(), 2 * "song_.mp3".len());
    }

    #[test]
    fn dates_follow_the_gregorian_calendar() {
        assert_eq!(record_date(at(0)), [70, 1, 1, 0, 0, 0, 0]);
        assert_eq!(record_date(at(951_782_400)), [100, 2, 29, 0, 0, 0, 0]);
        assert_eq!(record_date(at(1_709_251_199)), [124, 2, 29, 23, 59, 59, 0]);
        assert_eq!(
            &volume_date(Some(at(4_102_444_800)))[..16],
            b"2100010100000000"
        );
        assert_eq!(volume_date(None), *b"0000000000000000\0");
    }
}
