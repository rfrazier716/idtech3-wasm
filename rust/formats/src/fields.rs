/// Little-endian values, one after the other. Records are whole when they get
/// here, so there is always a next one.
pub struct Fields<'a>(pub(crate) &'a [u8]);

impl Fields<'_> {
    pub(crate) fn skip(&mut self, bytes: usize) {
        self.0 = &self.0[bytes..];
    }

    pub(crate) fn int(&mut self) -> i32 {
        let (value, rest) = self.0.split_first_chunk().expect("a whole record");
        self.0 = rest;
        i32::from_le_bytes(*value)
    }

    pub(crate) fn short(&mut self) -> u16 {
        let (value, rest) = self.0.split_first_chunk().expect("a whole record");
        self.0 = rest;
        u16::from_le_bytes(*value)
    }

    pub(crate) fn float(&mut self) -> f32 {
        f32::from_bits(self.int() as u32)
    }

    pub(crate) fn bytes<const N: usize>(&mut self) -> [u8; N] {
        let (value, rest) = self.0.split_first_chunk().expect("a whole record");
        self.0 = rest;
        *value
    }

    pub(crate) fn pair(&mut self) -> [f32; 2] {
        [self.float(), self.float()]
    }

    pub(crate) fn vector(&mut self) -> [f32; 3] {
        [self.float(), self.float(), self.float()]
    }

    pub(crate) fn ints3(&mut self) -> [i32; 3] {
        [self.int(), self.int(), self.int()]
    }
}
