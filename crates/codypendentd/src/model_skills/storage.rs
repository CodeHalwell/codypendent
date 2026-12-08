//! All child names are internal constants or a SHA-256 coordinate. Pin the
//! directories so a symlink substitution cannot redirect a read or write.
use rustix::fs::{mkdirat, openat, renameat, unlinkat, AtFlags, Mode, OFlags};
use std::fs::File;
use std::io::{self, Read, Write};
use std::path::Path;

const MAX_RECORD_BYTES: u64 = 16 * 1024;

fn child(parent: &File, name: &str, create: bool) -> io::Result<File> {
    if create {
        match mkdirat(parent, name, Mode::RWXU) {
            Ok(()) | Err(rustix::io::Errno::EXIST) => {}
            Err(e) => return Err(e.into()),
        }
    }
    Ok(openat(
        parent,
        name,
        OFlags::RDONLY | OFlags::DIRECTORY | OFlags::NOFOLLOW | OFlags::CLOEXEC,
        Mode::empty(),
    )?
    .into())
}

pub(super) fn directory(root: &Path, key: &str, create: bool) -> io::Result<File> {
    let data = File::open(root)?;
    let library = child(&data, "model-skills", create)?;
    child(&library, key, create)
}

pub(super) fn read(dir: &File, name: &str) -> io::Result<Option<String>> {
    let flags = OFlags::RDONLY | OFlags::NONBLOCK | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let file: File = match openat(dir, name, flags, Mode::empty()) {
        Ok(fd) => fd.into(),
        Err(rustix::io::Errno::NOENT) => return Ok(None),
        Err(e) => return Err(e.into()),
    };
    if !file.metadata()?.is_file() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "model skill is not a regular file",
        ));
    }
    let mut text = String::new();
    file.take(MAX_RECORD_BYTES + 1).read_to_string(&mut text)?;
    if text.len() as u64 > MAX_RECORD_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "oversized model skill record",
        ));
    }
    Ok(Some(text))
}

pub(super) fn replace(dir: &File, name: &str, text: &str) -> io::Result<()> {
    // The writer holds the exclusive model directory lock. A fixed scratch
    // name also recovers the previous interrupted write without an orphan scan.
    let temp = ".pending";
    match unlinkat(dir, temp, AtFlags::empty()) {
        Ok(()) | Err(rustix::io::Errno::NOENT) => {}
        Err(e) => return Err(e.into()),
    }
    let flags = OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC;
    let mut file = File::from(openat(dir, temp, flags, Mode::RUSR | Mode::WUSR)?);
    file.write_all(text.as_bytes())?;
    file.sync_all()?;
    renameat(dir, temp, dir, name)?;
    dir.sync_all()
}
