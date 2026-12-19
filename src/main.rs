//! The command line: `supersource <verb> <file>`. What each verb does is in `cli`.

use std::io::{BufWriter, Write, stderr, stdout};
use std::process::ExitCode;

fn main() -> ExitCode {
    let words: Vec<String> = std::env::args().skip(1).collect();
    let mut out = BufWriter::new(stdout().lock());
    let mut err = Vec::new();
    let code = supersource::cli::run(&words, &mut out, &mut err);
    let _ = out.flush();
    let _ = stderr().write_all(&err);
    ExitCode::from(code)
}
