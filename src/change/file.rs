//! A file of changes: steps that stand on a state of a source, which the file names by its hash (`FORMAT.md`, "A file of
//! changes"). The work since a save, work done away from the others, a branch and a proposal are all this.

use super::{Known, Step};
use crate::bytes::{Corrupt, Read, Reader, Writer};
use crate::file::{Failed, state};
use crate::kinds::Kinds;
use crate::source::Source;
use crate::{Hash, SourceId, corrupt};
use std::fs::OpenOptions;
use std::io::{Read as _, Seek, SeekFrom, Write};
use std::path::Path;

const MAGIC: [u8; 8] = *b"\x8FSSCH\r\n\x1A";
const FORM: u8 = 6;
/// The magic and the version.
const HEADER: usize = 16;

/// A file of another program, which the state was read from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct From {
    /// The hash of the file's bytes.
    pub bytes: Hash,
    /// Where to look for it. The hash says whether what is found is it.
    pub locator: String,
    /// What read it, and which version of that, since another may make other nodes of the same bytes.
    pub reader: String,
}

/// What some changes stand on.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Over {
    pub source: SourceId,
    pub state: Hash,
    /// Where the state can be made from, when it lies in no source of its own.
    pub from: Option<From>,
}

/// An open file of changes.
pub struct Changes {
    file: std::fs::File,
    pub over: Over,
    /// The steps, as they lie in the file.
    steps: Vec<Vec<u8>>,
    known: Known,
    end: u64,
    /// How many bytes at its end were no whole step, as a program that stopped while it wrote one leaves.
    pub torn: u64,
}

impl Over {
    /// What changes to a source as it is now stand on.
    pub fn of(source: &Source) -> Result<Over, Failed> {
        Ok(Over { source: source.id, state: state(source)?, from: None })
    }

    fn write(&self) -> Vec<u8> {
        let mut w = Writer::new();
        w.u8(FORM);
        w.raw(&self.source.0);
        w.raw(&self.state.0);
        w.u8(self.from.is_some() as u8);
        if let Some(from) = &self.from {
            w.raw(&from.bytes.0);
            w.text(&from.locator);
            w.text(&from.reader);
        }
        w.bytes
    }

    fn read(bytes: &[u8]) -> Read<Over> {
        let r = &mut Reader::new(bytes);
        let form = r.u8()?;
        if form != FORM {
            return corrupt!("what the changes stand on begins with {form}");
        }
        let (source, state) = (r.source_id()?, r.hash()?);
        let from = match r.u8()? {
            0 => None,
            1 => Some(From { bytes: r.hash()?, locator: r.text()?.into(), reader: r.text()?.into() }),
            other => return corrupt!("the state is said to come from {other}"),
        };
        r.end("what the changes stand on")?;
        Ok(Over { source, state, from })
    }
}

fn frame(bytes: &[u8]) -> Vec<u8> {
    let mut w = Writer::new();
    w.u64(bytes.len() as u64);
    w.raw(&Hash::of(bytes).0[..8]);
    w.raw(bytes);
    w.bytes
}

/// The next whole frame, or `None` where the bytes stop being one.
fn next_frame<'a>(r: &mut Reader<'a>) -> Option<&'a [u8]> {
    let mut at = r.clone();
    let length = at.u64().ok()?;
    let check = at.take(8).ok()?;
    let bytes = at.take(usize::try_from(length).ok()?).ok()?;
    if Hash::of(bytes).0[..8] != *check {
        return None;
    }
    *r = at;
    Some(bytes)
}

impl Changes {
    /// Makes a file for the changes to `source` from now on, in place of one that is there. `over` says what they stand on.
    pub fn create(path: impl AsRef<Path>, source: &Source, over: Over) -> Result<Changes, Failed> {
        let mut bytes = Writer::new();
        bytes.raw(&MAGIC);
        bytes.u16(crate::file::MAJOR);
        bytes.u16(crate::file::MINOR);
        bytes.u32(0);
        bytes.raw(&frame(&over.write()));
        let mut file = OpenOptions::new().read(true).write(true).create(true).truncate(true).open(path)?;
        file.write_all(&bytes.bytes)?;
        file.sync_data()?;
        Ok(Changes { file, over, steps: Vec::new(), known: Known::of(source), end: bytes.len() as u64, torn: 0 })
    }

    /// Opens a file with every step that was written whole.
    pub fn open(path: impl AsRef<Path>) -> Result<Changes, Failed> {
        let mut file = OpenOptions::new().read(true).write(true).open(path)?;
        let mut bytes = Vec::new();
        file.read_to_end(&mut bytes)?;
        let (over, steps, end) = parse(&bytes)?;
        Ok(Changes { file, over, steps, known: Known::default(), end, torn: bytes.len() as u64 - end })
    }

    /// How many steps there are.
    pub fn len(&self) -> usize {
        self.steps.len()
    }

    pub fn is_empty(&self) -> bool {
        self.steps.is_empty()
    }

    /// Makes every step in a source that is in the state they stand on. Answers, for each, the step that takes it back.
    pub fn replay(&mut self, source: &mut Source) -> Result<Vec<Step>, Failed> {
        let now = Over::of(source)?;
        if (now.source, now.state) != (self.over.source, self.over.state) {
            let why = format!("the changes stand on state {} of {}, and this is {}", self.over.state, self.over.source, now.state);
            return Err(crate::Refused(why).into());
        }
        self.known = Known::of(source);
        self.steps.iter().map(|bytes| Ok(Step::read(bytes, &mut source.kinds)?.apply(source)?)).collect()
    }

    /// Reads the steps without making them, with `kinds` for their numbers of kinds.
    pub fn steps(&self, kinds: &mut Kinds) -> Result<Vec<Step>, Corrupt> {
        self.steps.iter().map(|bytes| Step::read(bytes, kinds)).collect()
    }

    /// Adds a step that was made in `source`. It is on the disk when this answers.
    pub fn append(&mut self, step: &Step, source: &Source) -> Result<(), Failed> {
        let bytes = step.write(&source.kinds, &mut self.known)?;
        let framed = frame(&bytes);
        self.file.seek(SeekFrom::Start(self.end))?;
        if self.torn > 0 {
            // What was torn goes first, so the new step never stands behind bytes that stop a reader.
            self.file.set_len(self.end)?;
            self.torn = 0;
        }
        self.file.write_all(&framed)?;
        self.file.sync_data()?;
        self.end += framed.len() as u64;
        self.steps.push(bytes);
        Ok(())
    }
}

#[allow(clippy::type_complexity)]
fn parse(bytes: &[u8]) -> Result<(Over, Vec<Vec<u8>>, u64), Failed> {
    if bytes.len() < HEADER || bytes[..8] != MAGIC {
        return Err(Failed::NotASource);
    }
    let version = u16::from_le_bytes([bytes[8], bytes[9]]);
    if version != crate::file::MAJOR {
        return Err(Failed::Version(version));
    }
    let mut r = Reader::new(bytes);
    r.take(HEADER)?;
    let Some(over) = next_frame(&mut r) else {
        return Err(Corrupt("the file does not say what its changes stand on".into()).into());
    };
    let over = Over::read(over)?;
    let mut steps = Vec::new();
    while let Some(step) = next_frame(&mut r) {
        steps.push(step.to_vec());
    }
    Ok((over, steps, r.at() as u64))
}
