//! Where a file's bytes are, and reading a block of them.

use crate::bytes::inflate::inflate;
use crate::bytes::{Read, Reader, Writer};
use crate::source::Lost;
use crate::{Hash, corrupt};

/// Where a block lies in a file.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Place {
    /// 0 when this copy does not hold it.
    pub offset: u64,
    /// How long its bytes are, and their hash.
    pub length: u64,
    /// How many bytes it takes in the file when it is compressed, and 0 when it lies as it is.
    pub stored: u64,
    pub hash: Hash,
}

/// A block of nodes, a page and the kinds are no longer than this.
pub const LONGEST: u64 = 1 << 30;

impl Place {
    pub fn is_held(&self) -> bool {
        self.offset != 0
    }

    /// How many bytes it takes in the file.
    pub fn takes(&self) -> u64 {
        if self.stored == 0 { self.length } else { self.stored }
    }

    pub(super) fn write(&self, w: &mut Writer) {
        [self.offset, self.length, self.stored].into_iter().for_each(|number| w.uvar(number));
        w.raw(&self.hash.0);
    }

    pub(super) fn read(r: &mut Reader) -> Read<Place> {
        let place = Place { offset: r.uvar()?, length: r.uvar()?, stored: r.uvar()?, hash: r.hash()? };
        if place.length > LONGEST || place.stored > 0 && place.stored >= place.length {
            return corrupt!("a block claims {} bytes in {}", place.length, place.stored);
        }
        if place.stored > 0 && place.length > place.stored * 1032 + 64 {
            return corrupt!("a block claims {} bytes, more than Deflate makes of {}", place.length, place.stored);
        }
        Ok(place)
    }
}

/// A file's bytes, in memory or on the disk. They are read a block at a time, and never change where they are.
pub enum Store {
    Memory(Vec<u8>),
    Disk(std::fs::File),
}

impl Store {
    pub fn length(&self) -> Result<u64, Lost> {
        match self {
            Store::Memory(bytes) => Ok(bytes.len() as u64),
            Store::Disk(file) => file.metadata().map(|about| about.len()).map_err(unread),
        }
    }

    /// `count` bytes from `at` on.
    pub fn at(&self, at: u64, count: u64) -> Result<Vec<u8>, Lost> {
        // Asking first keeps a place that lies outside the file from taking the memory it claims.
        let length = self.length()?;
        if at.checked_add(count).is_none_or(|end| end > length) {
            return Err(Lost::Damaged(format!("{count} bytes at {at} lie past the end of the file, which is {length} long")));
        }
        match self {
            Store::Memory(bytes) => Ok(bytes[at as usize..(at + count) as usize].to_vec()),
            Store::Disk(file) => {
                let mut bytes = vec![0; count as usize];
                read_exact_at(file, &mut bytes, at).map_err(unread)?;
                Ok(bytes)
            }
        }
    }

    /// A block's bytes, decompressed and checked against its hash.
    pub fn read(&self, place: &Place) -> Result<Vec<u8>, Lost> {
        if !place.is_held() {
            return Err(Lost::NotHeld);
        }
        let mut bytes = self.at(place.offset, place.takes())?;
        if place.stored > 0 {
            bytes = inflate(&bytes, place.length as usize).map_err(|why| Lost::Damaged(why.0))?;
        }
        if Hash::of(&bytes) != place.hash {
            return Err(Lost::Damaged(format!(
                "the {} bytes at {} are not the ones that were written",
                place.takes(),
                place.offset
            )));
        }
        Ok(bytes)
    }
}

fn unread(why: std::io::Error) -> Lost {
    Lost::Unread(why.to_string())
}

#[cfg(windows)]
fn read_exact_at(file: &std::fs::File, mut into: &mut [u8], mut at: u64) -> std::io::Result<()> {
    use std::os::windows::fs::FileExt;
    while !into.is_empty() {
        match file.seek_read(into, at)? {
            0 => return Err(std::io::ErrorKind::UnexpectedEof.into()),
            got => (into, at) = (&mut into[got..], at + got as u64),
        }
    }
    Ok(())
}

#[cfg(unix)]
fn read_exact_at(file: &std::fs::File, into: &mut [u8], at: u64) -> std::io::Result<()> {
    std::os::unix::fs::FileExt::read_exact_at(file, into, at)
}
