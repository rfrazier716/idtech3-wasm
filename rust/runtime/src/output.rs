//! What the console says, and the errors it raises, as values: whoever
//! called it prints the text and raises the error once it has returned.
use alloc::string::String;
use alloc::vec::Vec;

/// Text queued for the console, one entry per print.
#[derive(Default, Debug)]
pub struct Output {
    texts: Vec<Vec<u8>>,
}

impl Output {
    pub fn print(&mut self, text: &[u8]) {
        if !text.is_empty() {
            self.texts.push(text.to_vec());
        }
    }

    pub fn take(&mut self) -> Vec<Vec<u8>> {
        core::mem::take(&mut self.texts)
    }

    pub fn is_empty(&self) -> bool {
        self.texts.is_empty()
    }
}

/// An error that ends what the engine was doing (`Com_Error`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fault {
    /// Ends the program (`ERR_FATAL`).
    Fatal(String),
    /// Ends the game in progress (`ERR_DROP`).
    Drop(String),
}
