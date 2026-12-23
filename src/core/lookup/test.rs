//! Which items a list of items means, and item tags.

use super::*;

/// A compiled item test: a hash lookup for the material and, only when needed, one read of the
/// custom item mark.
#[derive(Clone, Debug, Default)]
pub struct ItemTest {
    /// Materials that match whatever custom item they are (`*iron_sword`, tags).
    pub(super) any: FastSet<Key>,
    /// Materials that match as ordinary items only.
    pub(super) plain: FastSet<Key>,
    /// Custom items.
    pub(super) custom: Vec<String>,
}

impl ItemTest {
    /// Compiles item strings; problems go to `notes`. Tags are read from the loaded data packs,
    /// so this works from `enable` on.
    pub fn compile(texts: &[String], notes: &mut Vec<String>) -> ItemTest {
        let mut test = ItemTest::default();
        for text in texts {
            if let Some(tag) = text.trim().strip_prefix('#') {
                match tag_keys("minecraft:item", tag.strip_prefix("items_").unwrap_or(tag)) {
                    Ok(keys) => test.any.extend(keys),
                    Err(e) => notes.push(e),
                }
                continue;
            }
            for part in text.split(" ? ") {
                match Entry::parse(part) {
                    Ok(Some(e)) if e.id.0 == "minecraft" => match Key::of(&format!("minecraft:{}", e.id.1)) {
                        Ok(key) => {
                            if e.wildcard { &mut test.any } else { &mut test.plain }.insert(key);
                        }
                        Err(e) => notes.push(format!("`{part}`: {e}")),
                    },
                    Ok(Some(e)) => test.custom.push(format!("{}:{}", e.id.0, e.id.1)),
                    Ok(None) => {}
                    Err(e) => notes.push(format!("`{part}`: {e}")),
                }
            }
        }
        test
    }

    /// Whether nothing can match.
    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.any.is_empty() && self.plain.is_empty() && self.custom.is_empty()
    }

    /// The materials that can match, for registries that only know materials.
    pub fn materials(&self) -> impl Iterator<Item = Key> + '_ {
        self.any.iter().chain(&self.plain).copied()
    }

    /// Whether a stack matches.
    #[must_use]
    pub fn matches(&self, stack: abi::ItemStack) -> bool {
        if stack == abi::item_stack::EMPTY {
            return false;
        }
        let Ok(kind) = raw::items::kind(stack).map(Key::from_raw) else {
            return false;
        };
        if self.any.contains(&kind) {
            return true;
        }
        let plain = self.plain.contains(&kind);
        if !plain && self.custom.is_empty() {
            return false;
        }
        match custom_id(stack) {
            Some(id) => self.custom.contains(&id),
            None => plain,
        }
    }
}

/// The entries of a tag as keys.
pub fn tag_keys(registry: &str, tag: &str) -> Result<Vec<Key>, String> {
    let names = tag_entries(registry, &namespaced(tag)).map_err(|e| format!("tag #{tag}: {e}"))?;
    Ok(names.iter().filter_map(|n| Key::of(n).ok()).collect())
}
