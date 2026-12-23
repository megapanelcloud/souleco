//! Configuration files: writing the embedded defaults, reading a module's folder and saving data
//! without ever leaving a half-written file.

use std::fs;
use std::io::Write as _;
use std::path::{Path, PathBuf};

use crate::core::yaml::Node;

include!(concat!(env!("OUT_DIR"), "/defaults.rs"));

/// The biggest configuration or data file that is read.
const MAX_BYTES: u64 = 16 * 1024 * 1024;

/// A parsed definition file: its id is the file name without `.yml`.
#[derive(Clone, Debug)]
pub struct Definition {
    /// The id.
    pub id: String,
    /// The path below the plugin's folder, for messages.
    pub path: String,
    /// The content.
    pub node: Node,
}

/// Writes the embedded defaults of `module` into `dir/module`. A folder of definitions that
/// exists already is left alone, so a default an admin deleted does not come back; a missing
/// single file is written again.
pub fn write_defaults(dir: &Path, module: &str, notes: &mut Vec<String>) {
    let prefix = format!("{module}/");
    let mut skipped: Vec<PathBuf> = Vec::new();
    let mut seen: Vec<PathBuf> = Vec::new();
    for (name, text) in DEFAULTS.iter().filter(|(n, _)| n.starts_with(&prefix)) {
        let path = dir.join(name);
        let nested = name[prefix.len()..].find('/').map(|end| dir.join(&name[..prefix.len() + end]));
        if let Some(folder) = nested {
            if !seen.contains(&folder) {
                if folder.exists() {
                    skipped.push(folder.clone());
                }
                seen.push(folder.clone());
            }
            if skipped.contains(&folder) {
                continue;
            }
        }
        if !path.exists()
            && let Err(e) = write_atomic(&path, text.as_bytes())
        {
            notes.push(format!("could not write the default {name}: {e}"));
        }
    }
}

/// Writes the embedded default files that belong to no module (`config.yml`), if missing.
pub fn write_root_defaults(dir: &Path, notes: &mut Vec<String>) {
    for (name, text) in DEFAULTS.iter().filter(|(n, _)| !n.contains('/')) {
        let path = dir.join(name);
        if !path.exists()
            && let Err(e) = write_atomic(&path, text.as_bytes())
        {
            notes.push(format!("could not write the default {name}: {e}"));
        }
    }
}

/// The embedded default of a file.
#[must_use]
pub fn default_text(name: &str) -> &'static str {
    DEFAULTS.iter().find(|(n, _)| *n == name).map_or("", |(_, t)| *t)
}

/// Reads a text file with a size limit.
pub fn read_text(path: &Path) -> Result<String, String> {
    let size = fs::metadata(path).map_err(|e| e.to_string())?.len();
    if size > MAX_BYTES {
        return Err(format!("the file is too big ({size} bytes)"));
    }
    fs::read_to_string(path).map_err(|e| e.to_string())
}

/// Reads a single file; a broken or missing one gives the embedded default and a note.
pub fn load(dir: &Path, name: &str, notes: &mut Vec<String>) -> Node {
    let read = read_text(&dir.join(name)).and_then(|text| Node::parse(&text));
    match read {
        Ok(node) => node,
        Err(e) => {
            notes.push(format!("{name}: {e}; using the built-in default"));
            Node::parse(default_text(name)).unwrap_or_default()
        }
    }
}

/// Reads every definition below `dir/folder`, subfolders included, sorted by id. Files whose name
/// starts with `_` are examples and are skipped, broken files are noted and skipped, and of two
/// files with one id the first path wins.
pub fn definitions(dir: &Path, folder: &str, notes: &mut Vec<String>) -> Vec<Definition> {
    let mut files = Vec::new();
    walk(&dir.join(folder), 0, &mut files);
    files.sort();
    let mut out: Vec<Definition> = Vec::with_capacity(files.len());
    for file in files {
        let Some(stem) = file.file_stem().and_then(|s| s.to_str()) else {
            continue;
        };
        if stem.starts_with('_') {
            continue;
        }
        let path = file.strip_prefix(dir).unwrap_or(&file).to_string_lossy().into_owned();
        let id = stem.to_ascii_lowercase();
        if !valid_id(&id) {
            notes.push(format!("{path}: the file name may only have a-z, 0-9 and _; skipped"));
            continue;
        }
        if let Some(first) = out.iter().find(|d| d.id == id) {
            notes.push(format!("{path}: {} has the same id; skipped", first.path));
            continue;
        }
        match read_text(&file).and_then(|text| Node::parse(&text)) {
            Ok(node @ Node::Map(_)) => out.push(Definition { id, path, node }),
            Ok(_) => notes.push(format!("{path}: the file has no settings; skipped")),
            Err(e) => notes.push(format!("{path}: {e}; skipped")),
        }
    }
    out.sort_by(|a, b| a.id.cmp(&b.id));
    out
}

/// The ids of all files [`definitions`] looks at, also of broken ones.
#[must_use]
pub fn ids(dir: &Path, folder: &str) -> Vec<String> {
    let mut files = Vec::new();
    walk(&dir.join(folder), 0, &mut files);
    let ids = files.iter().filter_map(|f| f.file_stem()?.to_str()).filter(|s| !s.starts_with('_'));
    ids.map(str::to_ascii_lowercase).filter(|id| valid_id(id)).collect()
}

/// Whether a file is there but cannot be used.
#[must_use]
pub fn is_broken(path: &Path) -> bool {
    path.exists() && read_text(path).and_then(|text| Node::parse(&text)).is_err()
}

fn walk(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if depth < 8 {
                walk(&path, depth + 1, out);
            }
        } else if path.extension().is_some_and(|e| e == "yml" || e == "yaml") {
            out.push(path);
        }
    }
}

/// Whether an id has only `a-z`, `0-9` and `_`.
#[must_use]
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 64
        && id.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'_')
}

/// Writes a file through a temporary one next to it, so a crash leaves the old or the new
/// content, never half of it.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let parent = path.parent().ok_or("the path has no folder")?;
    fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    let mut name = path.file_name().unwrap_or_default().to_os_string();
    name.push(".tmp");
    let temp = parent.join(name);
    let written = fs::File::create(&temp).and_then(|mut file| {
        file.write_all(bytes)?;
        file.sync_data()
    });
    if let Err(e) = written.and_then(|()| fs::rename(&temp, path)) {
        let _ = fs::remove_file(&temp);
        return Err(e.to_string());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn column_plants_only_count_when_they_grew() {
        for name in ["skills/effects/bountiful_harvest.yml", "skills/effects/golden_yield.yml"] {
            let text = DEFAULTS.iter().find(|(path, _)| *path == name).unwrap().1;
            let effects = Node::parse(text).unwrap();
            let column = |b: &String| ["kelp", "vines"].iter().any(|plant| b.contains(plant));
            let columns: Vec<_> = (effects.get("effects").list().iter())
                .filter(|e| e.get("filters.blocks").strings().iter().any(column))
                .collect();
            assert!(!columns.is_empty(), "{name}");
            assert!(
                columns.iter().all(|e| e.get("filters.player_placed").as_bool() == Some(false)),
                "{name}"
            );
        }
    }

    fn temp(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("souleco-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn every_default_parses() {
        for (name, text) in DEFAULTS.iter().filter(|(n, _)| n.ends_with(".yml")) {
            assert!(Node::parse(text).is_ok(), "{name}: {:?}", Node::parse(text));
        }
    }

    #[test]
    fn reads_definitions_and_notes_problems() {
        let dir = temp("defs");
        fs::create_dir_all(dir.join("m/sub")).unwrap();
        fs::write(dir.join("m/b.yml"), "x: 1").unwrap();
        fs::write(dir.join("m/sub/a.yml"), "x: 2").unwrap();
        fs::write(dir.join("m/sub/b.yml"), "x: 3").unwrap();
        fs::write(dir.join("m/_example.yml"), "x: 4").unwrap();
        fs::write(dir.join("m/bad.yml"), "x: [").unwrap();
        fs::write(dir.join("m/bad-name.yml"), "x: 1").unwrap();
        let mut notes = Vec::new();
        let found = definitions(&dir, "m", &mut notes);
        let ids: Vec<_> = found.iter().map(|d| (d.id.as_str(), d.node.i64_or("x", 0))).collect();
        assert_eq!(ids, [("a", 2), ("b", 1)]);
        assert_eq!(notes.len(), 3, "{notes:?}");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn writes_atomically() {
        let dir = temp("atomic");
        let path = dir.join("deep/file.txt");
        write_atomic(&path, b"one").unwrap();
        write_atomic(&path, b"two").unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "two");
        assert_eq!(fs::read_dir(dir.join("deep")).unwrap().count(), 1);
        let _ = fs::remove_dir_all(&dir);
    }
}
