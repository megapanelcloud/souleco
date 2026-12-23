//! Reading the definitions.

use super::*;

#[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "clamped")]
pub(super) fn whole(node: &Node, default: u32, min: u32, max: u32) -> u32 {
    node.as_f64().map_or(default, |v| v.clamp(f64::from(min), f64::from(max)) as u32)
}

pub(super) fn rarities(node: &Node) -> Vec<Arc<Rarity>> {
    let mut out = Vec::new();
    for r in node.get("rarities").list() {
        let id = r.str_or("id", "").to_ascii_lowercase();
        let chance = r.f64_or("table-chance", 10.0);
        // The game chooses one enchantment by weight, where the chance was that of each alone:
        // a fifth of it leaves room for the enchantments of the game.
        #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "clamped")]
        let weight = (chance / 5.0).round().clamp(1.0, 1024.0) as u32;
        let anvil_cost = match chance {
            c if c >= 30.0 => 1,
            c if c >= 20.0 => 2,
            c if c >= 8.0 => 4,
            _ => 8,
        };
        out.push(Arc::new(Rarity {
            name: r.str_or("display-name", &id),
            weight: whole(r.get("weight"), weight, 1, 1024),
            anvil_cost: whole(r.get("anvil-cost"), anvil_cost, 0, 1000),
            minimum_level: whole(r.get("minimum-level"), 1, 1, 1000),
            id,
        }));
    }
    out
}

pub(super) fn kinds(node: &Node) -> Vec<Arc<Kind>> {
    let read = |k: &Node| {
        Arc::new(Kind {
            id: k.str_or("id", "").to_ascii_lowercase(),
            format: k.str_or("format", "&7"),
            limit: usize::try_from(k.i64_or("limit", -1)).ok().filter(|l| *l > 0),
            bias: k.f64_or("high-level-bias", 0.0).clamp(0.0, 1.0),
            no_grindstone: k.bool_or("no-grindstone", false),
        })
    };
    node.get("types").list().iter().map(read).collect()
}

/// An item string of a target as a data pack names it.
pub(super) fn target_item(text: &str) -> Result<String, String> {
    let text = text.trim().to_ascii_lowercase();
    if text.contains(char::is_whitespace) || text.contains('?') {
        return Err(format!("`{text}`: a target takes only items and tags, without more"));
    }
    let plain = |id: &str| -> Result<String, String> {
        let id = util::namespaced(id);
        let fits = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b"_-./:".contains(&b);
        if id.bytes().all(fits) && id.matches(':').count() == 1 && !id.ends_with(':') {
            Ok(id)
        } else {
            Err(format!("`{text}` is no item"))
        }
    };
    match text.strip_prefix('#') {
        Some(tag) => Ok(format!("#{}", plain(tag.strip_prefix("items_").unwrap_or(tag))?)),
        None => plain(text.strip_prefix('*').unwrap_or(&text)),
    }
}

/// The items of the target `all`: whatever the game considers worth an enchantment.
pub(super) const ALL_ITEMS: [&str; 4] = [
    "#minecraft:enchantable/durability",
    "#minecraft:enchantable/equippable",
    "#minecraft:enchantable/vanishing",
    "#minecraft:enchantable/weapon",
];

pub(super) fn targets(node: &Node, all_name: &str, notes: &mut Vec<String>) -> Vec<Arc<Target>> {
    let mut out: Vec<Arc<Target>> = Vec::new();
    for t in node.get("targets").list() {
        let id = t.str_or("id", "").to_ascii_lowercase();
        let at = format!("enchants/targets.yml, target `{id}`");
        if !files::valid_id(&id) {
            notes.push(format!("{at}: an `id` may only have a-z, 0-9 and _"));
            continue;
        }
        let slots = match SlotSet::parse(&t.get("slot").strings().join(",")) {
            Ok(slots) if !slots.is_empty() => slots,
            Ok(_) => {
                notes.push(format!("{at}: a `slot` is missing"));
                continue;
            }
            Err(e) => {
                notes.push(format!("{at}: {e}"));
                continue;
            }
        };
        let mut items = Vec::new();
        for item in t.get("items").strings() {
            match target_item(&item) {
                Ok(item) => items.push(item),
                Err(e) => notes.push(format!("{at}: {e}")),
            }
        }
        out.push(Arc::new(Target { name: t.str_or("display-name", &id), id, slots, items }));
    }
    if !out.iter().any(|t| t.id == "all") {
        out.push(Arc::new(Target {
            id: "all".to_owned(),
            name: all_name.to_owned(),
            slots: SlotSet::parse("any").unwrap_or_default(),
            items: ALL_ITEMS.iter().map(|&i| i.to_owned()).collect(),
        }));
    }
    out
}

pub(super) fn discoverable(node: &Node) -> Discoverable {
    let one = |key: &str| node.as_bool().unwrap_or_else(|| node.bool_or(key, *node != Node::Null));
    Discoverable {
        chests: one("chests"),
        fishing: one("fishing"),
        mob_drops: one("mob-drops"),
        raids: one("raids"),
    }
}

/// `id[:level] [remove]`.
pub(super) fn requirement(text: &str) -> (String, u32, bool) {
    let mut words = text.split_whitespace();
    let first = words.next().unwrap_or_default().to_ascii_lowercase();
    let remove = words.any(|w| w.eq_ignore_ascii_case("remove"));
    // A number after the last colon is the level: `souleco:thor:2`, `sharpness:2`, `souleco:thor`.
    let (id, level) = match first.rsplit_once(':') {
        Some((id, level)) if level.parse::<u32>().is_ok() => (id, level.parse().unwrap_or(1)),
        _ => (first.as_str(), 1),
    };
    (id.to_owned(), level.max(1), remove)
}

/// Whether a list of conflicts means everything.
pub(super) fn everything(names: &[String]) -> bool {
    names.iter().any(|n| matches!(n.to_ascii_lowercase().as_str(), "all" | "everything"))
}

pub(super) struct Reader<'a> {
    pub(super) book: Book,
    /// Every own id there is a file for, also of those left out.
    pub(super) files: Vec<String>,
    pub(super) notes: &'a mut Vec<String>,
}

impl Reader<'_> {
    /// The registry id of a configured name; `None` if there is no such enchantment.
    pub(super) fn key(&self, name: &str) -> Option<String> {
        let name = name.trim().to_ascii_lowercase().replace([' ', '-'], "_");
        if name.contains(':') {
            return Some(name);
        }
        if self.files.contains(&name) {
            return Some(format!("{}:{name}", self.book.sources.namespace));
        }
        let name = if name == "sweeping" { "sweeping_edge" } else { &name };
        VANILLA.contains(&name).then(|| format!("minecraft:{name}"))
    }

    pub(super) fn keys(&mut self, at: &str, names: &[String]) -> Vec<String> {
        let mut out = Vec::new();
        for name in names {
            match self.key(name) {
                Some(key) => out.push(key),
                None => self.notes.push(format!("{at}: there is no enchantment `{name}`")),
            }
        }
        out
    }

    pub(super) fn enchant(&mut self, id: &str, at: &str, node: &Node, own: bool) -> Option<Enchant> {
        let kind = node.str_or("type", "normal").to_ascii_lowercase();
        let Some(kind) = self.book.kinds.iter().find(|k| k.id == kind).cloned() else {
            self.notes.push(format!("{at}: there is no type `{kind}` in types.yml"));
            return None;
        };
        let rarity = node.str_or("rarity", "common").to_ascii_lowercase();
        let Some(rarity) = self.book.rarities.iter().find(|r| r.id == rarity).cloned() else {
            self.notes.push(format!("{at}: there is no rarity `{rarity}` in rarity.yml"));
            return None;
        };
        let mut targets = Vec::new();
        for name in node.get("targets").strings() {
            match self.book.targets.iter().find(|t| t.id.eq_ignore_ascii_case(&name)) {
                Some(target) => targets.push(Arc::clone(target)),
                None => self.notes.push(format!("{at}: there is no target `{name}` in targets.yml")),
            }
        }
        targets.sort_by(|a, b| a.id.cmp(&b.id));
        targets.dedup_by(|a, b| a.id == b.id);
        if targets.is_empty() {
            self.notes.push(format!("{at}: it has no target"));
            return None;
        }
        let mut values = Vec::new();
        let named = node.get("placeholders").map().iter().map(|(name, v)| (&**name, v));
        let single = node.has("placeholder").then(|| ("placeholder", node.get("placeholder")));
        for (name, value) in single.into_iter().chain(named) {
            match Num::parse(&value.text().unwrap_or_default()) {
                Ok(num) => values.push((name.to_owned(), num)),
                Err(e) => self.notes.push(format!("{at}, placeholder `{name}`: {e}")),
            }
        }
        let conflicts = node.get("conflicts").strings();
        let alone = everything(&conflicts);
        let conflicts = if alone { Vec::new() } else { self.keys(at, &conflicts) };
        let mut required = Vec::new();
        for text in node.get("required").strings() {
            let (name, level, remove) = requirement(&text);
            match self.key(&name) {
                Some(key) => required.push(Requirement { key, level, remove }),
                None => self.notes.push(format!("{at}: there is no enchantment `{name}`")),
            }
        }
        let max_level = whole(node.get("max-level"), u32::from(own), u32::from(own), MAX_LEVEL);
        let changes = if own {
            Changes::default()
        } else {
            Changes {
                max_level: Some(max_level).filter(|m| *m > 0),
                conflicts: node
                    .has("conflicts")
                    .then(|| if alone { self.everything_but(id) } else { conflicts.clone() }),
                rarity: node.bool_or("use-rarity", false),
            }
        };
        let name = node.str_or("display-name", &node.str_or("name", id));
        let namespace = if own { &self.book.sources.namespace } else { "minecraft" };
        Some(Enchant {
            key: format!("{namespace}:{id}"),
            own,
            name: format!("{}{name}", kind.format),
            description: node.get("description").strings().join(" "),
            values,
            slots: targets.iter().fold(SlotSet::default(), |s, t| s.union(t.slots)),
            targets,
            conflicts,
            alone,
            required,
            max_level,
            enchantable: node.bool_or("enchantable", false),
            tradeable: node.bool_or("tradeable", false),
            discoverable: discoverable(node.get("discoverable")),
            hidden: node.bool_or("hide-from-enchantgui", false),
            // The files of EcoEnchants know this one by its name.
            no_anvil: own && node.bool_or("no-anvil", id == "permanence_curse"),
            kind,
            rarity,
            changes,
            id: id.to_owned(),
        })
    }

    /// Every enchantment there is, but one of the game.
    pub(super) fn everything_but(&self, id: &str) -> Vec<String> {
        let own = self.files.iter().map(|f| format!("{}:{f}", self.book.sources.namespace));
        let vanilla = VANILLA.iter().filter(|v| **v != id).map(|v| format!("minecraft:{v}"));
        own.chain(vanilla).collect()
    }
}

impl Book {
    /// Reads the folder `enchants`. `has` tells whether a module or plugin is there.
    pub fn read(dir: &Path, has: Has<'_>, notes: &mut Vec<String>) -> (Book, Vec<Loaded>) {
        let load =
            |name: &str, notes: &mut Vec<String>| files::load(dir, &format!("enchants/{name}.yml"), notes);
        let config = load("config", notes);
        let lang = load("lang", notes);
        let book = Book {
            sources: Sources::read(&config, notes),
            targets: targets(&load("targets", notes), &lang.str_or("all", "All"), notes),
            kinds: kinds(&load("types", notes)),
            rarities: rarities(&load("rarity", notes)),
            ..Book::default()
        };
        let definitions = files::definitions(dir, "enchants/enchants", notes);
        let vanilla = load("vanillaenchants", notes);
        let files = definitions.iter().map(|d| d.id.clone()).collect();
        let mut reader = Reader { book, files, notes };
        let mut loaded = Vec::new();
        for def in definitions {
            let missing = |name: &String| !has(name);
            if def.node.get("dependencies").strings().iter().any(missing) {
                reader.book.waiting += 1;
                continue;
            }
            if reader.book.sources.namespace == "minecraft" && VANILLA.contains(&def.id.as_str()) {
                reader.notes.push(format!("{}: the game has an enchantment with this id; skipped", def.path));
                continue;
            }
            if let Some(enchant) = reader.enchant(&def.id, &def.path, &def.node, true) {
                let enchant = Arc::new(enchant);
                reader.book.all.push(Arc::clone(&enchant));
                loaded.push(Loaded { enchant, path: def.path, node: def.node });
            }
        }
        let mut found = Vec::new();
        for (name, node) in vanilla.map() {
            let id = name.to_ascii_lowercase();
            let id = if id == "sweeping" { "sweeping_edge" } else { &id };
            if !VANILLA.contains(&id) {
                reader
                    .notes
                    .push(format!("enchants/vanillaenchants.yml: the game has no enchantment `{name}`"));
                continue;
            }
            if found.iter().any(|e: &Arc<Enchant>| e.id == id) {
                continue;
            }
            let at = format!("enchants/vanillaenchants.yml, `{name}`");
            found.extend(reader.enchant(id, &at, node, false).map(Arc::new));
        }
        found.sort_by(|a, b| a.id.cmp(&b.id));
        let mut book = reader.book;
        book.all.append(&mut found);
        book.index = book.all.iter().enumerate().map(|(i, e)| (e.key.as_str().into(), i)).collect();
        (book, loaded)
    }
}
