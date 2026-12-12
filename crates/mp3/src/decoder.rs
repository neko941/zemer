// Symphonia
// Copyright (c) 2019-2022 The Project Symphonia Developers.
//
// This Source Code Form is subject to the terms of the Mozilla Public
// License, v. 2.0. If a copy of the MPL was not distributed with this
// file, You can obtain one at https://mozilla.org/MPL/2.0/.
//
// Modified for Zemer: the decoder takes whole frames as byte slices instead
// of Symphonia packets, keeps one state per layer, and leaves gapless
// trimming to the stream reader.

use symphonia_core::audio::{AudioBuffer, Signal};
use symphonia_core::errors::{decode_error, Result};
use symphonia_core::io::{BufReader, FiniteStream};

use crate::common::*;
use crate::{header, layer1, layer2, layer3};

/// MPEG-1, MPEG-2 and MPEG-2.5 audio layer 1, 2 and 3 frame decoder.
pub(crate) struct FrameDecoder {
    layer1: Option<layer1::Layer1>,
    layer2: Option<layer2::Layer2>,
    layer3: Option<Box<layer3::Layer3>>,
    buf: AudioBuffer<f32>,
}

impl FrameDecoder {
    pub(crate) fn new() -> Self {
        Self {
            layer1: None,
            layer2: None,
            layer3: None,
            buf: AudioBuffer::unused(),
        }
    }

    /// Decodes one frame, header included, into planar samples.
    pub(crate) fn decode(&mut self, frame: &[u8]) -> Result<&AudioBuffer<f32>> {
        if let Err(error) = self.decode_inner(frame) {
            self.buf.clear();
            return Err(error);
        }
        Ok(&self.buf)
    }

    fn decode_inner(&mut self, frame: &[u8]) -> Result<()> {
        let mut reader = BufReader::new(frame);
        let header = header::read_frame_header(&mut reader)?;

        // The frame should be the size stated in the header.
        if header.frame_size != reader.bytes_available() as usize {
            return decode_error("mpa: invalid packet length");
        }

        // The audio buffer can only be created after the first frame is decoded.
        if self.buf.is_unused() {
            self.buf = AudioBuffer::new(1152, header.spec());
        } else if self.buf.spec() != &header.spec() {
            return decode_error("mpa: invalid audio buffer signal spec for packet");
        }

        self.buf.clear();

        match header.layer {
            MpegLayer::Layer1 => self.layer1.get_or_insert_with(layer1::Layer1::new).decode(
                &mut reader,
                &header,
                &mut self.buf,
            ),
            MpegLayer::Layer2 => self.layer2.get_or_insert_with(layer2::Layer2::new).decode(
                &mut reader,
                &header,
                &mut self.buf,
            ),
            MpegLayer::Layer3 => self
                .layer3
                .get_or_insert_with(|| Box::new(layer3::Layer3::new()))
                .decode(&mut reader, &header, &mut self.buf),
        }
    }
}
