/// One 32-bit guest value: a `vmMain` argument, a trap argument, or the
/// result of either. The ABI carries no type information, so a float
/// travels as its bits and the receiver decides how to read them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(transparent)]
pub struct Word(u32);

impl Word {
    pub const fn from_u32(value: u32) -> Self {
        Self(value)
    }

    pub const fn from_i32(value: i32) -> Self {
        Self(value as u32)
    }

    pub const fn from_f32(value: f32) -> Self {
        Self(value.to_bits())
    }

    pub const fn as_u32(self) -> u32 {
        self.0
    }

    pub const fn as_i32(self) -> i32 {
        self.0 as i32
    }

    pub const fn as_f32(self) -> f32 {
        f32::from_bits(self.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_one_guest_word() {
        assert_eq!(size_of::<Word>(), 4);
        assert_eq!(align_of::<Word>(), 4);
    }

    #[test]
    fn integers_keep_their_bits() {
        assert_eq!(Word::from_i32(-1).as_u32(), u32::MAX);
        assert_eq!(Word::from_u32(0x8000_0000).as_i32(), i32::MIN);
    }

    #[test]
    fn floats_travel_as_bits_not_as_converted_integers() {
        assert_eq!(Word::from_f32(1.0).as_u32(), 0x3f80_0000);
        assert_eq!(Word::from_i32(1).as_f32().to_bits(), 1);
        assert_eq!(Word::from_f32(-0.0).as_u32(), 0x8000_0000);
        assert!(Word::from_u32(0x7fc1_2345).as_f32().is_nan());
    }
}
