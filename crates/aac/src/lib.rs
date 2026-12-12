// Symphonia
// Copyright (c) 2019-2022 The Project Symphonia Developers.
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
// Modified for Zemer: ported from symphonia-codec-aac 0.5.5. The format
// reader and codec registry are replaced by `AacDecoder` and
// `AacFrameDecoder`.

//! AAC-LC decoding for Zemer.
//!
//! The decoding code is ported from Symphonia's `symphonia-codec-aac` and is
//! distributed under the Mozilla Public License 2.0, unlike most of Zemer.
//! [`AacDecoder`] reads an ADTS stream, such as an `.aac` file.
//! [`AacFrameDecoder`] decodes raw AAC frames for a container that carries
//! an AudioSpecificConfig, such as MP4.
//!
//! Only the Low Complexity profile, mono or stereo, is supported. HE-AAC
//! (SBR and parametric stereo) streams decode their AAC-LC core only, at half
//! the output sample rate, when the transport signals AAC-LC.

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
