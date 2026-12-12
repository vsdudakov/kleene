//! Atomic local checkpoints: an interrupted temporary write is never published.
use serde::{Serialize, de::DeserializeOwned};
use std::{
    fs,
    io::{self, Write},
    path::Path,
};

pub fn save<T: Serialize>(path: &Path, value: &T) -> io::Result<()> {
    let parent = path.parent().ok_or_else(|| io::Error::other("checkpoint requires a parent directory"))?;
    fs::create_dir_all(parent)?;
    let temp = path.with_extension("tmp");
    let mut options = fs::OpenOptions::new();
    options.create(true).truncate(true).write(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options.open(&temp)?;
    // Snapshot bytes serialize as many tiny JSON writes. Buffer them before
    // touching the filesystem; retain the same flush/fsync/rename durability.
    let mut buffered = io::BufWriter::with_capacity(64 * 1024, file);
    serde_json::to_writer(&mut buffered, value)?;
    buffered.flush()?;
    buffered.get_ref().sync_all()?;
    fs::rename(temp, path)?;
    fs::File::open(parent)?.sync_all()?;
    Ok(())
}
pub fn load<T: DeserializeOwned>(path: &Path) -> io::Result<T> {
    serde_json::from_slice(&fs::read(path)?).map_err(io::Error::other)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;
    #[test]
    fn interruption_before_publish_keeps_the_previous_complete_checkpoint() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("state.json");
        save(&path, &vec![1, 2]).unwrap();
        fs::write(path.with_extension("tmp"), b"[1,2,").unwrap();
        assert_eq!(load::<Vec<u32>>(&path).unwrap(), [1, 2]);
    }
    #[test]
    fn interruption_after_publish_keeps_the_new_checkpoint() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("state.json");
        save(&path, &vec![1, 2]).unwrap();
        save(&path, &vec![1, 2, 3]).unwrap();
        assert_eq!(load::<Vec<u32>>(&path).unwrap(), [1, 2, 3]);
        assert!(!path.with_extension("tmp").exists());
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);
    }
}
