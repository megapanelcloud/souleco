//! The data pack on disk.

use super::*;

/// Adds what the pack on disk already has of enchantments that have a file but cannot be used now:
/// a typing error, a module that is switched off. The game takes enchantments it does not know off
/// every item for good, so they stay known and only do nothing. Returns their number.
pub fn keep(dir: &Path, namespace: &str, ids: &[String], files: &mut Files) -> usize {
    let mut kept = 0;
    for id in ids {
        let path = format!("data/{namespace}/enchantment/{id}.json");
        if files.contains_key(&path) || VANILLA.contains(&id.as_str()) {
            continue;
        }
        let Some((text, node)) = fs::read_to_string(dir.join(&path))
            .ok()
            .and_then(|text| Node::parse(&text).ok().map(|node| (text, node)))
            .filter(|(_, node)| !node.map().is_empty())
        else {
            continue;
        };
        files.insert(path, text);
        kept += 1;
        for (key, kind) in [("supported_items", "item"), ("exclusive_set", "enchantment")] {
            let value = node.str_or(key, "");
            if let Some(name) =
                value.strip_prefix('#').and_then(|v| v.strip_prefix(namespace)?.strip_prefix(':'))
            {
                let path = format!("data/{namespace}/tags/{kind}/{name}.json");
                let old = || fs::read_to_string(dir.join(&path)).ok().filter(|t| Node::parse(t).is_ok());
                let text = files.get(&path).cloned().or_else(old).unwrap_or_else(|| tag([]));
                files.insert(path, text);
            }
        }
    }
    kept
}

/// The files of the pack on disk.
#[must_use]
pub fn on_disk(dir: &Path) -> Files {
    let mut found = vec![dir.join("pack.mcmeta")];
    walk(dir, 0, &mut found);
    let file = |path: PathBuf| {
        let name = path.strip_prefix(dir).ok()?.to_string_lossy().replace('\\', "/");
        Some((name, fs::read_to_string(&path).ok()?))
    };
    found.into_iter().filter_map(file).collect()
}

/// A short stand-in for a file's content.
#[must_use]
pub fn print(text: &str) -> u64 {
    use std::hash::{BuildHasher as _, BuildHasherDefault, DefaultHasher};
    BuildHasherDefault::<DefaultHasher>::default().hash_one(text)
}

/// The prints of a pack.
#[must_use]
pub fn prints(files: &Files) -> Prints {
    files.iter().map(|(path, text)| (path.as_str().into(), print(text))).collect()
}

/// The ids of enchantments two packs define differently, and whether anything else differs.
#[must_use]
pub fn differences(old: &Prints, new: &Prints) -> (Vec<String>, bool) {
    let (mut ids, mut more) = (Vec::new(), false);
    for path in old.keys().chain(new.keys().filter(|p| !old.contains_key(*p))) {
        if old.get(path) == new.get(path) {
            continue;
        }
        match path.split_once("/enchantment/") {
            Some((before, file)) if !before.ends_with("/tags") => {
                ids.push(file.trim_end_matches(".json").to_owned());
            }
            _ => more = true,
        }
    }
    ids.sort();
    ids.dedup();
    (ids, more)
}

/// How many files [`sync`] wrote and removed.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Synced {
    /// New or changed files.
    pub written: usize,
    /// Files of definitions that are gone.
    pub removed: usize,
}

/// Brings the folder of the pack in line: writes what differs and removes what is not in it.
///
/// Files are written without the detour over a temporary one: a file a crash left half-written
/// differs, so the next start repairs it before the server reads the pack.
pub fn sync(dir: &Path, files: &Files) -> Result<Synced, String> {
    let mut done = Synced::default();
    for (path, content) in files {
        let path = dir.join(path);
        if fs::read(&path).is_ok_and(|old| old == content.as_bytes()) {
            continue;
        }
        let parent = path.parent().ok_or("the path has no folder")?;
        fs::create_dir_all(parent)
            .and_then(|()| fs::write(&path, content))
            .map_err(|e| format!("{}: {e}", path.display()))?;
        done.written += 1;
    }
    let mut found = Vec::new();
    walk(dir, 0, &mut found);
    for path in found {
        let name = path.strip_prefix(dir).unwrap_or(&path).to_string_lossy().replace('\\', "/");
        if !files.contains_key(&name) && fs::remove_file(&path).is_ok() {
            done.removed += 1;
            // Works only for folders that are empty now.
            for parent in path.ancestors().skip(1).take_while(|p| *p != dir) {
                if fs::remove_dir(parent).is_err() {
                    break;
                }
            }
        }
    }
    Ok(done)
}

/// The JSON files of the pack.
pub(super) fn walk(dir: &Path, depth: usize, out: &mut Vec<PathBuf>) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let path = entry.path();
        // Links are not followed: they lead out of the pack.
        let Ok(kind) = entry.file_type() else {
            continue;
        };
        if kind.is_dir() && depth < 8 {
            walk(&path, depth + 1, out);
        } else if kind.is_file() && path.extension().is_some_and(|e| e == "json") {
            out.push(path);
        }
    }
}

/// The folder of the server and the name of its world: the plugin's folder is
/// `<server>/plugins/souleco`.
#[must_use]
pub fn folder(plugin_dir: &Path) -> Option<PathBuf> {
    let server = plugin_dir.parent()?.parent()?;
    let set = std::env::var("SOULSHALE_LEVEL_NAME").ok().filter(|n| !n.trim().is_empty());
    let named = || {
        let text = fs::read_to_string(server.join("server.properties")).ok()?;
        level_name(&text)
    };
    let level = set.or_else(named).unwrap_or_else(|| "world".to_owned());
    Some(server.join(level.trim()).join("datapacks").join("souleco"))
}

pub(super) fn level_name(properties: &str) -> Option<String> {
    let line = properties.lines().rev().find_map(|l| {
        let (key, value) = l.trim_start().split_once('=')?;
        (key.trim() == "level-name").then(|| value.trim().replace('\\', ""))
    })?;
    Some(line).filter(|l| !l.is_empty())
}

/// The original JSON of an enchantment of the game, which the server keeps unpacked.
#[must_use]
pub fn original(plugin_dir: &Path, id: &str) -> Option<Node> {
    let cache = plugin_dir.parent()?.parent()?.join("cache/vanilla");
    let mut packs: Vec<_> = fs::read_dir(cache).ok()?.flatten().map(|e| e.path()).collect();
    // After an update there are two; the newer one is the one in use.
    packs.sort_by_key(|p| std::cmp::Reverse(fs::metadata(p).and_then(|m| m.modified()).ok()));
    let text = packs
        .iter()
        .find_map(|p| fs::read_to_string(p.join(format!("data/minecraft/enchantment/{id}.json"))).ok())?;
    Node::parse(&text).ok()
}
