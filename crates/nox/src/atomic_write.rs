use std::{
    fs::{self, File, OpenOptions},
    io::{self, Write},
    path::{Path, PathBuf},
    process,
    sync::atomic::{AtomicU64, Ordering},
};

pub(crate) fn replace(path: &Path, original: &[u8], contents: &[u8]) -> io::Result<()> {
    replace_with(
        path,
        original,
        |file| file.write_all(contents),
        |from, to| fs::rename(from, to),
    )
}

fn replace_with(
    path: &Path,
    original: &[u8],
    write: impl FnOnce(&mut File) -> io::Result<()>,
    rename: impl FnOnce(&Path, &Path) -> io::Result<()>,
) -> io::Result<()> {
    // Replace the target, not the symlink a user opened it through.
    let target = fs::canonicalize(path)?;
    let metadata = fs::metadata(&target)?;
    if !metadata.is_file() || metadata.permissions().readonly() {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "expected a writable file",
        ));
    }
    let dir = target
        .parent()
        .ok_or_else(|| io::Error::other("file has no parent directory"))?;
    let (file, mut temp) = create_temp(dir)?;
    let mut file = file;
    write(&mut file)?;
    file.set_permissions(metadata.permissions())?;
    file.sync_all()?;
    drop(file);

    if fs::read(&target)? != original {
        return Err(io::Error::other("file changed during formatting"));
    }
    rename(temp.0.as_deref().unwrap(), &target)?;
    temp.0.take();
    Ok(())
}

struct Temp(Option<PathBuf>);

impl Drop for Temp {
    fn drop(&mut self) {
        if let Some(path) = &self.0 {
            let _ = fs::remove_file(path);
        }
    }
}

fn create_temp(dir: &Path) -> io::Result<(File, Temp)> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let mut options = OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }

    loop {
        let next = NEXT.fetch_add(1, Ordering::Relaxed);
        let path = dir.join(format!(".nox-fmt-{}-{next}", process::id()));
        match options.open(&path) {
            Ok(file) => return Ok((file, Temp(Some(path)))),
            Err(error) if error.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(error),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn failed_write_or_rename_keeps_source_and_cleans_temp() {
        let dir = std::env::temp_dir().join(format!("nox-atomic-fmt-{}", process::id()));
        fs::create_dir_all(&dir).unwrap();
        let path = dir.join("source.nox");
        fs::write(&path, b"original").unwrap();
        for fail_write in [true, false] {
            let error = replace_with(
                &path,
                b"original",
                |file| {
                    file.write_all(b"partial")?;
                    if fail_write {
                        Err(io::Error::other("write failed"))
                    } else {
                        Ok(())
                    }
                },
                |_, _| Err(io::Error::other("rename failed")),
            )
            .unwrap_err();
            assert_eq!(
                error.to_string(),
                if fail_write {
                    "write failed"
                } else {
                    "rename failed"
                }
            );
            assert_eq!(fs::read(&path).unwrap(), b"original");
            assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        }

        let error = replace(&path, b"older version", b"formatted").unwrap_err();
        assert!(error.to_string().contains("changed"));
        assert_eq!(fs::read(&path).unwrap(), b"original");
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 1);
        fs::remove_dir_all(dir).unwrap();
    }
}
