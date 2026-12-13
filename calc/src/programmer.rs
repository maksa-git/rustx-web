#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WordWidth {
    Qword64,
    Dword32,
    Word16,
    Byte8,
}

impl WordWidth {
    pub fn bits(self) -> u32 {
        match self {
            WordWidth::Qword64 => 64,
            WordWidth::Dword32 => 32,
            WordWidth::Word16 => 16,
            WordWidth::Byte8 => 8,
        }
    }

    pub fn mask(self) -> u64 {
        match self {
            WordWidth::Qword64 => u64::MAX,
            WordWidth::Dword32 => 0xFFFF_FFFF,
            WordWidth::Word16 => 0xFFFF,
            WordWidth::Byte8 => 0xFF,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            WordWidth::Qword64 => "QWORD",
            WordWidth::Dword32 => "DWORD",
            WordWidth::Word16 => "WORD",
            WordWidth::Byte8 => "BYTE",
        }
    }

    pub fn next(self) -> Self {
        match self {
            WordWidth::Qword64 => WordWidth::Dword32,
            WordWidth::Dword32 => WordWidth::Word16,
            WordWidth::Word16 => WordWidth::Byte8,
            WordWidth::Byte8 => WordWidth::Qword64,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Radix {
    Hex,
    Dec,
    Oct,
    Bin,
}

impl Radix {
    pub fn base(self) -> u32 {
        match self {
            Radix::Hex => 16,
            Radix::Dec => 10,
            Radix::Oct => 8,
            Radix::Bin => 2,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BitOp {
    And,
    Or,
    Xor,
    Nand,
    Nor,
    Shl,
    Shr,
}

#[derive(Clone, Debug)]
pub struct ProgrammerState {
    pub acc: u64,
    pub pending: Option<(u64, BitOp)>,
    pub input_buf: String,
    pub fresh_entry: bool,
    pub radix: Radix,
    pub width: WordWidth,
    pub signed: bool,
}

impl Default for ProgrammerState {
    fn default() -> Self {
        Self {
            acc: 0,
            pending: None,
            input_buf: "0".into(),
            fresh_entry: true,
            radix: Radix::Dec,
            width: WordWidth::Qword64,
            signed: true,
        }
    }
}

impl ProgrammerState {
    pub fn current_u64(&self) -> u64 {
        let m = self.width.mask();
        let clean = self.input_buf.trim().replace(' ', "");
        let v = if self.radix == Radix::Dec && self.signed {
            clean.parse::<i64>().map(|x| x as u64).unwrap_or(self.acc)
        } else {
            u64::from_str_radix(clean.trim_start_matches('-'), self.radix.base()).unwrap_or(self.acc)
        };
        v & m
    }

    pub fn set_val(&mut self, val: u64) {
        let masked = val & self.width.mask();
        self.acc = masked;
        self.input_buf = self.format_in_radix(masked, self.radix);
        self.fresh_entry = true;
    }

    pub fn format_in_radix(&self, raw: u64, r: Radix) -> String {
        let v = raw & self.width.mask();
        match r {
            Radix::Hex => format!("{:X}", v),
            Radix::Dec => {
                if self.signed {
                    self.as_signed(v).to_string()
                } else {
                    v.to_string()
                }
            }
            Radix::Oct => format!("{:o}", v),
            Radix::Bin => format!("{:b}", v),
        }
    }

    pub fn as_signed(&self, raw: u64) -> i64 {
        let v = raw & self.width.mask();
        match self.width {
            WordWidth::Qword64 => v as i64,
            WordWidth::Dword32 => (v as u32 as i32) as i64,
            WordWidth::Word16 => (v as u16 as i16) as i64,
            WordWidth::Byte8 => (v as u8 as i8) as i64,
        }
    }

    pub fn flip_bit(&mut self, bit: u32) {
        if bit < self.width.bits() {
            let v = self.current_u64() ^ (1u64 << bit);
            self.set_val(v);
        }
    }

    pub fn push_digit(&mut self, ch: char) {
        let ok = ch.is_digit(self.radix.base());
        if !ok {
            return;
        }
        if self.fresh_entry || self.input_buf == "0" {
            self.input_buf.clear();
            self.fresh_entry = false;
        }
        if self.input_buf.len() < 64 {
            self.input_buf.push(ch.to_ascii_uppercase());
            self.acc = self.current_u64();
        }
    }

    pub fn backspace(&mut self) {
        if self.fresh_entry {
            self.set_val(0);
            return;
        }
        self.input_buf.pop();
        if self.input_buf.is_empty() || self.input_buf == "-" {
            self.input_buf = "0".into();
            self.fresh_entry = true;
        }
        self.acc = self.current_u64();
    }

    pub fn apply_binary(&mut self, op: BitOp) {
        let cur = self.current_u64();
        if let Some((lhs, prev)) = self.pending.take() {
            let res = eval_bit_op(lhs, cur, prev, self.width);
            self.set_val(res);
            self.pending = Some((res, op));
        } else {
            self.pending = Some((cur, op));
            self.fresh_entry = true;
        }
    }

    pub fn commit_equals(&mut self) {
        let cur = self.current_u64();
        if let Some((lhs, op)) = self.pending.take() {
            let res = eval_bit_op(lhs, cur, op, self.width);
            self.set_val(res);
        } else {
            self.set_val(cur);
        }
    }

    pub fn rol1(&mut self) {
        let b = self.width.bits();
        let v = self.current_u64();
        let next = ((v << 1) | (v >> (b - 1))) & self.width.mask();
        self.set_val(next);
    }

    pub fn ror1(&mut self) {
        let b = self.width.bits();
        let v = self.current_u64();
        let next = ((v >> 1) | (v << (b - 1))) & self.width.mask();
        self.set_val(next);
    }

    pub fn bswap(&mut self) {
        let v = self.current_u64();
        let next = match self.width {
            WordWidth::Qword64 => v.swap_bytes(),
            WordWidth::Dword32 => (v as u32).swap_bytes() as u64,
            WordWidth::Word16 => (v as u16).swap_bytes() as u64,
            WordWidth::Byte8 => v,
        };
        self.set_val(next);
    }

    pub fn ascii_preview(&self) -> String {
        let nbytes = (self.width.bits() / 8) as usize;
        let bytes = self.current_u64().to_be_bytes();
        let slice = &bytes[8 - nbytes..];
        slice
            .iter()
            .map(|&b| if (0x20..=0x7E).contains(&b) { b as char } else { '.' })
            .collect()
    }

    pub fn ipv4_preview(&self) -> String {
        let v = (self.current_u64() & 0xFFFF_FFFF) as u32;
        format!("{}.{}.{}.{}", (v >> 24) & 0xFF, (v >> 16) & 0xFF, (v >> 8) & 0xFF, v & 0xFF)
    }

    pub fn float_interpret(&self) -> String {
        let v = self.current_u64();
        if self.width == WordWidth::Dword32 {
            let bits = v as u32;
            let sign = bits >> 31;
            let exp = ((bits >> 23) & 0xFF) as i32 - 127;
            let f = f32::from_bits(bits);
            format!("f32={} (s={} exp={})", f, sign, exp)
        } else {
            let sign = v >> 63;
            let exp = ((v >> 52) & 0x7FF) as i32 - 1023;
            let f = f64::from_bits(v);
            format!("f64={:.6} (s={} exp={})", f, sign, exp)
        }
    }
}

pub fn eval_bit_op(a: u64, b: u64, op: BitOp, width: WordWidth) -> u64 {
    let m = width.mask();
    let shift_lim = width.bits() - 1;
    let res = match op {
        BitOp::And => a & b,
        BitOp::Or => a | b,
        BitOp::Xor => a ^ b,
        BitOp::Nand => !(a & b),
        BitOp::Nor => !(a | b),
        BitOp::Shl => a.wrapping_shl((b as u32).min(shift_lim)),
        BitOp::Shr => a.wrapping_shr((b as u32).min(shift_lim)),
    };
    res & m
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_widths_bits_and_ops() {
        let mut p = ProgrammerState::default();
        p.width = WordWidth::Byte8;
        p.signed = false;
        p.set_val(0xAA);
        assert_eq!(p.format_in_radix(p.current_u64(), Radix::Hex), "AA");
        p.flip_bit(0);
        assert_eq!(p.current_u64(), 0xAB);
        p.rol1();
        assert_eq!(p.current_u64(), 0x57);
        p.width = WordWidth::Dword32;
        p.set_val(0xC0A8010A);
        assert_eq!(p.ipv4_preview(), "192.168.1.10");
        p.bswap();
        assert_eq!(p.current_u64(), 0x0A01A8C0);
    }
}
