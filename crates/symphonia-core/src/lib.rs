// Symphonia
// Copyright (c) 2019-2022 The Project Symphonia Developers.
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
// Modified for Zemer: this crate keeps only the parts of symphonia-core 0.5.5
// that the MP3 and AAC decoders use. The SIMD IMDCT, media sources, format and
// codec registries are removed, `lazy_static` and `log` are replaced by the
// macros below, and `audio` is a small planar buffer written for Zemer.

//! Support code ported from Symphonia (MPL-2.0) for Zemer's MP3 and AAC
//! decoders. See the repository's LICENSES/NOTICE file.

#![forbid(unsafe_code)]
#![allow(clippy::all)]
#![allow(dead_code)]

pub mod audio;
pub mod dsp;
pub mod errors;
pub mod io;
pub mod util;

/// Declares lazily initialised statics; replaces the `lazy_static` crate.
#[macro_export]
macro_rules! lazy_static {
    () => {};
    ($(#[$attr:meta])* $vis:vis static ref $name:ident : $t:ty = $init:expr; $($rest:tt)*) => {
        $(#[$attr])* $vis static $name: ::std::sync::LazyLock<$t> =
            ::std::sync::LazyLock::new(|| $init);
        $crate::lazy_static!($($rest)*);
    };
}

/// Discards a log message; replaces the `log` crate's macros.
#[macro_export]
macro_rules! debug {
    ($($arg:tt)*) => {{
        let _ = format_args!($($arg)*);
    }};
}

/// Discards a log message; replaces the `log` crate's macros.
#[macro_export]
macro_rules! info {
    ($($arg:tt)*) => {{
        let _ = format_args!($($arg)*);
    }};
}

/// Discards a log message; replaces the `log` crate's macros.
#[macro_export]
macro_rules! warn {
    ($($arg:tt)*) => {{
        let _ = format_args!($($arg)*);
    }};
}

/// Discards a log message; replaces the `log` crate's macros.
#[macro_export]
macro_rules! error {
    ($($arg:tt)*) => {{
        let _ = format_args!($($arg)*);
    }};
}
