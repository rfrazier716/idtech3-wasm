//! All material definitions, by name.
use alloc::vec::Vec;
use core::cmp::Ordering;
use core::ops::Range;

use formats::script::{Token, Tokens, condense, text_of};

/// Why a script is left out as a whole. One broken definition would otherwise
/// swallow those behind it, in other files too.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ScriptFault<'a> {
    /// No `{` after the name. `found` is what is there instead, with its line.
    NotOpened {
        name: &'a [u8],
        line: usize,
        found: Option<(&'a [u8], usize)>,
    },
    /// The text ends before the matching `}`.
    NotClosed { name: &'a [u8], line: usize },
}

/// The scripts of a set of packs, on their way into a library.
#[derive(Debug, Default)]
pub struct ScriptSet {
    files: Vec<Vec<u8>>,
}

#[derive(Debug)]
struct Definition {
    name: Range<usize>,
    /// Everything behind the name.
    body: usize,
}

/// Where each material is defined. Case does not matter in names. If several
/// definitions have the same name, the one in the script added last counts,
/// and within a script the first.
#[derive(Debug, Default)]
pub struct MaterialLibrary {
    /// The condensed scripts, the last one first, and a NUL: until materials
    /// are parsed here, C reads the text in place.
    text: Vec<u8>,
    /// Sorted by name, each name once.
    definitions: Vec<Definition>,
}

fn compare_names(a: &[u8], b: &[u8]) -> Ordering {
    a.iter()
        .map(u8::to_ascii_lowercase)
        .cmp(b.iter().map(u8::to_ascii_lowercase))
}

/// The tokens that name definitions. An empty name (`""`) ends the text: that
/// is how the format has always been read.
fn next_name<'a>(tokens: &mut Tokens<'a>) -> Option<Token<'a>> {
    tokens.next().filter(|token| !token.text.is_empty())
}

fn check(script: &[u8]) -> Result<(), ScriptFault<'_>> {
    let mut tokens = Tokens::new(script);
    while let Some(Token {
        text: name, start, ..
    }) = next_name(&mut tokens)
    {
        let brace = tokens.next();
        if brace.is_none_or(|token| token.text != b"{") {
            let found = brace
                .filter(|token| !token.text.is_empty())
                .map(|token| (token.text, tokens.line_at(token.start)));
            return Err(ScriptFault::NotOpened {
                name,
                line: tokens.line_at(start),
                found,
            });
        }
        if !tokens.skip_block(1) {
            return Err(ScriptFault::NotClosed {
                name,
                line: tokens.line_at(start),
            });
        }
    }
    Ok(())
}

impl ScriptSet {
    /// Adds a script, unless it has a fault.
    pub fn add<'a>(&mut self, script: &'a [u8]) -> Result<(), ScriptFault<'a>> {
        check(script)?;
        self.files.push(text_of(script).to_vec());
        Ok(())
    }

    pub fn into_library(self) -> MaterialLibrary {
        // Joined before condensing: an open comment or quote at the end of
        // one script reaches into the next.
        let mut joined = Vec::with_capacity(self.files.iter().map(|file| file.len() + 1).sum());
        for file in self.files.into_iter().rev() {
            joined.extend_from_slice(&file);
            joined.push(b'\n');
        }
        let mut text = condense(&joined);
        text.push(0);
        MaterialLibrary::new(text)
    }
}

impl MaterialLibrary {
    fn new(text: Vec<u8>) -> Self {
        let mut library = Self::default();
        let mut tokens = Tokens::new(&text);
        while let Some(Token {
            text: name,
            start,
            end,
        }) = next_name(&mut tokens)
        {
            // The first definition of a name counts.
            if let Err(place) = library.position(&text, name) {
                // Quotes are not part of the name.
                let start = start + usize::from(text[start] == b'"');
                let name = start..start + name.len();
                library
                    .definitions
                    .insert(place, Definition { name, body: end });
            }
            tokens.skip_block(0);
        }
        library.text = text;
        library
    }

    /// Where a name is in the sorted list, or else where it belongs.
    fn position(&self, text: &[u8], name: &[u8]) -> Result<usize, usize> {
        self.definitions
            .binary_search_by(|known| compare_names(&text[known.name.clone()], name))
    }

    /// The text behind the name of a material. It starts with the definition,
    /// normally `{`, and goes on to the NUL behind all scripts.
    pub fn find(&self, name: &[u8]) -> Option<&[u8]> {
        let index = self.position(&self.text, name).ok()?;
        Some(&self.text[self.definitions[index].body..])
    }
}
