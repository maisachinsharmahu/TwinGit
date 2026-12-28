//! A folder as the place of a vault: this Mac, an external disk, a share.
//!
//! The layout is restic's own. A file appears under its name only when it is
//! complete, so pulling out the cable never leaves half a file that looks real.

use bytes::Bytes;
use rustic_core::{
    BytesList, ErrorKind, FileType, Id, ReadBackend, RusticError, RusticResult, WriteBackend,
};
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

#[derive(Debug)]
pub struct Folder(pub PathBuf);

impl Folder {
    fn dir(&self, t: FileType, id: &Id) -> PathBuf {
        let name = id.to_hex();
        match t {
            FileType::Config => self.0.clone(),
            FileType::Pack => self.0.join("data").join(&name.as_str()[..2]),
            t => self.0.join(t.dirname()),
        }
    }
    fn path(&self, t: FileType, id: &Id) -> PathBuf {
        match t {
            FileType::Config => self.0.join("config"),
            t => self.dir(t, id).join(id.to_hex().as_str()),
        }
    }
}

fn wrong(what: &str, path: &Path, e: io::Error) -> Box<RusticError> {
    let why = crate::Error::from(e);
    RusticError::new(
        ErrorKind::InputOutput,
        format!("{what} {}: {why}", path.display()),
    )
}

fn collect(dir: &Path, deep: bool, all: &mut Vec<(Id, u32)>) -> io::Result<()> {
    let list = match fs::read_dir(dir) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        l => l?,
    };
    for f in list {
        let f = f?;
        if deep && f.file_type()?.is_dir() {
            collect(&f.path(), false, all)?;
        } else if let Ok(id) = f.file_name().to_string_lossy().parse::<Id>() {
            // Anything else, such as .DS_Store or a half written file, is not ours.
            all.push((id, f.metadata()?.len().try_into().unwrap_or(u32::MAX)));
        }
    }
    Ok(())
}

impl ReadBackend for Folder {
    fn location(&self) -> String {
        self.0.display().to_string()
    }

    fn warmup_path(&self, t: FileType, id: &Id) -> String {
        self.path(t, id).display().to_string()
    }

    fn list_with_size(&self, t: FileType) -> RusticResult<Vec<(Id, u32)>> {
        if t == FileType::Config {
            let p = self.0.join("config");
            return Ok(fs::metadata(p)
                .map(|m| vec![(Id::default(), m.len() as u32)])
                .unwrap_or_default());
        }
        // A disk that is not plugged in must never look like an empty vault.
        fs::metadata(&self.0).map_err(|e| wrong("Cannot reach", &self.0, e))?;
        let (dir, mut all) = (self.0.join(t.dirname()), vec![]);
        collect(&dir, t == FileType::Pack, &mut all).map_err(|e| wrong("Cannot read", &dir, e))?;
        Ok(all)
    }

    fn read_full(&self, t: FileType, id: &Id) -> RusticResult<Bytes> {
        let p = self.path(t, id);
        fs::read(&p)
            .map(Into::into)
            .map_err(|e| wrong("Cannot read", &p, e))
    }

    fn read_partial(
        &self,
        t: FileType,
        id: &Id,
        _: bool,
        from: u32,
        len: u32,
    ) -> RusticResult<Bytes> {
        let p = self.path(t, id);
        let read = || {
            let mut f = File::open(&p)?;
            f.seek(SeekFrom::Start(from.into()))?;
            let mut part = vec![0; len as usize];
            f.read_exact(&mut part)?;
            Ok(part.into())
        };
        read().map_err(|e| wrong("Cannot read", &p, e))
    }
}

impl WriteBackend for Folder {
    fn create(&self) -> RusticResult<()> {
        fs::create_dir_all(&self.0).map_err(|e| wrong("Cannot create", &self.0, e))
    }

    fn write_bytes(&self, t: FileType, id: &Id, _: bool, content: BytesList) -> RusticResult<()> {
        let (dir, p) = (self.dir(t, id), self.path(t, id));
        let half = dir.join(format!(".{}.half", id.to_hex().as_str()));
        let write = || {
            fs::create_dir_all(&dir)?;
            let mut f = File::create(&half)?;
            for b in content.slice() {
                f.write_all(b)?;
            }
            f.sync_all()?;
            fs::rename(&half, &p)
        };
        write().map_err(|e| {
            let _ = fs::remove_file(&half);
            wrong("Cannot write", &p, e)
        })
    }

    fn remove(&self, t: FileType, id: &Id, _: bool) -> RusticResult<()> {
        let p = self.path(t, id);
        fs::remove_file(&p).map_err(|e| wrong("Cannot remove", &p, e))
    }
}
