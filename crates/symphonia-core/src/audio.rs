// Zemer
// This file is part of zemer-symphonia-core and is distributed under the
// Mozilla Public License, v. 2.0, like the rest of this crate. If a copy of
// the MPL was not distributed with this file, You can obtain one at
// https://mozilla.org/MPL/2.0/.
//
// A small planar audio buffer with the subset of Symphonia's `AudioBuffer`
// and `Signal` interface that the ported decoders call. It is written for
// Zemer rather than copied, so the decoders keep their original calls.

//! Planar `f32` audio buffers used by the ported decoders.

use std::ops::{BitOr, BitOrAssign};

/// Speaker positions, using the WAVE `dwChannelMask` bit order.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct Channels(u32);

impl Channels {
    pub const FRONT_LEFT: Self = Self(0x1);
    pub const FRONT_RIGHT: Self = Self(0x2);
    pub const FRONT_CENTRE: Self = Self(0x4);
    pub const LFE1: Self = Self(0x8);
    pub const REAR_LEFT: Self = Self(0x10);
    pub const REAR_RIGHT: Self = Self(0x20);
    pub const FRONT_LEFT_CENTRE: Self = Self(0x40);
    pub const FRONT_RIGHT_CENTRE: Self = Self(0x80);
    pub const REAR_CENTRE: Self = Self(0x100);
    pub const SIDE_LEFT: Self = Self(0x200);
    pub const SIDE_RIGHT: Self = Self(0x400);
    /// Not part of the WAVE mask; only used by AAC layouts with more than two channels.
    pub const FRONT_LEFT_WIDE: Self = Self(0x4000_0000);
    /// Not part of the WAVE mask; only used by AAC layouts with more than two channels.
    pub const FRONT_RIGHT_WIDE: Self = Self(0x8000_0000);

    /// The raw WAVE channel mask.
    pub fn bits(self) -> u32 {
        self.0
    }

    /// The number of channels.
    pub fn count(self) -> usize {
        self.0.count_ones() as usize
    }
}

impl BitOr for Channels {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self {
        Self(self.0 | rhs.0)
    }
}

impl BitOrAssign for Channels {
    fn bitor_assign(&mut self, rhs: Self) {
        self.0 |= rhs.0;
    }
}

/// A common channel layout.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Layout {
    Mono,
    Stereo,
}

impl Layout {
    fn into_channels(self) -> Channels {
        match self {
            Layout::Mono => Channels::FRONT_LEFT,
            Layout::Stereo => Channels::FRONT_LEFT | Channels::FRONT_RIGHT,
        }
    }
}

/// Sample rate and channels of a decoded signal.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct SignalSpec {
    pub rate: u32,
    pub channels: Channels,
}

impl SignalSpec {
    pub fn new(rate: u32, channels: Channels) -> Self {
        Self { rate, channels }
    }

    pub fn new_with_layout(rate: u32, layout: Layout) -> Self {
        Self {
            rate,
            channels: layout.into_channels(),
        }
    }
}

/// Planar sample storage with a fixed capacity per channel.
#[derive(Clone, Debug)]
pub struct AudioBuffer<S> {
    planes: Vec<S>,
    spec: SignalSpec,
    capacity: usize,
    frames: usize,
}

impl<S: Copy + Default> AudioBuffer<S> {
    /// A buffer holding up to `duration` frames per channel.
    pub fn new(duration: u64, spec: SignalSpec) -> Self {
        let capacity = duration as usize;
        Self {
            planes: vec![S::default(); capacity * spec.channels.count()],
            spec,
            capacity,
            frames: 0,
        }
    }

    /// A placeholder buffer with no channels or capacity.
    pub fn unused() -> Self {
        Self {
            planes: Vec::new(),
            spec: SignalSpec::new(0, Channels::default()),
            capacity: 0,
            frames: 0,
        }
    }

    pub fn is_unused(&self) -> bool {
        self.capacity == 0
    }

    pub fn spec(&self) -> &SignalSpec {
        &self.spec
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    /// The channel's samples, starting at frame 0.
    pub fn chan(&self, channel: usize) -> &[S] {
        let start = channel * self.capacity;
        &self.planes[start..start + self.frames]
    }
}

/// The buffer operations the decoders call; mirrors Symphonia's `Signal`.
pub trait Signal<S> {
    fn frames(&self) -> usize;
    fn clear(&mut self);
    /// Marks `n` more frames as written, or every remaining frame for `None`.
    fn render_reserved(&mut self, n: Option<usize>);
    fn chan_mut(&mut self, channel: usize) -> &mut [S];
    /// Drops `start` frames from the front and `end` frames from the back.
    fn trim(&mut self, start: usize, end: usize);
}

impl<S: Copy + Default> Signal<S> for AudioBuffer<S> {
    fn frames(&self) -> usize {
        self.frames
    }

    fn clear(&mut self) {
        self.frames = 0;
    }

    fn render_reserved(&mut self, n: Option<usize>) {
        let n = n.unwrap_or(self.capacity - self.frames);
        assert!(
            self.frames + n <= self.capacity,
            "audio buffer capacity exceeded"
        );
        for channel in 0..self.spec.channels.count() {
            let start = channel * self.capacity + self.frames;
            self.planes[start..start + n].fill(S::default());
        }
        self.frames += n;
    }

    fn chan_mut(&mut self, channel: usize) -> &mut [S] {
        let start = channel * self.capacity;
        &mut self.planes[start..start + self.frames]
    }

    fn trim(&mut self, start: usize, end: usize) {
        let start = start.min(self.frames);
        let end = end.min(self.frames - start);
        if start > 0 {
            for channel in 0..self.spec.channels.count() {
                let base = channel * self.capacity;
                self.planes
                    .copy_within(base + start..base + self.frames, base);
            }
        }
        self.frames -= start + end;
    }
}
