//! Range decoder shared by the SILK and CELT layers (RFC 6716, section 4.1).
//!
//! The decoder never fails: corrupt input yields well-defined (but
//! meaningless) symbols, as the specification requires, and [`EcDecoder::error`]
//! records that a symbol was out of range.

pub(crate) const BITRES: u32 = 3;

const SYM_BITS: u32 = 8;
const CODE_BITS: u32 = 32;
const CODE_EXTRA: u32 = 7;
const CODE_TOP: u32 = 1 << (CODE_BITS - 1);
const CODE_BOT: u32 = CODE_TOP >> SYM_BITS;
const WINDOW_SIZE: u32 = 32;

#[inline]
pub(crate) fn ilog(value: u32) -> u32 {
    u32::BITS - value.leading_zeros()
}

pub(crate) struct EcDecoder<'a> {
    buf: &'a [u8],
    storage: usize,
    end_offs: usize,
    end_window: u32,
    nend_bits: u32,
    nbits_total: u32,
    offs: usize,
    rng: u32,
    val: u32,
    rem: u32,
    error: bool,
}

impl<'a> EcDecoder<'a> {
    pub(crate) fn new(buf: &'a [u8]) -> Self {
        let mut dec = Self {
            buf,
            storage: buf.len(),
            end_offs: 0,
            end_window: 0,
            nend_bits: 0,
            nbits_total: CODE_BITS + 1 - ((CODE_BITS - CODE_EXTRA) / SYM_BITS) * SYM_BITS,
            offs: 0,
            rng: 1 << CODE_EXTRA,
            val: 0,
            rem: 0,
            error: false,
        };
        dec.rem = dec.read_byte();
        dec.val = dec.rng - 1 - (dec.rem >> (SYM_BITS - CODE_EXTRA));
        dec.normalize();
        dec
    }

    /// Total bytes the decoder may read from either end.
    pub(crate) fn storage(&self) -> usize {
        self.storage
    }

    /// Shrinks the readable region, as Opus does when trailing bytes carry a
    /// redundant CELT frame.
    pub(crate) fn shrink_storage(&mut self, bytes: usize) {
        self.storage = self.storage.saturating_sub(bytes);
    }

    pub(crate) fn error(&self) -> bool {
        self.error
    }

    pub(crate) fn rng(&self) -> u32 {
        self.rng
    }

    fn read_byte(&mut self) -> u32 {
        if self.offs < self.storage {
            let byte = self.buf[self.offs];
            self.offs += 1;
            u32::from(byte)
        } else {
            0
        }
    }

    fn read_byte_from_end(&mut self) -> u32 {
        if self.end_offs < self.storage {
            self.end_offs += 1;
            u32::from(self.buf[self.storage - self.end_offs])
        } else {
            0
        }
    }

    fn normalize(&mut self) {
        while self.rng <= CODE_BOT {
            self.nbits_total += SYM_BITS;
            self.rng <<= SYM_BITS;
            let mut sym = self.rem;
            self.rem = self.read_byte();
            sym = ((sym << SYM_BITS) | self.rem) >> (SYM_BITS - CODE_EXTRA);
            self.val = ((self.val << SYM_BITS) + (0xFF & !sym)) & (CODE_TOP - 1);
        }
    }

    pub(crate) fn decode(&mut self, ft: u32) -> u32 {
        let ext = self.rng / ft;
        let s = self.val / ext;
        ft - (s + 1).min(ft)
    }

    pub(crate) fn decode_bin(&mut self, bits: u32) -> u32 {
        let ext = self.rng >> bits;
        let s = self.val / ext;
        (1 << bits) - (s + 1).min(1 << bits)
    }

    pub(crate) fn update(&mut self, fl: u32, fh: u32, ft: u32) {
        let ext = self.rng / ft;
        let s = ext * (ft - fh);
        self.val = self.val.wrapping_sub(s);
        self.rng = if fl > 0 {
            ext * (fh - fl)
        } else {
            self.rng - s
        };
        self.normalize();
    }

    pub(crate) fn bit_logp(&mut self, logp: u32) -> bool {
        let r = self.rng;
        let d = self.val;
        let s = r >> logp;
        let ret = d < s;
        if !ret {
            self.val = d - s;
        }
        self.rng = if ret { s } else { r - s };
        self.normalize();
        ret
    }

    pub(crate) fn icdf(&mut self, icdf: &[u8], ftb: u32) -> usize {
        let mut s = self.rng;
        let d = self.val;
        let r = s >> ftb;
        let mut ret = 0;
        let mut t;
        loop {
            t = s;
            s = r * u32::from(icdf[ret]);
            if d >= s {
                break;
            }
            ret += 1;
        }
        self.val = d - s;
        self.rng = t - s;
        self.normalize();
        ret
    }

    pub(crate) fn uint(&mut self, ft: u32) -> u32 {
        debug_assert!(ft > 1);
        let ft = ft - 1;
        let mut ftb = ilog(ft);
        if ftb > 8 {
            ftb -= 8;
            let ft1 = (ft >> ftb) + 1;
            let s = self.decode(ft1);
            self.update(s, s + 1, ft1);
            let t = (s << ftb) | self.bits(ftb);
            if t <= ft {
                return t;
            }
            self.error = true;
            ft
        } else {
            let ft = ft + 1;
            let s = self.decode(ft);
            self.update(s, s + 1, ft);
            s
        }
    }

    pub(crate) fn bits(&mut self, bits: u32) -> u32 {
        if bits == 0 {
            return 0;
        }
        let mut window = self.end_window;
        let mut available = self.nend_bits;
        if available < bits {
            loop {
                window |= self.read_byte_from_end() << available;
                available += SYM_BITS;
                if available > WINDOW_SIZE - SYM_BITS {
                    break;
                }
            }
        }
        let ret = window & ((1_u64 << bits) - 1) as u32;
        window = if bits >= 32 { 0 } else { window >> bits };
        available -= bits;
        self.end_window = window;
        self.nend_bits = available;
        self.nbits_total += bits;
        ret
    }

    pub(crate) fn tell(&self) -> i32 {
        self.nbits_total as i32 - ilog(self.rng) as i32
    }

    pub(crate) fn tell_frac(&self) -> i32 {
        let nbits = self.nbits_total << BITRES;
        let mut l = ilog(self.rng);
        let mut r = self.rng >> (l - 16);
        for _ in 0..BITRES {
            r = (r * r) >> 15;
            let b = r >> 16;
            l = (l << 1) | b;
            r >>= b;
        }
        nbits as i32 - l as i32
    }

    /// Adds raw bits that were consumed outside the coder, as CELT does when
    /// a frame is silent.
    pub(crate) fn skip_to_end(&mut self) {
        let total = (self.storage * 8) as i32;
        let tell = self.tell();
        if total > tell {
            self.nbits_total += (total - tell) as u32;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_input_decodes_without_panicking() {
        let mut dec = EcDecoder::new(&[]);
        assert_eq!(dec.tell(), 1);
        let _ = dec.bit_logp(15);
        let _ = dec.uint(300);
        let _ = dec.bits(7);
        assert!(dec.tell() > 1);
    }

    #[test]
    fn tell_frac_starts_at_one_bit() {
        let dec = EcDecoder::new(&[0x55, 0xAA]);
        assert_eq!(dec.tell(), 1);
        assert_eq!(dec.tell_frac(), 8);
    }
}
