//! The data pack that makes the enchantments real ones.
//!
//! The files are made from the configuration as text, compared with what is there and written only
//! if they differ. The server reads them right after `load`, and a broken enchantment would keep it
//! from starting: everything here comes from checked values, and references to things that may be
//! missing sit in tags as optional entries.

use crate::core::i18n;
use std::collections::BTreeMap;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use crate::core::text;
use crate::core::util::FastMap;
use crate::core::yaml::Node;
use crate::enchants::defs::{Book, Enchant, Rarity, VANILLA};

mod disk;

pub use disk::Synced;
pub use disk::differences;
pub use disk::folder;
pub use disk::keep;
pub use disk::on_disk;
pub use disk::original;
pub use disk::prints;
pub use disk::sync;

/// The files of the pack by path.
pub type Files = BTreeMap<String, String>;

const MCMETA: &str = "{\"pack\":{\"description\":\"SoulEco enchantments, written by the plugin. \
Edit plugins/souleco/enchants instead.\",\"min_format\":121,\"max_format\":121}}\n";

/// The range of enchanting power above the least one in which a level is offered.
const COST_SPAN: u32 = 50;

/// How much more power each level needs, so that the highest one needs what the best table has;
/// a type that makes high levels hard puts them beyond.
fn step(book: &Book, e: &Enchant, max_level: u32) -> u32 {
    if max_level < 2 {
        return 0;
    }
    let top = f64::from(book.sources.top_level) * (1.0 + e.kind.bias / 2.0);
    let room = (top - f64::from(e.rarity.minimum_level)).max(0.0) / f64::from(max_level - 1);
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "0 to 1500")]
    let step = room.ceil() as u32;
    step.max(1)
}

fn cost(base: u32, step: u32) -> String {
    format!("{{\"base\":{base},\"per_level_above_first\":{step}}}")
}

fn costs(rarity: &Rarity, step: u32) -> [(&'static str, String); 4] {
    [
        ("weight", rarity.weight.to_string()),
        ("anvil_cost", rarity.anvil_cost.to_string()),
        ("min_cost", cost(rarity.minimum_level, step)),
        ("max_cost", cost(rarity.minimum_level + COST_SPAN, step)),
    ]
}

/// A tag; entries that do not exist are left out by the server.
fn tag<'a>(entries: impl IntoIterator<Item = &'a str>) -> String {
    let mut out = String::from("{\"replace\":false,\"values\":[");
    for (i, id) in entries.into_iter().enumerate() {
        let _ = write!(out, "{}\n  {{\"id\":\"{id}\",\"required\":false}}", if i == 0 { "" } else { "," });
    }
    out.push_str("\n]}\n");
    out
}

/// The name of the item tag for the targets of an enchantment.
fn items_tag(e: &Enchant) -> String {
    let ids: Vec<&str> = e.targets.iter().map(|t| t.id.as_str()).collect();
    format!("target/{}", ids.join("-"))
}

/// The slots of an enchantment by the names of the game.
fn slot_names(e: &Enchant) -> String {
    let set = e.slots;
    if set.inventory != 0 {
        return "\"any\"".to_owned();
    }
    let names = ["mainhand", "offhand", "feet", "legs", "chest", "head"];
    let used = names.iter().enumerate().filter(|(i, _)| set.equipment & (1 << i) != 0);
    used.map(|(_, n)| format!("\"{n}\"")).collect::<Vec<_>>().join(",")
}

/// What an enchantment does not go together with, for the game to keep apart: its conflicts, and
/// the others of a type of which an item can have only one.
fn excluded(book: &Book, e: &Enchant) -> Vec<String> {
    let mut out = e.conflicts.clone();
    if e.alone {
        out.extend(book.own().map(|o| o.key.clone()));
        out.extend(VANILLA.iter().map(|v| format!("minecraft:{v}")));
    } else if e.kind.limit == Some(1) {
        out.extend(book.all.iter().filter(|o| o.kind.id == e.kind.id).map(|o| o.key.clone()));
    }
    out.retain(|key| *key != e.key);
    out.sort();
    out.dedup();
    out
}

fn enchantment(book: &Book, e: &Enchant, exclusive: Option<&str>) -> String {
    let ns = &book.sources.namespace;
    let mut out = format!(
        "{{\n  \"description\":{},\n  \"supported_items\":\"#{ns}:{}\",\n  \"max_level\":{},\n  \"slots\":[{}]",
        text::json(&i18n::items().tr(&e.name)),
        items_tag(e),
        e.max_level,
        slot_names(e),
    );
    for (key, value) in costs(&e.rarity, step(book, e, e.max_level)) {
        let _ = write!(out, ",\n  \"{key}\":{value}");
    }
    if let Some(tag) = exclusive {
        let _ = write!(out, ",\n  \"exclusive_set\":\"#{tag}\"");
    }
    out.push_str("\n}\n");
    out
}

/// Writes a JSON value that was read as YAML, of which JSON is a part.
fn push_node(out: &mut String, node: &Node) {
    let list = |out: &mut String,
                open: char,
                close: char,
                parts: &mut dyn Iterator<Item = (Option<&str>, &Node)>| {
        out.push(open);
        for (i, (key, value)) in parts.enumerate() {
            if i > 0 {
                out.push(',');
            }
            if let Some(key) = key {
                text::push_json(out, key);
                out.push(':');
            }
            push_node(out, value);
        }
        out.push(close);
    };
    match node {
        Node::Null => out.push_str("null"),
        Node::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Node::Int(n) => {
            let _ = write!(out, "{n}");
        }
        Node::Float(n) => {
            let _ = write!(out, "{n:?}");
        }
        Node::Str(s) => text::push_json(out, s),
        Node::List(l) => list(out, '[', ']', &mut l.iter().map(|n| (None, n))),
        Node::Map(m) => list(out, '{', '}', &mut m.iter().map(|(k, n)| (Some(&**k), n))),
    }
}

/// An enchantment of the game with the changes of `vanillaenchants.yml`.
fn changed(book: &Book, e: &Enchant, base: &Node, exclusive: Option<&str>) -> Option<String> {
    let Node::Map(entries) = base else {
        return None;
    };
    let mut entries = entries.clone();
    let mut set = |key: &str, value: Option<Node>| {
        entries.retain(|(k, _)| &**k != key);
        entries.extend(value.map(|v| (key.into(), v)));
    };
    let max_level = e.changes.max_level.or_else(|| u32::try_from(base.i64_or("max_level", 1)).ok())?;
    set("max_level", Some(Node::Int(max_level.into())));
    if e.changes.conflicts.is_some() {
        set("exclusive_set", exclusive.map(|tag| Node::Str(format!("#{tag}").into())));
    }
    if e.changes.rarity {
        for (key, value) in costs(&e.rarity, step(book, e, max_level)) {
            set(key, Node::parse(&value).ok());
        }
    }
    let mut out = String::new();
    push_node(&mut out, &Node::Map(entries));
    out.push('\n');
    Some(out)
}

/// Which enchantments a tag has.
type Wanted<'a> = &'a dyn Fn(&Enchant) -> bool;

/// Makes every file of the pack. `vanilla` gives the JSON of an enchantment of the game.
pub fn build(book: &Book, vanilla: &dyn Fn(&str) -> Option<Node>, notes: &mut Vec<String>) -> Files {
    let mut files = Files::new();
    let ns = &book.sources.namespace;
    files.insert("pack.mcmeta".to_owned(), MCMETA.to_owned());
    let exclusive = |files: &mut Files, e: &Enchant, keys: &[String]| {
        if keys.is_empty() {
            return None;
        }
        let path = format!("data/{ns}/tags/enchantment/exclusive_set/{}.json", e.id);
        files.insert(path, tag(keys.iter().map(String::as_str)));
        Some(format!("{ns}:exclusive_set/{}", e.id))
    };
    for e in &book.all {
        if e.own {
            let mut items: Vec<&str> =
                e.targets.iter().flat_map(|t| t.items.iter().map(String::as_str)).collect();
            items.sort_unstable();
            items.dedup();
            let path = format!("data/{ns}/tags/item/{}.json", items_tag(e));
            files.entry(path).or_insert_with(|| tag(items));
            let set = exclusive(&mut files, e, &excluded(book, e));
            let path = format!("data/{ns}/enchantment/{}.json", e.id);
            files.insert(path, enchantment(book, e, set.as_deref()));
        } else if e.changes.any() {
            let Some(base) = vanilla(&e.id) else {
                notes.push(format!(
                    "enchants/vanillaenchants.yml: `{}` stays as it is, its original was not found in the server's cache folder",
                    e.id
                ));
                continue;
            };
            let set = e.changes.conflicts.as_ref().and_then(|c| exclusive(&mut files, e, c));
            let path = format!("data/minecraft/enchantment/{}.json", e.id);
            files.extend(changed(book, e, &base, set.as_deref()).map(|text| (path, text)));
        }
    }
    let on = &book.sources;
    // Requirements cannot be told to the game: such an enchantment comes from books and commands.
    let free = |e: &Enchant| e.required.is_empty();
    let chosen: [(&str, Wanted<'_>); 8] = [
        ("in_enchanting_table", &|e| on.table && e.enchantable && free(e)),
        ("tradeable", &|e| on.villagers && e.tradeable),
        ("on_traded_equipment", &|e| on.villagers && e.tradeable && free(e)),
        // Villagers ask twice the price for those no table offers.
        ("treasure", &|e| !e.enchantable),
        ("on_random_loot", &|e| {
            on.loot && (e.discoverable.chests || e.discoverable.fishing || e.discoverable.raids)
        }),
        ("on_mob_spawn_equipment", &|e| on.loot && e.discoverable.mob_drops && free(e)),
        ("curse", &|e| e.kind.no_grindstone),
        ("tooltip_order", &|_| true),
    ];
    for (name, wanted) in chosen {
        let mut keys = book.own().filter(|e| wanted(e)).map(|e| e.key.as_str()).peekable();
        if keys.peek().is_some() {
            files.insert(format!("data/minecraft/tags/enchantment/{name}.json"), tag(keys));
        }
    }
    files
}

/// The content of every file by its print, to compare packs without keeping them.
pub type Prints = FastMap<Box<str>, u64>;

#[cfg(test)]
mod tests {
    use super::disk::level_name;
    use super::*;
    use crate::enchants::defs::tests::defaults;

    fn no_vanilla(_: &str) -> Option<Node> {
        None
    }

    #[test]
    fn every_file_is_valid_json() {
        let (book, _, _) = defaults("pack", &|_| true);
        let mut notes = Vec::new();
        let files = build(&book, &no_vanilla, &mut notes);
        assert!(notes.is_empty(), "{notes:?}");
        let enchantments = files.keys().filter(|p| p.starts_with("data/souleco/enchantment/"));
        assert_eq!(enchantments.count(), 100);
        assert!(!files.keys().any(|p| p.starts_with("data/minecraft/enchantment/")));
        for (path, text) in &files {
            let node = Node::parse(text).unwrap_or_else(|e| panic!("{path}: {e}"));
            if !path.starts_with("data/souleco/enchantment/") {
                continue;
            }
            let number = |key: &str| node.get(key).as_i64().unwrap_or(-1);
            assert!((1..=1024).contains(&number("weight")), "{path}");
            assert!((1..=255).contains(&number("max_level")), "{path}");
            assert!(number("anvil_cost") >= 0 && number("min_cost.base") >= 0, "{path}");
            assert!(!node.get("slots").strings().is_empty(), "{path}");
            for key in ["supported_items", "exclusive_set"] {
                let Some(tag) = node.get(key).text() else {
                    continue;
                };
                let kind = if key == "supported_items" { "item" } else { "enchantment" };
                let (ns, name) = tag.trim_start_matches('#').split_once(':').unwrap();
                assert!(files.contains_key(&format!("data/{ns}/tags/{kind}/{name}.json")), "{path}: {tag}");
            }
        }
        let has = |tag: &str, id: &str| {
            files[&format!("data/minecraft/tags/enchantment/{tag}.json")]
                .contains(&format!("\"souleco:{id}\""))
        };
        assert!(has("curse", "permanence_curse") && !has("curse", "thor"));
        assert!(has("treasure", "permanence_curse") && !has("in_enchanting_table", "permanence_curse"));
        assert!(
            has("in_enchanting_table", "thor") && has("tradeable", "thor") && has("on_random_loot", "thor")
        );
        let alone = &files["data/souleco/tags/enchantment/exclusive_set/one_for_all.json"];
        assert!(alone.contains("\"minecraft:mending\"") && alone.contains("\"souleco:thor\""));
        assert!(!alone.contains("\"souleco:one_for_all\""));
    }

    #[test]
    fn power_grows_with_the_level() {
        let (book, _, _) = defaults("power", &|_| true);
        let e = |id: &str| book.find(id).unwrap();
        // Common, 5 levels: from 1 to about 30.
        assert_eq!(step(&book, e("introversion"), 5), 8);
        // Spells of two levels are hard to get at once.
        assert_eq!(step(&book, e("rumble"), 3), 11);
        assert_eq!(step(&book, e("thor"), 1), 0);
        assert_eq!(cost(3, 4), "{\"base\":3,\"per_level_above_first\":4}");
    }

    #[test]
    fn changes_enchantments_of_the_game() {
        let base = r##"{"anvil_cost":1,"description":{"translate":"enchantment.minecraft.sharpness"},
            "effects":{"minecraft:damage":[{"effect":{"type":"minecraft:add","value":{"base":1.0,"per_level_above_first":0.5}}}]},
            "exclusive_set":"#minecraft:exclusive_set/damage","max_cost":{"base":21,"per_level_above_first":11},
            "max_level":5,"min_cost":{"base":1,"per_level_above_first":11},"slots":["mainhand"],"weight":10}"##;
        let (mut book, _, _) = defaults("vanilla", &|_| true);
        let change = |changes: crate::enchants::defs::Changes, book: &mut Book| {
            for e in &mut book.all {
                if e.key == "minecraft:sharpness" {
                    std::sync::Arc::get_mut(e).unwrap().changes = changes.clone();
                }
            }
        };
        change(
            crate::enchants::defs::Changes {
                max_level: Some(10),
                conflicts: Some(vec!["souleco:thor".to_owned()]),
                rarity: true,
            },
            &mut book,
        );
        let mut notes = Vec::new();
        let files = build(&book, &|id| (id == "sharpness").then(|| Node::parse(base).unwrap()), &mut notes);
        let made = Node::parse(&files["data/minecraft/enchantment/sharpness.json"]).unwrap();
        assert_eq!(made.get("max_level").as_i64(), Some(10));
        assert_eq!(made.get("exclusive_set").as_str(), Some("#souleco:exclusive_set/sharpness"));
        assert_eq!(made.get("weight").as_i64(), Some(6));
        assert_eq!(made.get("min_cost.per_level_above_first").as_i64(), Some(4));
        let text = &files["data/minecraft/enchantment/sharpness.json"];
        assert!(
            text.contains("\"base\":1.0")
                && text.contains("\"translate\":\"enchantment.minecraft.sharpness\"")
        );
        // Without conflicts there is no set.
        change(
            crate::enchants::defs::Changes { conflicts: Some(Vec::new()), ..Default::default() },
            &mut book,
        );
        let files = build(&book, &|_| Some(Node::parse(base).unwrap()), &mut notes);
        assert!(!files["data/minecraft/enchantment/sharpness.json"].contains("exclusive_set"));
        assert!(notes.is_empty());
        assert!(
            !build(&book, &no_vanilla, &mut notes).contains_key("data/minecraft/enchantment/sharpness.json")
        );
        assert_eq!(notes.len(), 1);
    }

    #[test]
    fn writes_only_what_differs() {
        let dir = std::env::temp_dir().join(format!("souleco-enchants-sync-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let mut files = Files::new();
        files.insert("pack.mcmeta".to_owned(), MCMETA.to_owned());
        files.insert("data/a/enchantment/x.json".to_owned(), "{}".to_owned());
        files.insert("data/a/enchantment/y.json".to_owned(), "{}".to_owned());
        assert_eq!(sync(&dir, &files).unwrap(), Synced { written: 3, removed: 0 });
        assert_eq!(sync(&dir, &files).unwrap(), Synced::default());
        let before = prints(&files);
        files.remove("data/a/enchantment/y.json");
        files.insert("data/a/enchantment/x.json".to_owned(), "{\"n\":1}".to_owned());
        files.insert("data/a/tags/enchantment/t.json".to_owned(), "{}".to_owned());
        assert_eq!(sync(&dir, &files).unwrap(), Synced { written: 2, removed: 1 });
        assert_eq!(sync(&dir, &files).unwrap(), Synced::default());
        let (ids, more) = differences(&before, &prints(&files));
        assert_eq!((ids, more), (vec!["x".to_owned(), "y".to_owned()], true));
        assert_eq!(differences(&before, &before), (Vec::new(), false));
        files.retain(|p, _| p == "pack.mcmeta");
        sync(&dir, &files).unwrap();
        assert!(!dir.join("data").exists(), "empty folders are removed");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_broken_file_keeps_its_enchantment() {
        let dir = std::env::temp_dir().join(format!("souleco-enchants-keep-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let (book, _, mut notes) = defaults("keep", &|_| true);
        let all = build(&book, &no_vanilla, &mut notes);
        sync(&dir, &all).unwrap();
        assert_eq!(on_disk(&dir), all);
        // The same without the files of the skills module and one with a typing error.
        let (mut less, _, _) = defaults("keep-less", &|_| false);
        less.all.retain(|e| e.id != "thor");
        let ids: Vec<String> = book.own().map(|e| e.id.clone()).filter(|id| id != "wound").collect();
        less.all.retain(|e| e.id != "wound");
        let mut files = build(&less, &no_vanilla, &mut notes);
        assert_eq!(keep(&dir, "souleco", &ids, &mut files), 20);
        sync(&dir, &files).unwrap();
        for id in ["thor", "might"] {
            let path = format!("data/souleco/enchantment/{id}.json");
            assert_eq!(fs::read_to_string(dir.join(&path)).unwrap(), all[&path]);
            let node = Node::parse(&all[&path]).unwrap();
            let items = node.str_or("supported_items", "").replace("#souleco:", "data/souleco/tags/item/");
            assert!(dir.join(format!("{items}.json")).exists(), "{items}");
        }
        assert!(!files["data/minecraft/tags/enchantment/in_enchanting_table.json"].contains("souleco:thor"));
        assert!(!dir.join("data/souleco/enchantment/wound.json").exists(), "its file was deleted");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn finds_the_level_name() {
        assert_eq!(level_name("a=b\nlevel-name=My World\n").as_deref(), Some("My World"));
        assert_eq!(level_name("#level-name=x\nlevel-name=\n"), None);
    }
}
