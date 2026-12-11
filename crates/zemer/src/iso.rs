use std::{
    ffi::OsString,
    fs::{self, File, OpenOptions},
    io::BufWriter,
    path::{Path, PathBuf},
    time::SystemTime,
};

use iso9660::{IsoBuildOptions, IsoBuilder, IsoImage};

const USAGE: &str = "usage: zemer iso inspect [--json] <image.iso> | zemer iso extract [--json] <image.iso> <new-output-dir> | zemer iso create [--json] [--overwrite] [--no-joliet] [--volume-id <label>] <image.iso> <source-dir>";

pub struct IsoReport {
    pub action: &'static str,
    pub image: PathBuf,
    pub volume_id: String,
    pub entries: Vec<IsoEntryReport>,
    pub output: Option<PathBuf>,
}

pub struct IsoEntryReport {
    pub path: String,
    pub directory: bool,
    pub size: u64,
}

pub fn run(args: &[OsString]) -> Result<IsoReport, String> {
    let mut overwrite = false;
    let mut joliet = true;
    let mut volume_id = None;
    let mut positional = Vec::new();
    let mut arguments = args.iter();
    while let Some(argument) = arguments.next() {
        match argument.to_str() {
            Some("--json") => {}
            Some("--overwrite") => overwrite = true,
            Some("--no-joliet") => joliet = false,
            Some("--volume-id") => {
                let value = arguments
                    .next()
                    .and_then(|value| value.to_str())
                    .ok_or_else(|| USAGE.to_owned())?;
                volume_id = Some(value.to_owned());
            }
            _ => positional.push(argument),
        }
    }
    let create_flags = overwrite || !joliet || volume_id.is_some();
    match positional.first().and_then(|argument| argument.to_str()) {
        Some("inspect") if positional.len() == 2 && !create_flags => {
            inspect(Path::new(positional[1]))
        }
        Some("extract") if positional.len() == 3 && !create_flags => {
            extract(Path::new(positional[1]), Path::new(positional[2]))
        }
        Some("create") if positional.len() == 3 => create(
            Path::new(positional[1]),
            Path::new(positional[2]),
            volume_id,
            joliet,
            overwrite,
        ),
        _ => Err(USAGE.to_owned()),
    }
}

fn create(
    image: &Path,
    source: &Path,
    volume_id: Option<String>,
    joliet: bool,
    overwrite: bool,
) -> Result<IsoReport, String> {
    if !overwrite && fs::symlink_metadata(image).is_ok() {
        return Err(format!(
            "{}: output already exists; pass --overwrite to replace it",
            image.display()
        ));
    }
    let volume_id = match volume_id {
        Some(volume_id) => volume_id,
        None => fs::canonicalize(source)
            .map_err(|error| format!("{}: {error}", source.display()))?
            .file_name()
            .and_then(|name| name.to_str())
            .filter(|name| !name.trim().is_empty())
            .unwrap_or("CDROM")
            .to_owned(),
    };
    let options = IsoBuildOptions {
        volume_id,
        joliet,
        created: SystemTime::now(),
    };
    let builder = IsoBuilder::from_directory(source, options)
        .map_err(|error| format!("{}: {error}", source.display()))?;
    let mut temporary = image.as_os_str().to_owned();
    temporary.push(".zemer-partial");
    let temporary = PathBuf::from(temporary);
    let result = (|| {
        let file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .map_err(|error| format!("{}: {error}", temporary.display()))?;
        let mut writer = BufWriter::new(file);
        builder
            .write(&mut writer)
            .map_err(|error| format!("{}: {error}", image.display()))?;
        writer
            .into_inner()
            .map_err(|error| format!("{}: {error}", image.display()))?
            .sync_all()
            .map_err(|error| format!("{}: {error}", image.display()))?;
        if overwrite && cfg!(windows) && image.exists() {
            fs::remove_file(image).map_err(|error| format!("{}: {error}", image.display()))?;
        }
        fs::rename(&temporary, image).map_err(|error| format!("{}: {error}", image.display()))
    })();
    if let Err(error) = result {
        let _ = fs::remove_file(&temporary);
        return Err(error);
    }
    let mut report = inspect(image)?;
    report.action = "create";
    Ok(report)
}

fn inspect(path: &Path) -> Result<IsoReport, String> {
    let file = open_image(path)?;
    let image = IsoImage::new(file).map_err(|error| format!("{}: {error}", path.display()))?;
    let volume_id = image.volume_id().to_owned();
    let entries = image
        .entries()
        .iter()
        .map(|entry| IsoEntryReport {
            path: entry.path().join("/"),
            directory: entry.is_directory(),
            size: entry.len(),
        })
        .collect();
    Ok(IsoReport {
        action: "inspect",
        image: path.to_owned(),
        volume_id,
        entries,
        output: None,
    })
}

fn extract(image_path: &Path, output: &Path) -> Result<IsoReport, String> {
    let file = open_image(image_path)?;
    let mut image =
        IsoImage::new(file).map_err(|error| format!("{}: {error}", image_path.display()))?;
    let volume_id = image.volume_id().to_owned();
    let entries = image
        .entries()
        .iter()
        .map(|entry| IsoEntryReport {
            path: entry.path().join("/"),
            directory: entry.is_directory(),
            size: entry.len(),
        })
        .collect();
    image
        .extract_to(output)
        .map_err(|error| format!("{}: {error}", output.display()))?;
    Ok(IsoReport {
        action: "extract",
        image: image_path.to_owned(),
        volume_id,
        entries,
        output: Some(output.to_owned()),
    })
}

fn open_image(path: &Path) -> Result<File, String> {
    File::open(path).map_err(|error| format!("{}: {error}", path.display()))
}
