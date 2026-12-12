// Symphonia
// Copyright (c) 2019-2022 The Project Symphonia Developers.
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
// Modified for Zemer: ported from symphonia-codec-aac 0.5.5. The format
// reader and codec registry are replaced by `AacDecoder`, `Mp4AacDecoder`
// and `AacFrameDecoder`.

//! AAC decoding for Zemer: AAC-LC, HE-AAC (SBR) and HE-AAC v2 (SBR and
//! parametric stereo), mono to 7.1, from ADTS streams and MP4 files.
//!
//! The AAC-LC core is ported from Symphonia's `symphonia-codec-aac` and is
//! distributed under the Mozilla Public License 2.0, unlike most of Zemer.
//! The SBR and PS tools come from the MIT-licensed `zemer-sbr` crate.
//!
//! - [`AacDecoder`] reads an ADTS stream, such as an `.aac` file.
//! - [`Mp4AacDecoder`] reads the first AAC track of an MP4 or M4A file and
//!   removes the encoder delay and padding that the file records.
//! - [`AacFrameDecoder`] decodes raw AAC frames for any container that
//!   carries an AudioSpecificConfig.
//!
//! Output is interleaved Float32 in WAVE channel order, with a speaker mask.
//! Not supported: other object types (AAC Main, SSR, LTP, ER, LD, ELD, USAC),
//! 960-sample frames, coupling channel elements, and channel layouts given
//! by a program config element.

#![forbid(unsafe_code)]
#![allow(clippy::all)]
#![allow(dead_code)]

mod aac;
mod adts;
mod common;
mod frame;
mod m4a;

pub use ::mp4::Gapless;
pub use adts::{AacDecoder, AdtsStreamInfo};
pub use frame::AacFrameDecoder;
pub use m4a::{Mp4AacDecoder, Mp4AacInfo};
