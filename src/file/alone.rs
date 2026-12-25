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
            // Another file may have taken its place while this waited for it.
            Ok(Some(file)) if leads_to(path, &file)? => return Ok(file),
            Err(why) if why.raw_os_error() != Some(BUSY) => return Err(why),
            _ if start.elapsed() > PATIENCE => {
                return Err(io::Error::new(io::ErrorKind::TimedOut, "another program has been writing into it for five seconds"));
            }
            _ => std::thread::sleep(Duration::from_millis(2)),
        }
    }
}

/// Whether a path still leads to a file that was opened by it. It doesn't once another program put its own in the place.
pub fn leads_to(path: &Path, file: &File) -> io::Result<bool> {
    match one_for_all(path) {
        Ok(there) => Ok(identity(&there)? == identity(file)?),
        Err(why) if why.kind() == io::ErrorKind::NotFound => Ok(false),
        Err(why) => Err(why),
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

/// Opens a file to ask about it alone, which goes well while another program writes into it.
#[cfg(windows)]
fn one_for_all(path: &Path) -> io::Result<File> {
    use std::os::windows::fs::OpenOptionsExt;
    OpenOptions::new().access_mode(0).share_mode(1 | 2 | 4).open(path)
}

/// The drive and the number of a file on it, which stay the same under every name.
#[cfg(windows)]
fn identity(file: &File) -> io::Result<(u64, u64)> {
    use std::os::windows::io::AsRawHandle;

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetFileInformationByHandle(file: *mut std::ffi::c_void, about: *mut [u32; 13]) -> i32;
    }

    // Its attributes, three times of two numbers each, the drive, the size in two, how many names it has, and its number in two.
    let mut about = [0; 13];
    // SAFETY: the file is open, and Windows writes 13 numbers of 32 bits.
    if unsafe { GetFileInformationByHandle(file.as_raw_handle(), &mut about) } == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok((about[7].into(), u64::from(about[11]) << 32 | u64::from(about[12])))
}

#[cfg(not(windows))]
const BUSY: i32 = i32::MIN;

#[cfg(not(windows))]
fn open(path: &Path) -> io::Result<Option<File>> {
    let file = OpenOptions::new().read(true).write(true).open(path)?;
    Ok(file.try_lock().is_ok().then_some(file))
}

#[cfg(not(windows))]
fn one_for_all(path: &Path) -> io::Result<File> {
    File::open(path)
}

#[cfg(not(windows))]
fn identity(file: &File) -> io::Result<(u64, u64)> {
    use std::os::unix::fs::MetadataExt;
    let about = file.metadata()?;
    Ok((about.dev(), about.ino()))
}
