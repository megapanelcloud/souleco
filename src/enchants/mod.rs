//! Enchantments: real ones of the game, made by a data pack from the configuration, whose effects
//! the engine runs.
//!
//! The pack is written in `load`, before the server reads its data packs, so new enchantments are
//! there with the next start. The enchanting table, villagers, loot, the anvil and the grindstone
//! treat them like those of the game without any handler of ours; `station` adds the few rules a
//! data pack cannot express.

mod commands;
mod defs;
mod effects;
mod item;
mod menus;
mod pack;
mod station;
pub(crate) mod tools;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, RwLock};

use soulshale_plugin::prelude::*;
use soulshale_plugin::{World, raw, registry_entries, registry_entry};

use crate::core::lang::Lang;
use crate::core::util::{self, FastMap, FastSet, lock, read, write};
use crate::core::yaml::Node;
use crate::core::{files, text};
use crate::enchants::defs::{Book, Enchant, Items};
use crate::enchants::pack::{Files, Prints};
use crate::engine::conditions::world_ids;
use crate::engine::holder::{Active, Holder};
use crate::engine::trigger::{Slot, SlotSet};
use crate::engine::{Engine, Query, Source};
use crate::module::{Module, Reload, Setup};

mod info;

/// The loaded configuration.
#[derive(Default)]
struct Live {
    book: Book,
    /// What each enchantment does and where, by registry id. Only those with effects.
    holders: FastMap<Box<str>, (Arc<Holder>, SlotSet)>,
    /// Every slot any of them works in.
    slots: SlotSet,
    /// Worlds without effects.
    worlds_off: Vec<World>,
    items: Option<Items>,
    /// The registry ids the server knows.
    known: FastSet<Box<str>>,
    /// The highest levels of the game's enchantments, by registry id.
    game_levels: FastMap<Box<str>, u32>,
    /// `config.yml`, for the menus.
    config: Node,
    rules: station::Rules,
}

impl Live {
    /// The highest level of an enchantment.
    fn max_level(&self, e: &Enchant) -> u32 {
        match e.max_level {
            0 => self.game_levels.get(e.key.as_str()).copied().unwrap_or(1),
            level => level,
        }
    }

    /// Whether the server has the enchantment: one that is new since the start is not there yet.
    fn knows(&self, e: &Enchant) -> bool {
        self.known.contains(e.key.as_str())
    }

    /// Whether an enchantment can be put on a stack that has others already.
    fn applies(&self, e: &Enchant, stack: &ItemStack, has: &[(String, u32)]) -> bool {
        let met = |r: &defs::Requirement| has.iter().any(|(k, l)| *k == r.key && *l >= r.level);
        let makes_way = |key: &str| e.required.iter().any(|r| r.remove && r.key == key);
        let room = e.kind.limit.is_none_or(|limit| {
            let same = has.iter().filter(|(k, _)| self.book.get(k).is_some_and(|o| o.kind.id == e.kind.id));
            same.count() < limit
        });
        self.items.as_ref().is_some_and(|items| items.fits(e, stack.handle()))
            && has.iter().all(|(k, _)| *k == e.key || makes_way(k) || self.book.compatible(&e.key, k))
            && (room || has.iter().any(|(k, _)| *k == e.key))
            && e.required.iter().all(met)
    }
}

/// What is on disk and what the server has read.
#[derive(Default)]
struct Packs {
    folder: Option<PathBuf>,
    /// What the pack was when the server read it.
    loaded: Prints,
    /// What it is now.
    written: Prints,
}

/// The module.
pub struct Enchants {
    engine: Arc<Engine>,
    dir: PathBuf,
    lang: Lang,
    live: RwLock<Arc<Live>>,
    packs: Mutex<Packs>,
    handlers: Mutex<Vec<station::Handler>>,
    /// The modules that are switched on, for `dependencies`.
    modules: Vec<&'static str>,
}

/// Gives the engine the enchantments on a player's items.
struct Worn(Arc<Enchants>);

impl Source for Worn {
    fn slots(&self) -> SlotSet {
        read(&self.0.live).slots
    }

    fn item(&self, q: &Query<'_>, slot: Slot, stack: &ItemStack, out: &mut Vec<Active>) {
        let Some(text) = item::working(stack) else {
            return;
        };
        let live = self.0.live();
        for (key, level) in item::levels(&text) {
            let Some((holder, slots)) = live.holders.get(key) else {
                continue;
            };
            if slots.contains(slot) && !live.is_off(q) {
                out.push(Active { holder: Arc::clone(holder), level: f64::from(level), slot });
            }
        }
    }
}

impl Live {
    fn is_off(&self, q: &Query<'_>) -> bool {
        !self.worlds_off.is_empty()
            && q.ctx.entity(q.player).location().is_ok_and(|l| self.worlds_off.contains(&World(l.world)))
    }
}

/// The module that provides what another plugin did.
fn stands_for(plugin: &str) -> String {
    let name = plugin.to_ascii_lowercase();
    name.strip_prefix("eco").map_or(name.clone(), str::to_owned)
}

/// Starts the module.
pub fn start(s: &mut Setup<'_>) -> Result<Arc<dyn Module>> {
    let enchants = Arc::new(Enchants {
        engine: Arc::clone(s.engine),
        dir: s.dir.to_owned(),
        lang: Lang::default(),
        live: RwLock::default(),
        packs: Mutex::default(),
        handlers: Mutex::default(),
        modules: s.modules.to_vec(),
    });
    // The first reload reads everything again and tells about problems in the files.
    let mut unheard = Vec::new();
    enchants.lang.reload(s.dir, "enchants", &mut unheard);
    let (book, _) = enchants.read(s.dir, &mut unheard);
    enchants.write_pack(&book, s.notes);
    for e in book.own() {
        s.load.permission(&format!("ecoenchants.fromtable.{}", e.id), PermissionDefault::True)?;
    }
    *write(&enchants.live) = Arc::new(Live { book, ..Live::default() });
    s.engine.register_source(Arc::new(Worn(Arc::clone(&enchants))));
    let asked = Arc::clone(&enchants);
    s.engine.register_placeholders("ecoenchants", move |player, params| asked.placeholder(player, params))?;
    effects::register(&enchants);
    station::register(s.load, &enchants)?;
    commands::register(s.load, &enchants)?;
    s.offers.enchants = Some(Arc::clone(&enchants));
    Ok(enchants)
}

impl Enchants {
    /// The configuration as it is now.
    fn live(&self) -> Arc<Live> {
        Arc::clone(&read(&self.live))
    }

    fn read(&self, dir: &Path, notes: &mut Vec<String>) -> (Book, Vec<defs::Loaded>) {
        let has = |name: &str| self.modules.contains(&stands_for(name).as_str());
        Book::read(dir, &has, notes)
    }

    /// The files the pack must have; `None` if it has to stay as it is.
    fn files(&self, folder: &Path, book: &Book, notes: &mut Vec<String>) -> Option<Files> {
        if files::is_broken(&self.dir.join("enchants/config.yml")) {
            // Without the right namespace every item would lose its enchantments.
            notes.push(
                "enchants: config.yml cannot be read, so the data pack stays as it is until that is repaired"
                    .to_owned(),
            );
            return None;
        }
        let mut files = pack::build(book, &|id| pack::original(&self.dir, id), notes);
        let ids = files::ids(&self.dir, "enchants/enchants");
        pack::keep(folder, &book.sources.namespace, &ids, &mut files);
        Some(files)
    }

    /// Writes the data pack in `load`.
    fn write_pack(&self, book: &Book, notes: &mut Vec<String>) {
        let Some(folder) = pack::folder(&self.dir) else {
            notes.push(
                "enchants: the folder of the server was not found, no enchantment is registered".to_owned(),
            );
            return;
        };
        let prints = if let Some(files) = self.files(&folder, book, &mut Vec::new()) {
            match pack::sync(&folder, &files) {
                Ok(done) if done != pack::Synced::default() => soulshale_plugin::info!(
                    "enchantments: wrote {} and removed {} files of the data pack",
                    done.written,
                    done.removed
                ),
                Ok(_) => {}
                Err(e) => notes.push(format!("enchants: could not write the data pack: {e}")),
            }
            pack::prints(&files)
        } else {
            pack::prints(&pack::on_disk(&folder))
        };
        *lock(&self.packs) = Packs { folder: Some(folder), loaded: prints.clone(), written: prints };
    }

    /// Writes the data pack again after a change and tells what needs a restart.
    fn update_pack(&self, book: &Book, notes: &mut Vec<String>) {
        let Some(folder) = lock(&self.packs).folder.clone() else {
            return;
        };
        let Some(files) = self.files(&folder, book, notes) else {
            return;
        };
        let prints = pack::prints(&files);
        let same = lock(&self.packs).written == prints;
        if !same {
            match pack::sync(&folder, &files) {
                Ok(_) => lock(&self.packs).written.clone_from(&prints),
                Err(e) => notes.push(format!("enchants: could not write the data pack: {e}")),
            }
        }
        let (ids, more) = pack::differences(&lock(&self.packs).loaded, &prints);
        if !ids.is_empty() {
            const MOST: usize = 10;
            let names = ids.iter().take(MOST).map(String::as_str).collect::<Vec<_>>().join(", ");
            let rest =
                if ids.len() > MOST { format!(" and {} more", ids.len() - MOST) } else { String::new() };
            notes.push(format!(
                "enchants: restart the server for the new name, items, levels or costs of {names}{rest}; effects already work as configured"
            ));
        } else if more {
            notes.push(
                "enchants: restart the server for the changed targets, conflicts or sources of enchantments"
                    .to_owned(),
            );
        }
    }

    /// Checks where the server really reads data packs from.
    fn check_folder(&self) {
        let Ok(real) = raw::data::data_pack_dir().map(|dir| PathBuf::from(dir).join("souleco")) else {
            return;
        };
        let full = |p: &Path| p.parent().and_then(|p| p.canonicalize().ok());
        let mut packs = lock(&self.packs);
        if packs.folder.as_ref().is_some_and(|f| full(f).is_some() && full(f) == full(&real)) {
            return;
        }
        packs.folder = Some(real);
        packs.written = Prints::default();
        packs.loaded = Prints::default();
    }
}

impl Module for Enchants {
    fn name(&self) -> &'static str {
        "enchants"
    }

    fn reload(&self, r: &mut Reload<'_, '_>) -> String {
        self.check_folder();
        self.lang.reload(r.dir, "enchants", &mut r.compiler.notes);
        let config = files::load(r.dir, "enchants/config.yml", &mut r.compiler.notes);
        let targets = files::load(r.dir, "enchants/targets.yml", &mut Vec::new());
        let (book, loaded) = self.read(r.dir, &mut r.compiler.notes);
        self.update_pack(&book, &mut r.compiler.notes);
        let known: FastSet<Box<str>> = registry_entries("minecraft:enchantment")
            .unwrap_or_default()
            .into_iter()
            .map(Into::into)
            .collect();
        let mut live = Live {
            items: Some(Items::resolve(&book.targets, &mut r.compiler.notes)),
            rules: station::Rules::read(&config, &targets, &book, &mut r.compiler.notes),
            ..Live::default()
        };
        for l in &loaded {
            effects::compiling(&l.enchant.key);
            let holder = r.holder(&l.enchant.id, &l.path, &l.node);
            if !holder.is_empty() {
                live.slots = live.slots.union(l.enchant.slots);
                live.holders.insert(l.enchant.key.as_str().into(), (holder, l.enchant.slots));
            }
        }
        effects::compiling("");
        for e in book.all.iter().filter(|e| !e.own && e.max_level == 0) {
            let json = registry_entry("minecraft:enchantment", &e.key).unwrap_or_default();
            let level =
                Node::parse(&json).ok().and_then(|n| u32::try_from(n.get("max_level").as_i64()?).ok());
            live.game_levels.extend(level.map(|l| (e.key.as_str().into(), l)));
        }
        for name in config.get("disabled-in-worlds").strings() {
            match world_ids(&name).iter().find_map(|n| World::find(n).ok()) {
                Some(world) => live.worlds_off.push(world),
                None => r.compiler.note("enchants/config.yml", format_args!("there is no world `{name}`")),
            }
        }
        let count = loaded.len();
        let waiting = book.waiting;
        let missing = book.own().filter(|e| !known.contains(e.key.as_str())).count();
        (live.book, live.known, live.config) = (book, known, config);
        let rules = live.rules.clone();
        *write(&self.live) = Arc::new(live);
        station::arm(&lock(&self.handlers), &rules);
        let mut said = format!("{count} enchantments");
        if waiting > 0 {
            said.push_str(&format!(", {waiting} more wait for another module"));
        }
        if missing > 0 {
            said.push_str(&format!(", {missing} not registered before a restart"));
        }
        said
    }

    fn holders(&self) -> Vec<Arc<Holder>> {
        read(&self.live).holders.values().map(|(h, _)| Arc::clone(h)).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modules_stand_for_plugins() {
        assert_eq!(stands_for("EcoSkills"), "skills");
        assert_eq!(stands_for("Talismans"), "talismans");
        assert_eq!(stands_for("EcoJobs"), "jobs");
    }
}
