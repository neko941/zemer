use std::{
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io::BufReader,
    path::{Path, PathBuf},
};

use zip::{DosDateTime, ExtractOptions, Method, ZipArchive, ZipWriter};

pub struct ZipReport {
    pub action: &'static str,
    pub archive: PathBuf,
    pub entries: Vec<ZipEntryReport>,
    pub output: Option<PathBuf>,
}

pub struct ZipEntryReport {
    pub path: String,
    pub directory: bool,
    pub size: u64,
    pub compressed_size: u64,
    pub method: &'static str,
}

const USAGE: &str = "usage: zemer zip list [--json] <archive.zip> | zemer zip test [--json] <archive.zip> | zemer zip extract [--json] [--overwrite] <archive.zip> <output-dir> | zemer zip create [--json] [--store] [--overwrite] <archive.zip> <file-or-dir>...";

pub fn run(args: &[OsString]) -> Result<ZipReport, String> {
    let mut overwrite = false;
    let mut store = false;
    let mut positional = Vec::new();
    for argument in args {
        match argument.to_str() {
            Some("--json") => {}
            Some("--overwrite") => overwrite = true,
            Some("--store") => store = true,
            _ => positional.push(argument),
        }
    }
    match positional.first().and_then(|argument| argument.to_str()) {
        Some("list") if positional.len() == 2 && !overwrite && !store => {
            let archive = Path::new(positional[1]);
            Ok(report("list", archive, &open(archive)?, None))
        }
        Some("test") if positional.len() == 2 && !overwrite && !store => {
            let path = Path::new(positional[1]);
            let mut archive = open(path)?;
            archive
                .test()
                .map_err(|error| format!("{}: {error}", path.display()))?;
            Ok(report("test", path, &archive, None))
        }
        Some("extract") if positional.len() == 3 && !store => {
            let path = Path::new(positional[1]);
            let output = Path::new(positional[2]);
            let mut archive = open(path)?;
            archive
                .extract_to(output, ExtractOptions { overwrite })
                .map_err(|error| format!("{}: {error}", path.display()))?;
            Ok(report("extract", path, &archive, Some(output)))
        }
        Some("create") if positional.len() >= 3 => {
            let path = Path::new(positional[1]);
            let inputs: Vec<&Path> = positional[2..].iter().map(Path::new).collect();
            create(path, &inputs, store, overwrite)?;
            Ok(report("create", path, &open(path)?, None))
        }
        _ => Err(USAGE.to_owned()),
    }
}

fn open(path: &Path) -> Result<ZipArchive<BufReader<File>>, String> {
    let file = File::open(path).map_err(|error| format!("{}: {error}", path.display()))?;
    ZipArchive::new(BufReader::new(file)).map_err(|error| format!("{}: {error}", path.display()))
}

fn report(
    action: &'static str,
    path: &Path,
    archive: &ZipArchive<BufReader<File>>,
    output: Option<&Path>,
) -> ZipReport {
    ZipReport {
        action,
        archive: path.to_owned(),
        entries: archive
            .entries()
            .iter()
            .map(|entry| ZipEntryReport {
                path: entry.name().to_owned(),
                directory: entry.is_directory(),
                size: entry.size(),
                compressed_size: entry.compressed_size(),
                method: entry.method().name(),
            })
            .collect(),
        output: output.map(Path::to_owned),
    }
}

/// One file or directory to archive, with its name inside the archive.
struct Source {
    path: PathBuf,
    name: String,
    directory: bool,
}

fn collect(path: &Path, name: String, sources: &mut Vec<Source>) -> Result<(), String> {
    let metadata =
        fs::symlink_metadata(path).map_err(|error| format!("{}: {error}", path.display()))?;
    if metadata.file_type().is_symlink() {
        return Err(format!(
            "{}: symbolic links are not archived",
            path.display()
        ));
    }
    if metadata.is_dir() {
        sources.push(Source {
            path: path.to_owned(),
            name: name.clone(),
            directory: true,
        });
        let mut children = fs::read_dir(path)
            .map_err(|error| format!("{}: {error}", path.display()))?
            .map(|entry| entry.map(|entry| entry.path()))
            .collect::<Result<Vec<_>, _>>()
            .map_err(|error| format!("{}: {error}", path.display()))?;
        children.sort();
        for child in children {
            let child_name = file_name(&child)?;
            collect(&child, format!("{name}/{child_name}"), sources)?;
        }
    } else {
        sources.push(Source {
            path: path.to_owned(),
            name,
            directory: false,
        });
    }
    Ok(())
}

fn file_name(path: &Path) -> Result<String, String> {
    path.file_name()
        .and_then(|name| name.to_str())
        .map(str::to_owned)
        .ok_or_else(|| format!("{}: name is not valid Unicode", path.display()))
}

fn create(archive: &Path, inputs: &[&Path], store: bool, overwrite: bool) -> Result<(), String> {
    if !overwrite && fs::symlink_metadata(archive).is_ok() {
        return Err(format!(
            "{}: output already exists; pass --overwrite to replace it",
            archive.display()
        ));
    }
    let mut sources = Vec::new();
    for input in inputs {
        let canonical =
            fs::canonicalize(input).map_err(|error| format!("{}: {error}", input.display()))?;
        collect(input, file_name(&canonical)?, &mut sources)?;
    }
    let mut temporary = archive.as_os_str().to_owned();
    temporary.push(".zemer-partial");
    let temporary = PathBuf::from(temporary);
    let result = (|| {
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .map_err(|error| format!("{}: {error}", temporary.display()))?;
        let mut writer = ZipWriter::new(std::io::BufWriter::new(file))
            .map_err(|error| format!("{}: {error}", archive.display()))?;
        let method = if store {
            Method::Stored
        } else {
            Method::Deflated
        };
        for source in &sources {
            let modified = fs::metadata(&source.path)
                .and_then(|metadata| metadata.modified())
                .map(DosDateTime::from_system_time)
                .unwrap_or_default();
            let added = if source.directory {
                writer.add_directory(&source.name, modified)
            } else {
                let file = File::open(&source.path)
                    .map_err(|error| format!("{}: {error}", source.path.display()))?;
                let size = file
                    .metadata()
                    .map_err(|error| format!("{}: {error}", source.path.display()))?
                    .len();
                writer.add_file(&source.name, BufReader::new(file), size, modified, method)
            };
            added.map_err(|error| format!("{}: {error}", source.path.display()))?;
        }
        let file = writer
            .finish(b"")
            .map_err(|error| format!("{}: {error}", archive.display()))?;
        file.into_inner()
            .map_err(|error| format!("{}: {error}", archive.display()))?
            .sync_all()
            .map_err(|error| format!("{}: {error}", archive.display()))?;
        if overwrite && cfg!(windows) && archive.exists() {
            fs::remove_file(archive).map_err(|error| format!("{}: {error}", archive.display()))?;
        }
        fs::rename(&temporary, archive).map_err(|error| format!("{}: {error}", archive.display()))
    })();
    if result.is_err() {
        let _ = fs::remove_file(&temporary);
    }
    result
}
