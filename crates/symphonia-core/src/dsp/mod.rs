// Symphonia
// Copyright (c) 2019-2022 The Project Symphonia Developers.
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
// Modified for Zemer: ported from symphonia-core 0.5.5; unused parts removed,
// `lazy_static` replaced by std::sync::LazyLock and the code reformatted.

//! The `dsp` module provides efficient implementations of common signal processing algorithms.

pub mod complex;
pub mod fft;
pub mod mdct;
