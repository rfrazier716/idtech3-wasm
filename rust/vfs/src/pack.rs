//! The directory of a pk3, which is a zip file.
use alloc::vec::Vec;
use core::cmp::Reverse;

use crate::{digest, path};

/// How much of the end of a file can hold the record that a zip ends with.
pub const TAIL: usize = 0xffff;

/// No game path is longer, so a longer name could never be asked for.
const LONGEST_NAME: usize = 255;

const END_RECORD: usize = 22;
const ENTRY_RECORD: usize = 46;

pub(crate) fn u16_at(bytes: &[u8], at: usize) -> Option<u16> {
    Some(u16::from_le_bytes(*bytes.get(at..)?.first_chunk()?))
}

pub(crate) fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(*bytes.get(at..)?.first_chunk()?))
}

/// Where the directory of a zip file is. C keeps one between two calls.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(C)]
pub struct Directory {
    pub offset: u32,
    pub length: u32,
    /// Bytes in front of the zip, which its own offsets do not count.
    pub preceding: u32,
    /// As the zip states it. It may hold fewer.
    pub files: u32,
}

impl Directory {
    /// Looks for it in `tail`, the last [`TAIL`] bytes of the file, or all of
    /// a shorter one. None if this is not a zip file. What is missing of a
    /// record that was cut off counts as 0.
    pub fn locate(tail: &[u8], file_size: u32) -> Option<Self> {
        let at = tail.windows(4).rposition(|w| w == b"PK\x05\x06")?;
        let end = (file_size as usize).checked_sub(tail.len())? + at;
        let mut record = [0; END_RECORD];
        record
            .iter_mut()
            .zip(&tail[at..])
            .for_each(|(field, &byte)| *field = byte);
        let disks = u32_at(&record, 4)?;
        let files = u16_at(&record, 8)?;
        let length = u32_at(&record, 12)?;
        let start = u32_at(&record, 16)?;
        let preceding = end.checked_sub(start.checked_add(length)? as usize)?;
        // Nothing but an end record is an empty zip, which does not count.
        if end == 0 || disks != 0 || files != u16_at(&record, 10)? {
            return None;
        }
        let preceding = preceding as u32;
        Some(Self {
            offset: start + preceding,
            length,
            preceding,
            files: files.into(),
        })
    }
}

/// Where a packed file's data is and what it has to match.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Extent {
    /// Position of the header in front of the data.
    pub header: u32,
    pub name_length: u16,
    pub method: u16,
    pub crc: u32,
    pub packed_size: u32,
    pub size: u32,
}

#[derive(Debug)]
struct Entry {
    name_start: u32,
    name_length: u8,
    extent: Extent,
}

#[derive(Debug)]
pub struct Pack {
    entries: Vec<Entry>,
    /// All names in lower case, one after the other.
    names: Vec<u8>,
    /// Entries sorted by name. Of several with one name the last comes first.
    index: Vec<u32>,
    files: u32,
    /// CRCs of the files that are not empty, in directory order: what both
    /// checksums are made of.
    contents: Vec<u32>,
    checksum: u32,
    pure_checksum: u32,
}

impl Pack {
    /// Reads the directory, up to the first record that is not one. `feed` is
    /// the server's number that keeps pure checksums from being reused.
    pub fn new(directory: &Directory, mut records: &[u8], feed: u32) -> Self {
        let mut pack = Self {
            entries: Vec::new(),
            names: Vec::new(),
            index: Vec::new(),
            files: directory.files,
            contents: Vec::new(),
            checksum: 0,
            pure_checksum: 0,
        };
        let mut contents = Vec::new();
        for _ in 0..directory.files {
            let Some((extent, name, rest)) = read_record(records, directory.preceding) else {
                break;
            };
            records = rest;
            if extent.size > 0 {
                contents.push(extent.crc);
            }
            // Sizes are signed everywhere else.
            if name.len() <= LONGEST_NAME && i32::try_from(extent.size).is_ok() {
                pack.entries.push(Entry {
                    name_start: pack.names.len() as u32,
                    name_length: name.len() as u8,
                    extent,
                });
                pack.names.extend(name.iter().map(u8::to_ascii_lowercase));
            }
        }
        pack.checksum = digest::checksum(contents.iter().copied());
        pack.contents = contents;
        pack.pure_checksum = pack.pure_checksum_for(feed);
        let mut index: Vec<u32> = (0..pack.entries.len() as u32).collect();
        index.sort_unstable_by(|&a, &b| {
            path::compare(pack.name(a), pack.name(b)).then(Reverse(a).cmp(&Reverse(b)))
        });
        pack.index = index;
        pack
    }

    fn name(&self, entry: u32) -> &[u8] {
        let Entry {
            name_start,
            name_length,
            ..
        } = self.entries[entry as usize];
        &self.names[name_start as usize..][..name_length.into()]
    }

    pub fn find(&self, name: &[u8]) -> Option<Extent> {
        let at = self
            .index
            .partition_point(|&e| path::compare(self.name(e), name).is_lt());
        let entry = *self.index.get(at)?;
        path::compare(self.name(entry), name)
            .is_eq()
            .then(|| self.entries[entry as usize].extent)
    }

    /// In the order of the pack, lower case.
    pub fn names(&self) -> impl Iterator<Item = &[u8]> {
        (0..self.entries.len() as u32).map(|entry| self.name(entry))
    }

    /// Bytes this directory holds in memory: entries, names, the
    /// sorted index and the content checksums. Nothing of the
    /// archive's file data is among them.
    pub fn resident_bytes(&self) -> usize {
        self.entries.len() * core::mem::size_of::<Entry>()
            + self.names.len()
            + self.index.len() * core::mem::size_of::<u32>()
            + self.contents.len() * core::mem::size_of::<u32>()
    }

    /// The number of files the pack claims to have.
    pub fn files(&self) -> u32 {
        self.files
    }

    /// Identifies the pack. Made of the contents, not of the names.
    pub fn checksum(&self) -> u32 {
        self.checksum
    }

    /// The same, but different for every server start. Under the feed the
    /// pack was read with.
    pub fn pure_checksum(&self) -> u32 {
        self.pure_checksum
    }

    /// The pure checksum under another feed, so one directory can be mounted
    /// by several tables that each have a feed of their own.
    pub fn pure_checksum_for(&self, feed: u32) -> u32 {
        digest::checksum([feed].into_iter().chain(self.contents.iter().copied()))
    }
}

fn read_record(records: &[u8], preceding: u32) -> Option<(Extent, &[u8], &[u8])> {
    if u32_at(records, 0)? != 0x0201_4b50 {
        return None;
    }
    let name_length = u16_at(records, 28)?;
    let extra = usize::from(u16_at(records, 30)?) + usize::from(u16_at(records, 32)?);
    let extent = Extent {
        header: u32_at(records, 42)?.wrapping_add(preceding),
        name_length,
        method: u16_at(records, 10)?,
        crc: u32_at(records, 16)?,
        packed_size: u32_at(records, 20)?,
        size: u32_at(records, 24)?,
    };
    let (name, rest) = records
        .get(ENTRY_RECORD..)?
        .split_at_checked(name_length.into())?;
    // Names end at a zero, like every other path.
    let name = name.split(|&byte| byte == 0).next()?;
    Some((extent, name, rest.get(extra..).unwrap_or_default()))
}
