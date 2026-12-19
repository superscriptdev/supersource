//! One writer at a time. A program that saves into a file has it alone until it is done, and others read on meanwhile.

use std::fs::{File, OpenOptions};
use std::io;
use std::path::Path;
use std::time::{Duration, Instant};

/// How long to wait for another program's save. One takes milliseconds.
const PATIENCE: Duration = Duration::from_secs(5);

/// Opens a file to write into it, once nobody else does.
pub fn to_write(path: &Path) -> io::Result<File> {
    let start = Instant::now();
    loop {
        match open(path) {
            Ok(Some(file)) => return Ok(file),
            Err(why) if why.raw_os_error() != Some(BUSY) => return Err(why),
            _ if start.elapsed() > PATIENCE => {
                return Err(io::Error::new(io::ErrorKind::TimedOut, "another program has been writing into it for five seconds"));
            }
            _ => std::thread::sleep(Duration::from_millis(2)),
        }
    }
}

#[cfg(windows)]
const BUSY: i32 = 32;

#[cfg(windows)]
fn open(path: &Path) -> io::Result<Option<File>> {
    use std::os::windows::fs::OpenOptionsExt;
    // Others may read it and put another file in its place, and may not open it to write.
    OpenOptions::new().read(true).write(true).share_mode(1 | 4).open(path).map(Some)
}

#[cfg(not(windows))]
const BUSY: i32 = i32::MIN;

#[cfg(not(windows))]
fn open(path: &Path) -> io::Result<Option<File>> {
    use std::os::unix::fs::MetadataExt;
    let file = OpenOptions::new().read(true).write(true).open(path)?;
    if file.try_lock().is_err() {
        return Ok(None);
    }
    // Another file may have taken its place while this waited for it.
    let (one, two) = (file.metadata()?, std::fs::metadata(path)?);
    Ok(((one.dev(), one.ino()) == (two.dev(), two.ino())).then_some(file))
}
