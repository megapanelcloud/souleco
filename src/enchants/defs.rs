//! What the configuration says: types, rarities, targets and enchantments.

use crate::core::i18n::Language;
use std::path::Path;
use std::sync::Arc;

use soulshale_plugin::Uuid;
use soulshale_plugin::abi;

use crate::core::expr::Num;
use crate::core::lookup::ItemTest;
use crate::core::util::{self, FastMap};
use crate::core::yaml::Node;
use crate::core::{files, text};
use crate::engine::trigger::SlotSet;

mod read;
mod vanilla;

use read::whole;
pub use vanilla::VANILLA;

/// The highest level the game stores.
pub const MAX_LEVEL: u32 = 255;

/// A rarity of `rarity.yml`.
#[derive(Clone, Debug)]
pub struct Rarity {
    /// Its id.
    pub id: String,
    /// Its name for players.
    pub name: String,
    /// How often it is chosen among the possible enchantments, 1 to 1024.
    pub weight: u32,
    /// The level cost per level in an anvil.
    pub anvil_cost: u32,
    /// The enchanting power its first level needs.
    pub minimum_level: u32,
}

/// A type of `types.yml`.
#[derive(Clone, Debug)]
pub struct Kind {
    /// Its id.
    pub id: String,
    /// The colour of its enchantments.
    pub format: String,
    /// How many of it an item may have.
    pub limit: Option<usize>,
    /// 0 to 1: how much harder high levels are to get at the table.
    pub bias: f64,
    /// Whether a grindstone leaves it on the item.
    pub no_grindstone: bool,
}

/// A target of `targets.yml`.
#[derive(Debug)]
pub struct Target {
    /// Its id.
    pub id: String,
    /// Its name for players.
    pub name: String,
    /// Where its items work.
    pub slots: SlotSet,
    /// Items and tags as data packs name them: `minecraft:bow`, `#minecraft:swords`.
    pub items: Vec<String>,
}

/// An enchantment that must be there before another one can be added.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Requirement {
    /// Its registry id.
    pub key: String,
    /// The least level.
    pub level: u32,
    /// Whether it makes way for the new one.
    pub remove: bool,
}

/// Where an enchantment can be found.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Discoverable {
    /// In chests.
    pub chests: bool,
    /// By fishing.
    pub fishing: bool,
    /// On the equipment of mobs.
    pub mob_drops: bool,
    /// On the equipment of raiders.
    pub raids: bool,
}

/// What `vanillaenchants.yml` changes about an enchantment of the game.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Changes {
    /// Another maximum level.
    pub max_level: Option<u32>,
    /// Another list of conflicts, as registry ids.
    pub conflicts: Option<Vec<String>>,
    /// Weight, costs and power of its rarity instead of the game's.
    pub rarity: bool,
}

impl Changes {
    /// Whether anything changes.
    #[must_use]
    pub fn any(&self) -> bool {
        *self != Changes::default()
    }
}

/// An enchantment, own or of the game.
#[derive(Debug)]
pub struct Enchant {
    /// Its id: the file name.
    pub id: String,
    /// Its registry id, `souleco:telekinesis`.
    pub key: String,
    /// Whether it is one of ours; `false` for those of the game.
    pub own: bool,
    /// Its name with the colour of its type.
    pub name: String,
    /// What it does, with placeholders.
    pub description: String,
    /// The placeholders of the description.
    pub values: Vec<(String, Num)>,
    /// Its type.
    pub kind: Arc<Kind>,
    /// Its rarity.
    pub rarity: Arc<Rarity>,
    /// What it can be put on.
    pub targets: Vec<Arc<Target>>,
    /// The slots it works in.
    pub slots: SlotSet,
    /// What it does not go together with, as registry ids.
    pub conflicts: Vec<String>,
    /// Whether it goes together with nothing.
    pub alone: bool,
    /// What must be there first.
    pub required: Vec<Requirement>,
    /// The highest level players can get; 0 for one of the game that the file leaves open.
    pub max_level: u32,
    /// Whether the table offers it.
    pub enchantable: bool,
    /// Whether villagers sell it.
    pub tradeable: bool,
    /// Where it can be found.
    pub discoverable: Discoverable,
    /// Whether the menu leaves it out.
    pub hidden: bool,
    /// Whether its items cannot be changed in an anvil.
    pub no_anvil: bool,
    /// What the file changes about one of the game.
    pub changes: Changes,
}

/// Whether other things of the plugin a definition needs are there.
pub type Has<'a> = &'a dyn Fn(&str) -> bool;

/// Settings of `config.yml` the data pack depends on.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Sources {
    /// The namespace of our enchantments.
    pub namespace: String,
    /// Whether the table offers them.
    pub table: bool,
    /// Whether villagers sell them.
    pub villagers: bool,
    /// Whether loot and mobs have them.
    pub loot: bool,
    /// The highest enchanting power there is.
    pub top_level: u32,
}

impl Sources {
    fn read(config: &Node, notes: &mut Vec<String>) -> Sources {
        let namespace = config.str_or("namespace", "souleco").to_ascii_lowercase();
        let fits = !namespace.is_empty() && namespace.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_');
        if !fits {
            notes.push(
                "enchants/config.yml: `namespace` may only have a-z, 0-9 and _; using souleco".to_owned(),
            );
        }
        Sources {
            namespace: if fits { namespace } else { "souleco".to_owned() },
            table: config.bool_or("enchanting-table.enabled", true),
            villagers: config.bool_or("villager.enabled", true),
            loot: config.bool_or("loot.enabled", true),
            top_level: whole(config.get("enchanting-table.maximum-obtainable-level"), 30, 1, 1000),
        }
    }
}

/// A definition with its effects, for the compiler.
pub struct Loaded {
    /// The enchantment.
    pub enchant: Arc<Enchant>,
    /// Its file.
    pub path: String,
    /// The whole definition.
    pub node: Node,
}

/// Everything the files say.
#[derive(Default)]
pub struct Book {
    /// `config.yml`.
    pub sources: Sources,
    /// The targets.
    pub targets: Vec<Arc<Target>>,
    /// The types.
    pub kinds: Vec<Arc<Kind>>,
    /// The rarities.
    pub rarities: Vec<Arc<Rarity>>,
    /// Own enchantments and those of the game that `vanillaenchants.yml` names, own ones first,
    /// each group by id.
    pub all: Vec<Arc<Enchant>>,
    /// Definitions left out because something they need is not there.
    pub waiting: usize,
    /// Where an enchantment is in `all`, by registry id.
    index: FastMap<Box<str>, usize>,
}

impl Book {
    /// Our own enchantments.
    pub fn own(&self) -> impl Iterator<Item = &Arc<Enchant>> {
        self.all.iter().filter(|e| e.own)
    }

    /// The enchantment with a registry id.
    #[must_use]
    pub fn get(&self, key: &str) -> Option<&Arc<Enchant>> {
        self.all.get(*self.index.get(key)?)
    }

    /// The enchantment with an id, a registry id or a name as players write it.
    #[must_use]
    pub fn find(&self, text: &str) -> Option<&Arc<Enchant>> {
        let text = text.trim().to_ascii_lowercase();
        let id = text.replace([' ', '-'], "_");
        self.get(&text)
            .or_else(|| self.all.iter().find(|e| e.id == id))
            .or_else(|| self.all.iter().find(|e| text::plain(&e.name).eq_ignore_ascii_case(&text)))
    }

    /// Whether two enchantments go together on one item, as far as the configuration says.
    #[must_use]
    pub fn compatible(&self, a: &str, b: &str) -> bool {
        let against = |one: &str, other: &str| {
            self.get(one).is_some_and(|e| e.alone || e.conflicts.iter().any(|c| c == other))
        };
        if a == b || against(a, b) || against(b, a) {
            return false;
        }
        match (self.get(a), self.get(b)) {
            (Some(a), Some(b)) => a.kind.id != b.kind.id || a.kind.limit != Some(1),
            _ => true,
        }
    }
}

impl Enchant {
    /// The name with a level, as the game shows it: none for the only level.
    #[must_use]
    pub fn title(&self, level: u32) -> String {
        self.title_in(Language::English, level)
    }

    /// [`title`](Self::title) as readers of a language see it.
    #[must_use]
    pub fn title_in(&self, language: Language, level: u32) -> String {
        let name = language.tr(&self.name);
        if level == 0 || (level == 1 && self.max_level == 1) {
            return name;
        }
        format!("{name} {}", util::roman(i64::from(level)))
    }

    /// The description for a level.
    #[must_use]
    pub fn describe(&self, language: Language, level: u32, player: Option<Uuid>) -> String {
        let at = f64::from(level);
        let filled = text::fill(&language.tr(&self.description), |name| {
            if name == "level" {
                return Some(level.to_string());
            }
            let (_, value) = self.values.iter().find(|(n, _)| n == name)?;
            Some(util::nice(value.at_level(at)))
        });
        text::external(player, &filled)
    }
}

/// The items of every target, for tests of a stack. Needs the tags of the data packs.
pub struct Items(FastMap<Box<str>, ItemTest>);

impl Items {
    /// Resolves the targets.
    #[must_use]
    pub fn resolve(targets: &[Arc<Target>], notes: &mut Vec<String>) -> Items {
        let mut out = FastMap::default();
        for target in targets {
            let mut own = Vec::new();
            let test = ItemTest::compile(&target.items, &mut own);
            notes.extend(own.iter().map(|n| format!("enchants/targets.yml, target `{}`: {n}", target.id)));
            out.insert(target.id.as_str().into(), test);
        }
        Items(out)
    }

    /// Whether an enchantment can be put on a stack.
    #[must_use]
    pub fn fits(&self, enchant: &Enchant, stack: abi::ItemStack) -> bool {
        enchant.targets.iter().any(|t| self.0.get(t.id.as_str()).is_some_and(|test| test.matches(stack)))
    }
}

#[cfg(test)]
pub mod tests {
    use super::read::{discoverable, requirement, target_item};
    use super::*;

    /// The built-in configuration, written to a folder of its own.
    pub fn defaults(name: &str, has: Has<'_>) -> (Book, Vec<Loaded>, Vec<String>) {
        let dir = std::env::temp_dir().join(format!("souleco-enchants-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let mut notes = Vec::new();
        files::write_defaults(&dir, "enchants", &mut notes);
        let (book, loaded) = Book::read(&dir, has, &mut notes);
        let _ = std::fs::remove_dir_all(&dir);
        (book, loaded, notes)
    }

    #[test]
    fn the_defaults_are_right() {
        let (book, loaded, notes) = defaults("defs", &|_| true);
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!(book.waiting, 0);
        assert_eq!(loaded.len(), 100);
        assert_eq!(book.all.len(), 100 + VANILLA.len());
        for e in &book.all {
            let text = e.describe(Language::English, 1, None);
            let left = text.replace("%ecoskills_", "");
            assert!(e.own || !e.changes.any(), "{} is changed", e.id);
            assert!(!text.is_empty() && !left.contains("placeholder"), "{}: {text}", e.id);
        }
        let thor = book.find("Thor").unwrap();
        assert_eq!((thor.key.as_str(), thor.title(2).as_str()), ("souleco:thor", "&7Thor II"));
        assert_eq!(
            thor.describe(Language::English, 4, None),
            "Gives a &a4%&r chance to strike &a2&r lightning bolts on your opponent"
        );
        assert!(!book.compatible("souleco:one_for_all", "minecraft:sharpness"));
        assert!(!book.compatible("souleco:rumble", "souleco:charge"), "one spell only");
        assert!(book.compatible("souleco:thor", "minecraft:power"));
        assert!(book.get("souleco:permanence_curse").unwrap().no_anvil);
    }

    #[test]
    fn leaves_out_what_lacks_a_module() {
        let (book, _, notes) = defaults("lacks", &|_| false);
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!((book.waiting, book.own().count()), (19, 81));
    }

    #[test]
    fn small_formats() {
        assert_eq!(target_item("#items_swords").unwrap(), "#minecraft:swords");
        assert_eq!(target_item("*Bow").unwrap(), "minecraft:bow");
        assert_eq!(target_item("#my:tag").unwrap(), "#my:tag");
        assert!(target_item("bow name:\"x\"").is_err());
        assert!(target_item("a\"b").is_err());
        assert_eq!(requirement("sharpness:2 remove"), ("sharpness".to_owned(), 2, true));
        assert_eq!(requirement("souleco:thor"), ("souleco:thor".to_owned(), 1, false));
        assert_eq!(requirement("souleco:thor:3"), ("souleco:thor".to_owned(), 3, false));
        let map = Node::parse("{chests: false}").unwrap();
        assert_eq!(
            discoverable(&map),
            Discoverable { chests: false, fishing: true, mob_drops: true, raids: true }
        );
        assert_eq!(discoverable(&Node::Null), Discoverable::default());
        assert!(discoverable(&Node::Bool(true)).raids);
    }

    #[test]
    fn problems_are_told_and_skipped() {
        let dir = std::env::temp_dir().join(format!("souleco-enchants-broken-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("enchants/enchants")).unwrap();
        let write =
            |name: &str, text: &str| std::fs::write(dir.join("enchants/enchants").join(name), text).unwrap();
        write("a.yml", "display-name: A\ntargets: [sword]\nrarity: nope\n");
        write("b.yml", "display-name: B\ntargets: [nothing]\n");
        write("c.yml", "display-name: C\ntargets: [sword]\nconflicts: [nope, a]\nmax-level: 9000\n");
        let mut notes = Vec::new();
        files::write_defaults(&dir, "enchants", &mut notes);
        let (book, _) = Book::read(&dir, &|_| true, &mut notes);
        let _ = std::fs::remove_dir_all(&dir);
        assert_eq!(book.own().map(|e| e.id.as_str()).collect::<Vec<_>>(), ["c"]);
        let c = book.find("c").unwrap();
        assert_eq!((c.max_level, c.conflicts.as_slice()), (MAX_LEVEL, &["souleco:a".to_owned()][..]));
        assert_eq!(notes.len(), 4, "{notes:?}");
    }
}
