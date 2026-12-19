//! The command line: `supersource <verb> <file>`.

use std::process::ExitCode;
use supersource::bytes::sha256::Sha256;
use supersource::file::{self, Described, File, How};
use supersource::{Source, hex, list};

const HELP: &str = "supersource <verb> <file> [arguments]

  stat <file>                what it holds and what it takes
  list <file>                every node as a line, by its id
  hash <file>                the hash of the state it holds
  check <file>               reads all of it, and writes it again to see that it comes out the same
  compact <file> [0-9]       writes it whole, without what saves left behind, compressed at a level

Exit 0 is done, 1 is a wrong argument, 2 a file that can't be read or written, 3 a file that fails its check.";

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let done = match args[..] {
        ["stat", path] => stat(path),
        ["list", path] => open(path).map(|source| {
            let mut out = std::io::BufWriter::new(std::io::stdout().lock());
            list::list(&source, &mut |line| {
                // A reader that stops early, such as `head`, is no fault.
                let _ = std::io::Write::write_fmt(&mut out, format_args!("{line}\n"));
            });
            ExitCode::SUCCESS
        }),
        ["hash", path] => open(path).and_then(|source| Ok(file::state(&source)?)).map(|state| {
            println!("{state}");
            ExitCode::SUCCESS
        }),
        ["check", path] => check(path),
        ["compact", path, ref rest @ ..] => level(rest).and_then(|how| {
            let (_, source) = File::read(path)?;
            file::create(path, &source, how)?;
            Ok(ExitCode::SUCCESS)
        }),
        _ => {
            println!("{HELP}");
            return if matches!(args[..], [] | ["help" | "--help"]) { ExitCode::SUCCESS } else { ExitCode::from(1) };
        }
    };
    done.unwrap_or_else(|why| {
        eprintln!("{}: {why}", args.get(1).unwrap_or(&"supersource"));
        ExitCode::from(2)
    })
}

type Done<T> = Result<T, Box<dyn std::error::Error>>;

fn level(rest: &[&str]) -> Done<How> {
    let compression = match rest {
        [] => 0,
        [level] => level.parse().ok().filter(|level| *level <= 9).ok_or("the level is a number from 0 to 9")?,
        _ => return Err("there are too many arguments".into()),
    };
    Ok(How { compression, described: Described::Shapes })
}

fn open(path: &str) -> Done<Source> {
    Ok(File::read(path)?.1)
}

fn stat(path: &str) -> Done<ExitCode> {
    let source = open(path)?;
    let mut hash = Sha256::new();
    list::list(&source, &mut |line| {
        hash.add(line.as_bytes());
        hash.add(b"\n");
    });
    println!("source     {}", source.id);
    println!("nodes      {}, with {} as the next id", source.len(), source.next_id());
    println!("kinds      {} and {} relations", source.kinds.kinds().len(), source.kinds.relations().len());
    println!("memory     {:.1} MB", source.memory() as f64 / 1048576.0);
    println!("listing    {}", hex(&hash.done()));
    if let Ok((file, _)) = File::open(path) {
        let parts: Vec<_> = file.index().iter().filter(|entry| entry.part.is_some()).collect();
        let longest = parts.iter().map(|entry| entry.place.length).max().unwrap_or(0);
        println!("state      {}", file.state());
        println!("blocks     {}, the longest {} bytes, and {} pieces", parts.len(), longest, file.index().len() - parts.len());
        println!("dead       {} bytes of {}", file.dead()?, std::fs::metadata(path)?.len());
    }
    Ok(ExitCode::SUCCESS)
}

fn check(path: &str) -> Done<ExitCode> {
    let (mut file, mut source) = File::open(path)?;
    let mut wrong: Vec<String> =
        file.read_all(&mut source).into_iter().map(|(block, lost)| format!("block {block}: {lost}")).collect();
    if file.fell_back {
        wrong.push("the newest save was cut short, and this is the one before it".into());
    }
    if wrong.is_empty() && file::state(&source)? != file.state() {
        wrong.push("its blocks are not cut where its nodes say".into());
    }
    wrong.iter().for_each(|why| println!("{why}"));
    if wrong.is_empty() {
        println!("{} nodes, whole", source.len());
    }
    Ok(if wrong.is_empty() { ExitCode::SUCCESS } else { ExitCode::from(3) })
}
