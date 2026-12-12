// Symphonia
// Copyright (c) 2019-2022 The Project Symphonia Developers.
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
// Modified for Zemer: ported from symphonia-bundle-mp3 0.5.5. The format
// reader and codec registry are replaced by `Mp3Decoder`.

//! MPEG-1, MPEG-2 and MPEG-2.5 audio decoding (layers 1, 2 and 3) for Zemer.
//!
//! The decoding code is ported from Symphonia's `symphonia-bundle-mp3` and is
//! distributed under the Mozilla Public License 2.0, unlike most of Zemer.
//! [`Mp3Decoder`] reads an elementary MPEG audio stream, such as an `.mp3`
//! file, with leading ID3v2 tags and Xing/Info/LAME gapless information.

#![forbid(unsafe_code)]
#![allow(clippy::all)]
#![allow(dead_code)]

mod common;
mod decoder;
mod header;
mod layer1;
mod layer12;
mod layer2;
mod layer3;
mod reader;
mod synthesis;

pub use reader::{Mp3Decoder, Mp3StreamInfo};
