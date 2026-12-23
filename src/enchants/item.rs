//! Reading and writing the enchantments of a stack.

use soulshale_plugin::prelude::*;

/// The component of enchantments that work.
const ON_ITEM: &str = "minecraft:enchantments";
/// The component of enchantments an enchanted book keeps.
const IN_BOOK: &str = "minecraft:stored_enchantments";

/// The enchantments in the text of a component: `{"minecraft:sharpness":5}`.
pub fn levels(snbt: &str) -> impl Iterator<Item = (&str, u32)> {
    let inner = snbt.trim().trim_start_matches('{').trim_end_matches('}');
    inner.split(',').filter_map(|entry| {
        let (key, level) = entry.rsplit_once(':')?;
        Some((key.trim().trim_matches(['"', '\'']), level.trim().parse().ok()?))
    })
}

/// Whether a stack is an enchanted book, which keeps its enchantments apart.
pub fn is_book(stack: &ItemStack) -> bool {
    stack.kind().and_then(Key::name).is_ok_and(|name| name == "minecraft:enchanted_book")
}

fn component(stack: &ItemStack) -> &'static str {
    if is_book(stack) { IN_BOOK } else { ON_ITEM }
}

/// The text of the enchantments that work on a stack; `None` for most items.
pub fn working(stack: &ItemStack) -> Option<String> {
    stack.component(ON_ITEM).ok().filter(|text| text.len() > 2)
}

/// The enchantments of a stack, for a book the ones it keeps.
pub fn read(stack: &ItemStack) -> Vec<(String, u32)> {
    if stack.is_empty() {
        return Vec::new();
    }
    let text = stack.component(component(stack)).unwrap_or_default();
    levels(&text).map(|(key, level)| (key.to_owned(), level)).collect()
}

/// Replaces the enchantments of a stack.
pub fn write(stack: &ItemStack, list: &[(String, u32)]) -> Result<()> {
    stack.set_component(component(stack), &to_text(list))
}

fn to_text(list: &[(String, u32)]) -> String {
    let parts: Vec<_> = list.iter().map(|(key, level)| format!("\"{key}\":{level}")).collect();
    format!("{{{}}}", parts.join(","))
}

/// Sets the level of one enchantment in a list; 0 takes it away.
pub fn set(list: &mut Vec<(String, u32)>, key: &str, level: u32) {
    match list.iter_mut().find(|(k, _)| k == key) {
        Some(entry) => entry.1 = level,
        None => list.push((key.to_owned(), level)),
    }
    list.retain(|(_, level)| *level > 0);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_and_writes_lists() {
        let text = "{\"minecraft:sharpness\":5,\"souleco:thor\":2}";
        let list: Vec<_> = levels(text).map(|(k, l)| (k.to_owned(), l)).collect();
        assert_eq!(list, [("minecraft:sharpness".to_owned(), 5), ("souleco:thor".to_owned(), 2)]);
        assert_eq!(to_text(&list), text);
        assert_eq!(levels("{ \"a:b\" : 3 }").next(), Some(("a:b", 3)));
        assert_eq!(levels("{}").count(), 0);
        assert_eq!(levels("").count(), 0);
        let mut list = list;
        set(&mut list, "souleco:thor", 0);
        set(&mut list, "a:b", 1);
        set(&mut list, "minecraft:sharpness", 6);
        assert_eq!(to_text(&list), "{\"minecraft:sharpness\":6,\"a:b\":1}");
    }
}
