//! Typed word access to the stock wire layouts. The words are the
//! stock `entityState_t` / `playerState_t` fields in stock order; which
//! word means what is the game's and the netcode's business, not the
//! contract's, so nothing here names a field.

use abi::{EntityState, PlayerState, Word};

macro_rules! words {
    ($name:ident, $layout:ty, $len:expr, $what:literal) => {
        #[doc = concat!("`", $what, "` as its stock words, uninterpreted.")]
        #[derive(Clone, Copy, Debug, PartialEq, Eq)]
        pub struct $name($layout);

        impl $name {
            /// Words in the stock layout.
            pub const LEN: usize = $len;

            /// All zero, as a fresh guest allocation reads.
            pub const fn zeroed() -> Self {
                Self([Word::from_u32(0); $len])
            }

            /// Wraps words already in the stock layout (the qagame
            /// adapter copies them out of guest memory by offset).
            pub const fn from_words(words: $layout) -> Self {
                Self(words)
            }

            /// The words, for the host's netcode and snapshot code.
            pub const fn words(&self) -> &$layout {
                &self.0
            }

            /// Word `index`, `None` past the layout.
            pub fn word(&self, index: usize) -> Option<Word> {
                self.0.get(index).copied()
            }

            /// Writes word `index`; returns false (and writes
            /// nothing) past the layout.
            pub fn set_word(&mut self, index: usize, value: Word) -> bool {
                match self.0.get_mut(index) {
                    Some(slot) => {
                        *slot = value;
                        true
                    }
                    None => false,
                }
            }
        }

        impl Default for $name {
            fn default() -> Self {
                Self::zeroed()
            }
        }
    };
}

words!(EntityWords, EntityState, 52, "entityState_t");
words!(PlayerWords, PlayerState, 117, "playerState_t");

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn word_access_is_bounded_by_the_stock_layout() {
        let mut state = EntityWords::zeroed();
        assert!(state.set_word(51, Word::from_i32(-3)));
        assert_eq!(state.word(51).map(Word::as_i32), Some(-3));
        assert!(!state.set_word(52, Word::from_i32(1)));
        assert_eq!(state.word(52), None);
        assert_eq!(PlayerWords::LEN, 117);
    }
}
