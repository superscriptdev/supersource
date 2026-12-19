//! The command line. Each verb is a line of [`VERBS`], and [`run`] answers one call of them into the writers it is given, so a program
//! that has more verbs of its own calls it for these.

mod look;
mod say;
mod write;

use crate::file::Failed;
use crate::source::{Lost, Refused};
use crate::text::{Wrong, id};
use crate::{Corrupt, Id};
use std::io::Write;

/// Something the command line does.
pub struct Verb {
    pub name: &'static str,
    /// What it takes, as its line of the help shows it.
    pub takes: &'static str,
    pub about: &'static str,
    /// Its flags, and whether each has a value after it.
    flags: &'static [(&'static str, bool)],
    /// The fewest words it takes and the most.
    words: (usize, usize),
    does: fn(&mut Call) -> Done,
}

const MANY: usize = usize::MAX;

pub const VERBS: &[Verb] = &[
    Verb {
        name: "cat",
        takes: "<file> [n...] [--depth <levels>] [--whole]",
        about: "the source as text, or the nodes named with what is in them",
        flags: &[("--depth", true), ("--whole", false)],
        words: (1, MANY),
        does: look::cat,
    },
    Verb {
        name: "node",
        takes: "<file> <n>",
        about: "one node: where it lies, what it holds, and what points at it",
        flags: &[],
        words: (2, 2),
        does: look::node,
    },
    Verb {
        name: "find",
        takes: "<file|folder> <kind|any> [words] [--in <file|folder>]...",
        about: "nodes by their kind and the words in them, in every source of a folder",
        flags: &[("--in", true)],
        words: (2, 3),
        does: look::find,
    },
    Verb {
        name: "refs",
        takes: "<file> <n>",
        about: "everything that points at a node",
        flags: &[],
        words: (2, 2),
        does: look::refs,
    },
    Verb {
        name: "kinds",
        takes: "<file> [--declared]",
        about: "the kinds its nodes have and how each reads, or those it declares",
        flags: &[("--declared", false)],
        words: (1, 1),
        does: look::kinds,
    },
    Verb {
        name: "check",
        takes: "<file> [--all]",
        about: "reads all of it, and tells what is not as its kinds say",
        flags: &[("--all", false)],
        words: (1, 1),
        does: look::check,
    },
    Verb {
        name: "deps",
        takes: "<file> [source...]",
        about: "the other sources it names, and whether their nodes are there",
        flags: &[],
        words: (1, MANY),
        does: look::deps,
    },
    Verb { name: "stat", takes: "<file>", about: "what it holds and what it takes", flags: &[], words: (1, 1), does: look::stat },
    Verb {
        name: "hash",
        takes: "<file> [n] [--children]",
        about: "the hash of its state, or of the tree under a node",
        flags: &[("--children", false)],
        words: (1, 2),
        does: look::hash,
    },
    Verb {
        name: "list",
        takes: "<file>",
        about: "every node as a line by its id, the same in every program that reads it right",
        flags: &[],
        words: (1, 1),
        does: look::list,
    },
    Verb {
        name: "diff",
        takes: "<before> <after>",
        about: "the changes that make one state of a source another",
        flags: &[],
        words: (2, 2),
        does: look::diff,
    },
    Verb {
        name: "changes",
        takes: "<file of changes>",
        about: "the steps in a file of changes",
        flags: &[],
        words: (1, 1),
        does: look::changes,
    },
    Verb {
        name: "new",
        takes: "<file> [--root <kind>] [--text <words>] [--kinds <source>]... [--id <32 digits>]",
        about: "a new source with a root",
        flags: &[("--root", true), ("--text", true), ("--kinds", true), ("--id", true)],
        words: (1, 1),
        does: write::new,
    },
    Verb {
        name: "put",
        takes: "<file> <text file | -> | --text <text> [--kinds <source>]... [--dry-run] [--force]",
        about: "makes it read as a text says, which `cat` prints and you edit",
        flags: &[("--text", true), ("--kinds", true), ("--dry-run", false), ("--force", false)],
        words: (1, 2),
        does: write::put,
    },
    Verb {
        name: "declare",
        takes: "<file> [library...] [--dry-run]",
        about: "takes up the records that it or a library declares now, and puts every payload into them",
        flags: &[("--dry-run", false)],
        words: (1, MANY),
        does: write::declare,
    },
    Verb {
        name: "merge",
        takes: "<common> <ours> <theirs> <out>",
        about: "two states that came from one, as one, with what both changed",
        flags: &[],
        words: (4, 4),
        does: write::merge,
    },
    Verb {
        name: "graft",
        takes: "<into> <from> <out> <n>...",
        about: "the trees named as one state has them, in another state",
        flags: &[],
        words: (4, MANY),
        does: write::graft,
    },
    Verb {
        name: "build",
        takes: "<file> <out> [--level <0-9>]",
        about: "a source for those who read it, without what only its editing needs",
        flags: &[("--level", true)],
        words: (2, 2),
        does: write::build,
    },
    Verb {
        name: "compact",
        takes: "<file> [--level <0-9>]",
        about: "writes it whole in its place, without what saves left behind",
        flags: &[("--level", true)],
        words: (1, 1),
        does: write::compact,
    },
];

/// Why a verb stopped.
pub enum Stop {
    /// It was called wrong.
    Use(String),
    /// A file can't be read or written.
    File(String),
    /// What was asked is refused, or a file fails its check. What there is to say may be said already.
    No(String),
}

type Done = Result<(), Stop>;

fn no<T>(why: impl Into<String>) -> Result<T, Stop> {
    Err(Stop::No(why.into()))
}

impl From<Failed> for Stop {
    fn from(why: Failed) -> Stop {
        match why {
            Failed::Refused(_) | Failed::Newer => Stop::No(why.to_string()),
            _ => Stop::File(why.to_string()),
        }
    }
}

impl From<Refused> for Stop {
    fn from(why: Refused) -> Stop {
        Stop::No(why.0)
    }
}

impl From<Wrong> for Stop {
    fn from(why: Wrong) -> Stop {
        Stop::No(why.to_string())
    }
}

impl From<Lost> for Stop {
    fn from(why: Lost) -> Stop {
        Stop::File(why.to_string())
    }
}

impl From<Corrupt> for Stop {
    fn from(why: Corrupt) -> Stop {
        Stop::File(why.0)
    }
}

impl From<std::io::Error> for Stop {
    fn from(why: std::io::Error) -> Stop {
        Stop::File(why.to_string())
    }
}

/// One call of a verb.
struct Call<'a> {
    words: Vec<&'a str>,
    flags: Vec<(&'a str, &'a str)>,
    out: &'a mut dyn Write,
}

impl Call<'_> {
    fn has(&self, flag: &str) -> bool {
        self.flags.iter().any(|&(name, _)| name == flag)
    }

    fn value(&self, flag: &str) -> Option<&str> {
        self.flags.iter().rev().find(|&&(name, _)| name == flag).map(|&(_, value)| value)
    }

    fn values(&self, flag: &str) -> Vec<String> {
        self.flags.iter().filter(|&&(name, _)| name == flag).map(|&(_, value)| value.to_string()).collect()
    }

    /// Writes a line. A reader that stops early, such as `head`, is no fault.
    fn say(&mut self, line: impl AsRef<str>) {
        let _ = writeln!(self.out, "{}", line.as_ref());
    }
}

/// The node that a word names, as `n12` or `12`.
fn node(word: &str) -> Result<Id, Stop> {
    let named = if word.starts_with('n') { id(word) } else { id(&format!("n{word}")) };
    named.ok_or_else(|| Stop::Use(format!("`{word}` is no node. One is written as `n12`")))
}

/// `one node`, `2 nodes`.
fn count(many: usize, what: &str) -> String {
    format!("{many} {what}{}", if many == 1 { "" } else { "s" })
}

fn help(out: &mut dyn Write) {
    let _ = writeln!(out, "supersource <verb> <file> [arguments]\n");
    let widest = VERBS.iter().map(|verb| verb.name.len()).max().unwrap_or(0);
    for verb in VERBS {
        let _ = writeln!(out, "  {:widest$}  {}", verb.name, verb.about);
    }
    let _ = writeln!(out, "\n`supersource help <verb>` shows what one takes. A node is written as `n12`.");
    let _ = writeln!(
        out,
        "0 is done, 1 is a wrong call, 2 a file that can't be read or written, 3 something refused or not as it should be."
    );
}

fn help_of(verb: &Verb, out: &mut dyn Write) {
    let _ = writeln!(out, "supersource {} {}\n\n  {}", verb.name, verb.takes, verb.about);
}

/// Answers one call, and how it ended: 0 is done, 1 is a wrong call, 2 a file that can't be read or written, and 3 something that is
/// refused or not as it should be.
pub fn run(words: &[String], out: &mut dyn Write, err: &mut dyn Write) -> u8 {
    let words: Vec<&str> = words.iter().map(String::as_str).collect();
    let verb = |name: &str| VERBS.iter().find(|verb| verb.name == name);
    let (name, rest) = match words[..] {
        [] | ["help" | "--help" | "-h"] => {
            help(out);
            return 0;
        }
        ["help", name, ..] | [name, "--help" | "-h", ..] => match verb(name) {
            Some(verb) => {
                help_of(verb, out);
                return 0;
            }
            None => (name, &words[1..]),
        },
        [name, ref rest @ ..] => (name, rest),
    };
    let Some(verb) = verb(name) else {
        let _ = writeln!(err, "there is no verb `{name}`. `supersource help` lists them");
        return 1;
    };
    let done = read(verb, rest, out).and_then(|mut call| (verb.does)(&mut call));
    let file = rest.first().copied().unwrap_or(name);
    match done {
        Ok(()) => 0,
        Err(Stop::Use(why)) => {
            let _ = writeln!(err, "{why}");
            help_of(verb, err);
            1
        }
        Err(Stop::File(why)) => {
            let _ = writeln!(err, "{file}: {why}");
            2
        }
        Err(Stop::No(why)) => {
            if !why.is_empty() {
                let _ = writeln!(err, "{why}");
            }
            3
        }
    }
}

/// Takes a call's words apart.
fn read<'a>(verb: &Verb, rest: &[&'a str], out: &'a mut dyn Write) -> Result<Call<'a>, Stop> {
    let mut call = Call { words: Vec::new(), flags: Vec::new(), out };
    let mut left = rest.iter().copied();
    while let Some(word) = left.next() {
        if !word.starts_with("--") {
            call.words.push(word);
            continue;
        }
        let Some(&(flag, has_value)) = verb.flags.iter().find(|(flag, _)| *flag == word) else {
            return Err(Stop::Use(format!("`{}` has no `{word}`", verb.name)));
        };
        let value = if has_value { left.next().ok_or_else(|| Stop::Use(format!("`{flag}` has a value after it")))? } else { "" };
        debug_assert_eq!(flag, word);
        call.flags.push((word, value));
    }
    let (fewest, most) = verb.words;
    if call.words.len() < fewest || call.words.len() > most {
        return Err(Stop::Use(format!("`{}` takes other words than that", verb.name)));
    }
    Ok(call)
}
