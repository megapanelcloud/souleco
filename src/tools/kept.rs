//! What changes replaced in the data of players. The server log is open to agents with few
//! rights, so this goes into a file of its own.

use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::core::util::lock;

pub const FILE: &str = "changes.log";
/// A file this large becomes `changes.old.log`, which replaces the one before.
const LIMIT: u64 = 1 << 20;

pub struct Kept {
    path: PathBuf,
    /// One writer at a time.
    one: Mutex<()>,
}

impl Kept {
    pub fn new(dir: &Path) -> Kept {
        Kept { path: dir.join(FILE), one: Mutex::new(()) }
    }

    /// Adds one line. Writes a file, so not on a tick.
    pub fn add(&self, line: &str) -> io::Result<()> {
        let _one = lock(&self.one);
        if fs::metadata(&self.path).is_ok_and(|file| file.len() >= LIMIT) {
            fs::rename(&self.path, self.path.with_extension("old.log"))?;
        }
        let mut file = OpenOptions::new().create(true).append(true).open(&self.path)?;
        file.write_all(format!("{line}\n").as_bytes())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_full_file_makes_way_and_only_one_older_stays() {
        let dir = std::env::temp_dir().join(format!("souleco-kept-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let kept = Kept::new(&dir);
        let long = "x".repeat(usize::try_from(LIMIT).unwrap());
        for line in [&long, "second", &long, "fourth"] {
            kept.add(line).unwrap();
        }
        assert_eq!(fs::read_to_string(dir.join(FILE)).unwrap(), "fourth\n");
        let older = fs::read_to_string(dir.join("changes.old.log")).unwrap();
        assert!(older.starts_with("second\n"));
        assert_eq!(fs::read_dir(&dir).unwrap().count(), 2);
        fs::remove_dir_all(dir).unwrap();
    }
}
