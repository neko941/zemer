//! C interface to the parts of Zemer that work on whole signals in memory:
//! filters, convolution, resampling, loudness, WAVE files and MIDI files.
//!
//! It is built as a shared library (`zemer_ffi.dll`, `libzemer_ffi.so` or
//! `libzemer_ffi.dylib`), so that other languages can use Zemer without files
//! in between. `include/zemer.h` declares the functions.
//!
//! Audio is `f64`, one channel after another ("planar"): sample `i` of channel
//! `c` is at `c * frames + i`. Second-order sections are six numbers each: `b0
//! b1 b2 a0 a1 a2`. Functions return 0, or a negative error whose text
//! [`zemer_last_error`] gives for the calling thread. Memory that Zemer
//! allocates goes back through [`zemer_free_audio`] or [`zemer_free_bytes`].
//!
//! This is the only crate of the workspace with `unsafe` code. Every function
//! here trusts its caller that pointers are valid for the stated lengths; null
//! pointers and impossible sizes are refused.

#![allow(clippy::missing_safety_doc)] // The contract above holds for all of them.

mod midi_events;

use std::{
    cell::RefCell,
    ffi::{CStr, CString, c_char},
    fs::File,
    io::BufReader,
    panic::{AssertUnwindSafe, catch_unwind},
    slice,
};

use filter::{Band, Section, SectionFilter};
use wav::{WavDecoder, WavWriter};
use zemer_core::{
    AudioDecoder, AudioEncoder, AudioSpec, PcmBuffer, SampleFormat, Samples, convert_sample_format,
};

/// Changes whenever a function changes in a way that breaks its callers.
pub const ABI_VERSION: u32 = 1;

const ERROR: i32 = -1;

thread_local! {
    static LAST_ERROR: RefCell<CString> = RefCell::new(CString::default());
}

/// Runs a function body, keeping its error text and stopping panics at the
/// language boundary.
fn guard(body: impl FnOnce() -> Result<(), String>) -> i32 {
    let message = match catch_unwind(AssertUnwindSafe(body)) {
        Ok(Ok(())) => return 0,
        Ok(Err(message)) => message,
        Err(_) => "internal error in zemer".to_owned(),
    };
    let message = CString::new(message.replace('\0', " ")).unwrap_or_default();
    LAST_ERROR.with(|last| *last.borrow_mut() = message);
    ERROR
}

fn text(error: impl std::fmt::Display) -> String {
    error.to_string()
}

/// Borrows caller memory. Any length is fine for a slice that is never larger
/// than `isize::MAX` bytes.
unsafe fn input<'a, T>(pointer: *const T, length: usize) -> Result<&'a [T], String> {
    check(pointer, length)?;
    if length == 0 {
        return Ok(&[]);
    }
    // SAFETY: the caller vouches for `length` readable values at `pointer`,
    // which `check` has found non-null, aligned and of a possible size.
    Ok(unsafe { slice::from_raw_parts(pointer, length) })
}

unsafe fn output<'a, T>(pointer: *mut T, length: usize) -> Result<&'a mut [T], String> {
    check(pointer, length)?;
    if length == 0 {
        return Ok(&mut []);
    }
    // SAFETY: as for `input`, and the caller vouches that nothing else uses
    // the memory during the call.
    Ok(unsafe { slice::from_raw_parts_mut(pointer, length) })
}

fn check<T>(pointer: *const T, length: usize) -> Result<(), String> {
    if length == 0 {
        return Ok(());
    }
    if pointer.is_null() || !pointer.is_aligned() {
        return Err("a pointer is null or misaligned".to_owned());
    }
    match length.checked_mul(size_of::<T>()) {
        Some(bytes) if isize::try_from(bytes).is_ok() => Ok(()),
        _ => Err("a length is too large".to_owned()),
    }
}

fn total(channels: usize, frames: usize) -> Result<usize, String> {
    channels
        .checked_mul(frames)
        .ok_or_else(|| "a length is too large".to_owned())
}

fn split(samples: &[f64], channels: usize) -> Vec<&[f64]> {
    match samples.len() / channels.max(1) {
        0 => vec![&[]; channels],
        frames => samples.chunks_exact(frames).collect(),
    }
}

unsafe fn sections(values: *const f64, count: usize) -> Result<Vec<Section>, String> {
    // SAFETY: passed on from the caller.
    unsafe { input(values, total(count, 6)?) }?
        .chunks_exact(6)
        .map(|c| Section::new([c[0], c[1], c[2]], [c[3], c[4], c[5]]).map_err(text))
        .collect()
}

#[unsafe(no_mangle)]
pub extern "C" fn zemer_abi_version() -> u32 {
    ABI_VERSION
}

/// Text of the calling thread's last error. Valid until its next failing call.
#[unsafe(no_mangle)]
pub extern "C" fn zemer_last_error() -> *const c_char {
    LAST_ERROR.with(|last| last.borrow().as_ptr())
}

/// Designs a Butterworth filter. `kind` is 0 for low-pass and 1 for high-pass
/// at `low` Hz, and 2 for band-pass from `low` to `high`. `result` has room for
/// `capacity` sections; `order` is always enough. Their number goes to `count`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zemer_butterworth(
    kind: u32,
    order: usize,
    low: f64,
    high: f64,
    sample_rate: f64,
    result: *mut f64,
    capacity: usize,
    count: *mut usize,
) -> i32 {
    guard(|| {
        let band = match kind {
            0 => Band::LowPass(low),
            1 => Band::HighPass(low),
            2 => Band::BandPass(low, high),
            _ => return Err("unknown filter kind".to_owned()),
        };
        let designed = filter::butterworth(order, band, sample_rate).map_err(text)?;
        if designed.len() > capacity {
            return Err("no room for the filter sections".to_owned());
        }
        // SAFETY: passed on from the caller.
        let (values, count) = unsafe {
            (
                output(result, total(designed.len(), 6)?)?,
                output(count, 1)?,
            )
        };
        for (values, section) in values.chunks_exact_mut(6).zip(&designed) {
            let ([b0, b1, b2], [a1, a2]) = (section.b, section.a);
            values.copy_from_slice(&[b0, b1, b2, 1.0, a1, a2]);
        }
        count[0] = designed.len();
        Ok(())
    })
}

/// Filters every channel in place, starting from silence.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zemer_filter(
    samples: *mut f64,
    channels: usize,
    frames: usize,
    coefficients: *const f64,
    section_count: usize,
) -> i32 {
    guard(|| {
        // SAFETY: passed on from the caller.
        let (samples, sections) = unsafe {
            (
                output(samples, total(channels, frames)?)?,
                sections(coefficients, section_count)?,
            )
        };
        let mut filter = SectionFilter::new(&sections, channels);
        for (channel, samples) in samples.chunks_exact_mut(frames.max(1)).enumerate() {
            filter.process(channel, samples);
        }
        Ok(())
    })
}

/// Filters every channel in place, forwards and then backwards.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zemer_filter_zero_phase(
    samples: *mut f64,
    channels: usize,
    frames: usize,
    coefficients: *const f64,
    section_count: usize,
) -> i32 {
    guard(|| {
        // SAFETY: passed on from the caller.
        let (samples, sections) = unsafe {
            (
                output(samples, total(channels, frames)?)?,
                sections(coefficients, section_count)?,
            )
        };
        samples
            .chunks_exact_mut(frames.max(1))
            .try_for_each(|samples| filter::filter_zero_phase(&sections, samples))
            .map_err(text)
    })
}

/// Complex gain of a filter at `count` frequencies in Hz, as pairs of real and
/// imaginary part in `result`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zemer_frequency_response(
    coefficients: *const f64,
    section_count: usize,
    frequencies: *const f64,
    count: usize,
    sample_rate: f64,
    result: *mut f64,
) -> i32 {
    guard(|| {
        // SAFETY: passed on from the caller.
        let (sections, frequencies, result) = unsafe {
            (
                sections(coefficients, section_count)?,
                input(frequencies, count)?,
                output(result, total(count, 2)?)?,
            )
        };
        let response = filter::frequency_response(&sections, frequencies, sample_rate);
        for (pair, value) in result.chunks_exact_mut(2).zip(response) {
            pair.copy_from_slice(&[value.re, value.im]);
        }
        Ok(())
    })
}

/// Writes the first `length` samples of the convolution of two signals.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zemer_convolve(
    signal: *const f64,
    signal_length: usize,
    impulse: *const f64,
    impulse_length: usize,
    result: *mut f64,
    length: usize,
) -> i32 {
    guard(|| {
        // SAFETY: passed on from the caller.
        let (signal, impulse, result) = unsafe {
            (
                input(signal, signal_length)?,
                input(impulse, impulse_length)?,
                output(result, length)?,
            )
        };
        result.copy_from_slice(&filter::convolve(signal, impulse, length));
        Ok(())
    })
}

/// Resamples one channel by `up / down`, which may be the new and the old
/// rate, with the sharp filter. `length` must be `ceil(frames * up / down)`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zemer_resample(
    samples: *const f64,
    frames: usize,
    up: u32,
    down: u32,
    result: *mut f64,
    length: usize,
) -> i32 {
    guard(|| {
        // SAFETY: passed on from the caller.
        let (samples, result) = unsafe { (input(samples, frames)?, output(result, length)?) };
        let resampled = resample::resample_sharp(samples, up, down).map_err(text)?;
        if resampled.len() != length {
            return Err("wrong length for the resampled signal".to_owned());
        }
        result.copy_from_slice(&resampled);
        Ok(())
    })
}

/// Integrated BS.1770 loudness in LUFS of at least 400 ms of audio.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zemer_loudness(
    samples: *const f64,
    channels: usize,
    frames: usize,
    sample_rate: u32,
    result: *mut f64,
) -> i32 {
    guard(|| {
        // SAFETY: passed on from the caller.
        let (samples, result) = unsafe {
            (
                input(samples, total(channels, frames)?)?,
                output(result, 1)?,
            )
        };
        let count = u16::try_from(channels).map_err(text)?;
        let weights = loudness::channel_weights(count, None).map_err(text)?;
        result[0] = loudness::integrated_loudness(&split(samples, channels), sample_rate, &weights)
            .map_err(text)?;
        Ok(())
    })
}

/// Highest true peak of all channels in dBTP.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zemer_true_peak(
    samples: *const f64,
    channels: usize,
    frames: usize,
    result: *mut f64,
) -> i32 {
    guard(|| {
        // SAFETY: passed on from the caller.
        let (samples, result) = unsafe {
            (
                input(samples, total(channels, frames)?)?,
                output(result, 1)?,
            )
        };
        result[0] = loudness::true_peak(&split(samples, channels)).map_err(text)?;
        Ok(())
    })
}

/// Audio read by [`zemer_read_wav`].
#[repr(C)]
pub struct ZemerAudio {
    /// `channels * frames` samples, one channel after another.
    pub samples: *mut f64,
    pub channels: usize,
    pub frames: usize,
    pub sample_rate: u32,
}

unsafe fn path(path: *const c_char) -> Result<String, String> {
    if path.is_null() {
        return Err("the path is null".to_owned());
    }
    // SAFETY: the caller vouches for a string that ends in a zero byte.
    unsafe { CStr::from_ptr(path) }
        .to_str()
        .map(str::to_owned)
        .map_err(|_| "the path is not UTF-8".to_owned())
}

/// Reads a whole WAVE file. `path_utf8` is UTF-8 on every system. Integer
/// samples are scaled so that full scale is 1.0. Release the result with
/// [`zemer_free_audio`].
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zemer_read_wav(path_utf8: *const c_char, result: *mut ZemerAudio) -> i32 {
    guard(|| {
        // SAFETY: passed on from the caller.
        let (path, result) = unsafe { (path(path_utf8)?, output(result, 1)?) };
        let named = |error: &dyn std::fmt::Display| format!("{path}: {error}");
        let file = File::open(&path).map_err(|error| named(&error))?;
        let mut decoder = WavDecoder::new(BufReader::new(file)).map_err(|error| named(&error))?;
        let spec = decoder.spec();
        let channels = usize::from(spec.channels());
        let mut interleaved = Vec::new();
        while let Some(block) = decoder.read_frames(65_536).map_err(|error| named(&error))? {
            let block =
                convert_sample_format(&block, SampleFormat::Float64).map_err(|e| named(&e))?;
            let Samples::F64(values) = block.samples() else {
                unreachable!("Float64 conversion returns Float64 samples")
            };
            interleaved.extend_from_slice(values);
        }
        let frames = interleaved.len() / channels;
        let mut planar: Vec<f64> = Vec::with_capacity(interleaved.len());
        for channel in 0..channels {
            planar.extend(interleaved.iter().skip(channel).step_by(channels));
        }
        result[0] = ZemerAudio {
            samples: Box::into_raw(planar.into_boxed_slice()).cast(),
            channels,
            frames,
            sample_rate: spec.sample_rate(),
        };
        Ok(())
    })
}

/// Releases audio from [`zemer_read_wav`]. Calling it twice is harmless.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zemer_free_audio(audio: *mut ZemerAudio) {
    // SAFETY: the caller vouches for a pointer to audio that zemer filled in.
    let Some(audio) = (unsafe { audio.as_mut() }) else {
        return;
    };
    let samples = std::mem::replace(&mut audio.samples, std::ptr::null_mut());
    if !samples.is_null() {
        let length = audio.channels * audio.frames;
        // SAFETY: `samples` came from a boxed slice of this length, and the
        // null pointer left behind keeps it from being released again.
        drop(unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(samples, length)) });
    }
}

/// Writes a WAVE file, replacing an existing one. `bits` is 16, 24 or 32 for
/// integer samples, which must lie within -1.0 to 1.0, or -32 or -64 for float.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zemer_write_wav(
    path_utf8: *const c_char,
    samples: *const f64,
    channels: usize,
    frames: usize,
    sample_rate: u32,
    bits: i32,
) -> i32 {
    guard(|| {
        // SAFETY: passed on from the caller.
        let (path, samples) =
            unsafe { (path(path_utf8)?, input(samples, total(channels, frames)?)?) };
        let format = match bits {
            16 => SampleFormat::PcmI16,
            24 => SampleFormat::PcmI24,
            32 => SampleFormat::PcmI32,
            -32 => SampleFormat::Float32,
            -64 => SampleFormat::Float64,
            _ => return Err("unknown sample size".to_owned()),
        };
        let count = u16::try_from(channels).map_err(text)?;
        let source = AudioSpec::new(sample_rate, count, SampleFormat::Float64).map_err(text)?;
        let target = AudioSpec::new(sample_rate, count, format).map_err(text)?;
        // Check everything before an existing file is touched.
        if bits > 0 && samples.iter().any(|value| !(-1.0..=1.0).contains(value)) {
            return Err(format!("{path}: samples lie outside -1.0 to 1.0"));
        }
        let named = |error: &dyn std::fmt::Display| format!("{path}: {error}");
        let file = File::create(&path).map_err(|error| named(&error))?;
        let mut writer = WavWriter::new(file, target).map_err(|error| named(&error))?;
        let planar = split(samples, channels);
        for start in (0..frames).step_by(65_536) {
            let end = frames.min(start + 65_536);
            let mut block = Vec::with_capacity((end - start) * channels);
            for frame in start..end {
                block.extend(planar.iter().map(|channel| channel[frame]));
            }
            let block = PcmBuffer::new(source, Samples::F64(block)).map_err(|e| named(&e))?;
            let block = convert_sample_format(&block, format).map_err(|e| named(&e))?;
            writer.write_block(&block).map_err(|error| named(&error))?;
        }
        writer.finish().map_err(|error| named(&error))?;
        Ok(())
    })
}

/// Bytes returned by the MIDI functions.
#[repr(C)]
pub struct ZemerBytes {
    pub data: *mut u8,
    pub length: usize,
}

fn give(bytes: Vec<u8>) -> ZemerBytes {
    let length = bytes.len();
    ZemerBytes {
        data: Box::into_raw(bytes.into_boxed_slice()).cast(),
        length,
    }
}

/// Reads the bytes of a MIDI file into a flat list of events. All numbers are
/// little-endian: format (u16), division as in the file (u16) and track count
/// (u32), then for each event its track (u32), delta time in ticks (u32), status
/// byte (u8), data length (u32) and data. The data of a meta event (status 0xFF)
/// starts with its type.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zemer_midi_decode(
    file: *const u8,
    length: usize,
    result: *mut ZemerBytes,
) -> i32 {
    guard(|| {
        // SAFETY: passed on from the caller.
        let (file, result) = unsafe { (input(file, length)?, output(result, 1)?) };
        let parsed = midi::MidiFile::parse(file).map_err(text)?;
        result[0] = give(midi_events::encode(&parsed)?);
        Ok(())
    })
}

/// The reverse of [`zemer_midi_decode`]: turns a list of events into the bytes
/// of a MIDI file.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zemer_midi_encode(
    events: *const u8,
    length: usize,
    result: *mut ZemerBytes,
) -> i32 {
    guard(|| {
        // SAFETY: passed on from the caller.
        let (events, result) = unsafe { (input(events, length)?, output(result, 1)?) };
        let file = midi_events::decode(events)?;
        result[0] = give(file.to_bytes().map_err(text)?);
        Ok(())
    })
}

/// Releases bytes from the MIDI functions. Calling it twice is harmless.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn zemer_free_bytes(bytes: *mut ZemerBytes) {
    // SAFETY: the caller vouches for a pointer to bytes that zemer filled in.
    let Some(bytes) = (unsafe { bytes.as_mut() }) else {
        return;
    };
    let data = std::mem::replace(&mut bytes.data, std::ptr::null_mut());
    if !data.is_null() {
        // SAFETY: `data` came from a boxed slice of this length, and the null
        // pointer left behind keeps it from being released again.
        drop(unsafe { Box::from_raw(std::ptr::slice_from_raw_parts_mut(data, bytes.length)) });
    }
}

#[cfg(test)]
mod tests;
