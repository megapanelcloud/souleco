//! What is told about an enchantment.

use super::*;
use crate::core::i18n::{self, Language};

impl Enchants {
    /// `%ecoenchants_<params>%`: everything from memory.
    pub(super) fn placeholder(&self, player: Option<Uuid>, params: &str) -> Option<String> {
        let live = self.live();
        let language = i18n::of_reader(player);
        if params == "count" {
            return Some(live.book.own().count().to_string());
        }
        // Ids have underscores, too: the longest known name at the end counts.
        for name in ["max_level", "name", "type", "rarity", "description", "level"] {
            let Some(id) = params.strip_suffix(name).and_then(|p| p.strip_suffix('_')) else {
                continue;
            };
            let Some(e) = live.book.all.iter().find(|e| e.id == id) else {
                continue;
            };
            return Some(match name {
                "max_level" => live.max_level(e).to_string(),
                "name" => language.tr(&e.name),
                "type" => e.kind.id.clone(),
                "rarity" => language.tr(&e.rarity.name),
                "description" => e.describe(language, live.max_level(e), None),
                _ => {
                    let (holder, _) = live.holders.get(e.key.as_str())?;
                    let set = self.engine.player(player?)?.active();
                    let levels = set.holders.iter().filter(|a| a.holder.uid == holder.uid).map(|a| a.level);
                    util::nice(levels.fold(0.0, f64::max))
                }
            });
        }
        None
    }

    /// What the console reads about an enchantment at a level.
    pub(super) fn told(&self, live: &Live, e: &Enchant, level: u32) -> Vec<String> {
        let lines = live.config.get("enchantinfo.item.lore").strings();
        let about = self.about(live, Language::English, e, &lines);
        [e.title(level), e.describe(Language::English, level, None)]
            .into_iter()
            .chain(about.into_iter().filter(|line| !line.is_empty()))
            .collect()
    }

    /// The configured lines about an enchantment for the menus and the console.
    pub(super) fn about(
        &self,
        live: &Live,
        language: Language,
        e: &Enchant,
        lines: &[String],
    ) -> Vec<String> {
        let word = |path: &str| self.lang.word(language, path, &[]);
        let list = |names: Vec<String>, none: &str| {
            if names.is_empty() { word(none) } else { names.join("&7, ") }
        };
        let conflicts = if e.alone {
            word("all-conflicts")
        } else {
            let against = |o: &&Arc<Enchant>| {
                o.key != e.key && (e.conflicts.contains(&o.key) || o.conflicts.contains(&e.key) || o.alone)
            };
            list(live.book.all.iter().filter(against).map(|o| language.tr(&o.name)).collect(), "no-conflicts")
        };
        let required = e.required.iter().filter_map(|r| {
            let o = live.book.get(&r.key)?;
            Some(o.title_in(language, if r.level > 1 { r.level } else { 0 }))
        });
        let required = list(required.collect(), "no-required");
        let targets = e.targets.iter().map(|t| language.tr(&t.name)).collect::<Vec<_>>().join(", ");
        // The game's own enchantments do not depend on our switches.
        let (found, sources) = (e.discoverable, &live.book.sources);
        let loot = sources.loot || !e.own;
        let yes = |is: bool| word(if is { "yes" } else { "no" });
        let any = found.chests || found.fishing || found.mob_drops || found.raids;
        let max_level = live.max_level(e).to_string();
        let value = |name: &str| {
            Some(match name {
                "max_level" => max_level.clone(),
                "rarity" => language.tr(&e.rarity.name),
                "type" => format!("{}{}", e.kind.format, e.kind.id),
                "targets" => targets.clone(),
                "conflicts" => conflicts.clone(),
                "required" => required.clone(),
                "tradeable" => yes((sources.villagers || !e.own) && e.tradeable),
                "enchantable" => yes((sources.table || !e.own) && e.enchantable),
                "discoverable" => yes(loot && any),
                "discoverable_chests" => yes(loot && found.chests),
                "discoverable_fishing" => yes(loot && found.fishing),
                "discoverable_mob_drops" => yes(loot && found.mob_drops),
                "discoverable_raids" => yes(loot && found.raids),
                _ => return None,
            })
        };
        lines.iter().map(|line| text::fill(&language.tr(line), value)).collect()
    }

    /// An enchanted book with some enchantments, as the commands give it.
    pub(super) fn book_of(&self, live: &Live, list: &[(&Enchant, u32)], count: u32) -> Result<ItemStack> {
        let mut meta = ItemMeta::new();
        for (e, level) in list {
            meta = meta.store_enchant(&e.key, *level);
        }
        if live.config.bool_or("books.descriptions", false) {
            let width = menus::width(&live.config, "books.word-wrap");
            let language = i18n::items();
            let lines =
                list.iter().flat_map(|(e, level)| menus::description(e, language, *level, None, "&8", width));
            meta = meta.lore(lines.map(|l| text::item(&l)));
        }
        ItemStack::of("minecraft:enchanted_book", count)?.with(&meta)
    }
}
