//! Clean-room ZIP archive support written from PKWARE's APPNOTE.TXT
//! (version 6.3.x) and RFC 1951 (DEFLATE).
//!
//! [`ZipArchive`] lists, tests and safely extracts archives that use the
//! stored or deflated methods, including ZIP64 sizes and offsets.
//! [`ZipWriter`] creates archives. Encrypted entries, other compression
//! methods and split or spanned archives are reported as unsupported.

use std::{fmt, io};

mod crc32;
mod deflate;
mod inflate;
mod read;
mod write;

pub use crc32::{Crc32, crc32};
pub use deflate::{Deflater, deflate};
pub use inflate::inflate;
pub use read::{ExtractOptions, ZipArchive, ZipEntry};
pub use write::{DosDateTime, ZipWriter};

/// Compression method of an entry.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Method {
    Stored,
    Deflated,
    /// Any other method number; such entries can be listed but not read.
    Other(u16),
}

impl Method {
    pub(crate) fn from_code(code: u16) -> Self {
        match code {
            0 => Self::Stored,
            8 => Self::Deflated,
            other => Self::Other(other),
        }
    }

    pub(crate) fn code(self) -> u16 {
        match self {
            Self::Stored => 0,
            Self::Deflated => 8,
            Self::Other(code) => code,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Stored => "stored",
            Self::Deflated => "deflated",
            Self::Other(_) => "other",
        }
    }
}

#[derive(Debug)]
pub enum ZipError {
    Io(io::Error),
    Invalid(&'static str),
    Unsupported(&'static str),
    Limit(&'static str),
    /// An entry name that cannot be extracted safely.
    UnsafePath(String),
    /// A file already exists and overwriting was not requested.
    Exists(String),
}

impl fmt::Display for ZipError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io(error) => error.fmt(f),
            Self::Invalid(message) => write!(f, "invalid ZIP archive: {message}"),
            Self::Unsupported(message) => write!(f, "unsupported ZIP feature: {message}"),
            Self::Limit(message) => write!(f, "ZIP limit exceeded: {message}"),
            Self::UnsafePath(name) => write!(f, "unsafe ZIP entry path: {name:?}"),
            Self::Exists(path) => write!(f, "output already exists: {path}"),
        }
    }
}

impl std::error::Error for ZipError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io(error) => Some(error),
            _ => None,
        }
    }
}

impl From<io::Error> for ZipError {
    fn from(value: io::Error) -> Self {
        Self::Io(value)
    }
}
