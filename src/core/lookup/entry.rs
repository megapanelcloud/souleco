//! One item of an item text.

use super::*;

pub(super) const VALUE_ARGS: [&str; 15] = [
    "texture",
    "name",
    "item_name",
    "color",
    "custom_model_data",
    "custom-model-data",
    "item_model",
    "damage",
    "max_damage",
    "max_stack_size",
    "head",
    "potion",
    "potion_effect",
    "rarity",
    "trim",
];

pub(super) const FLAGS: [&str; 14] = [
    "unbreakable",
    "glint",
    "no_glint",
    "hide_enchants",
    "hide_attributes",
    "hide_unbreakable",
    "hide_destroys",
    "hide_placed_on",
    "hide_additional_tooltip",
    "hide_dye",
    "hide_armor_trim",
    "hide_potion_effects",
    "hide_tooltip",
    "ungrindable",
];

/// Splits at spaces, with `"..."` keeping spaces.
pub(super) fn tokens(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut quoted = false;
    for c in text.chars() {
        match c {
            '"' => quoted = !quoted,
            c if c.is_whitespace() && !quoted => {
                if !current.is_empty() {
                    out.push(std::mem::take(&mut current));
                }
            }
            c => current.push(c),
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

/// One parsed alternative of an item string.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Entry {
    /// Namespace and id: `minecraft`, `iron_sword`.
    pub id: (String, String),
    /// `*`: the material counts, whatever custom item it is.
    pub wildcard: bool,
    /// How many.
    pub amount: u32,
    /// `sharpness:5`.
    pub enchants: Vec<(String, u32)>,
    /// `key:value` arguments, lower-case key.
    pub args: Vec<(String, String)>,
    /// Single words such as `unbreakable`.
    pub flags: Vec<String>,
}

impl Entry {
    /// Parses one alternative; `None` for an empty text or `air`.
    pub fn parse(text: &str) -> Result<Option<Entry>, String> {
        let tokens = tokens(text);
        let Some(first) = tokens.first() else {
            return Ok(None);
        };
        let mut name = first.to_ascii_lowercase();
        if name == "air" {
            return Ok(None);
        }
        let wildcard = name.starts_with('*');
        if wildcard {
            name.remove(0);
        }
        let mut entry = Entry { wildcard, amount: 1, ..Entry::default() };
        let mut parts = name.splitn(3, ':');
        let (a, b, c) = (parts.next().unwrap_or(""), parts.next(), parts.next());
        entry.id = match (b, c) {
            (None, _) => ("minecraft".to_owned(), a.to_owned()),
            // `diamond:32` is an old way to give the amount.
            (Some(n), None) if n.parse::<u32>().is_ok() => {
                entry.amount = n.parse().unwrap_or(1);
                ("minecraft".to_owned(), a.to_owned())
            }
            (Some(id), None) => (a.to_owned(), id.to_owned()),
            (Some(id), Some(n)) => {
                entry.amount = n.parse().map_err(|_| format!("`{n}` is no amount"))?;
                (a.to_owned(), id.to_owned())
            }
        };
        for token in &tokens[1..] {
            if let Ok(amount) = token.parse::<u32>() {
                entry.amount = amount;
                continue;
            }
            let lower = token.to_ascii_lowercase();
            if FLAGS.contains(&lower.as_str()) {
                entry.flags.push(lower);
                continue;
            }
            let (key, value) = token.split_once(':').unwrap_or((token.as_str(), ""));
            let key = key.to_ascii_lowercase();
            if VALUE_ARGS.contains(&key.as_str()) {
                entry.args.push((key, value.to_owned()));
            } else {
                // `sharpness:5`, `souleco:razor:3`, or a bare enchantment name.
                let (id, level) = match token.rsplit_once(':') {
                    Some((id, level)) if level.parse::<u32>().is_ok() => (id, level.parse().unwrap_or(1)),
                    _ => (token.as_str(), 1),
                };
                entry.enchants.push((id.to_ascii_lowercase(), level));
            }
        }
        entry.amount = entry.amount.clamp(1, 99);
        Ok(Some(entry))
    }

    /// The value of a `key:value` argument.
    #[must_use]
    pub fn arg(&self, name: &str) -> Option<&str> {
        self.args.iter().find(|(k, _)| k == name).map(|(_, v)| v.as_str())
    }

    pub(super) fn flag(&self, name: &str) -> bool {
        self.flags.iter().any(|f| f == name)
    }

    /// Makes the item; `None` when its custom item or material does not exist.
    pub(super) fn build(&self, items: &CustomItems) -> Option<ItemStack> {
        let (namespace, id) = (&self.id.0, &self.id.1);
        let stack = match items.provider(namespace) {
            Some(provider) => provider.build(id)?,
            None => ItemStack::of(&format!("{namespace}:{id}"), 1).ok()?,
        };
        let meta = self.meta(&stack);
        stack.apply(&meta).ok()?;
        stack.set_count(self.amount).ok()?;
        Some(stack)
    }

    pub(super) fn meta(&self, stack: &ItemStack) -> ItemMeta {
        let number = |name: &str| self.arg(name).and_then(|v| v.parse::<u32>().ok());
        let mut meta = ItemMeta::new();
        if let Some(name) = self.arg("name") {
            meta = meta.name(text::item(name));
        }
        if let Some(name) = self.arg("item_name") {
            meta = meta.item_name(text::colored(name));
        }
        if let Some(value) = self.arg("texture") {
            meta = meta.profile(&Profile::textures(value).with_id(texture_id(value)));
        }
        if let Some(name) = self.arg("head") {
            meta = meta.profile(&Profile::named(name));
        }
        if let Some(color) = self.arg("color").and_then(|c| Color::hex(c.trim_start_matches('#'))) {
            meta = if self.id.1.contains("potion") || self.id.1 == "tipped_arrow" {
                meta.potion(&Potion::custom().color(color))
            } else {
                meta.color(color)
            };
        }
        if let Some(v) = number("custom_model_data").or_else(|| number("custom-model-data")) {
            #[allow(clippy::cast_precision_loss, reason = "the component is a float")]
            let v = v as f32;
            meta = meta.custom_model_data(v);
        }
        if let Some(model) = self.arg("item_model") {
            meta = meta.model(model);
        }
        if let Some(v) = number("max_damage") {
            meta = meta.max_damage(v);
        }
        if let Some(v) = number("damage") {
            meta = meta.damage(v);
        }
        if let Some(v) = number("max_stack_size") {
            meta = meta.max_stack_size(v.clamp(1, 99));
        }
        let mut potion = self.arg("potion").map(Potion::of);
        for (_, value) in self.args.iter().filter(|(k, _)| k == "potion_effect") {
            let mut parts = value.split(':');
            let (Some(effect), Some(level), Some(ticks)) = (
                parts.next(),
                parts.next().and_then(|v| v.parse::<u8>().ok()),
                parts.next().and_then(|v| v.parse::<i32>().ok()),
            ) else {
                continue;
            };
            potion = Some(potion.unwrap_or_else(Potion::custom).effect(Effect::new(
                &effect_id(effect),
                level.saturating_sub(1),
                ticks,
            )));
        }
        if let Some(potion) = potion {
            meta = meta.potion(&potion);
        }
        meta = self.enchanted(stack, meta);
        if self.flag("unbreakable") {
            meta = meta.unbreakable();
        }
        if self.flag("glint") {
            meta = meta.glint(true);
        }
        if self.flag("no_glint") {
            meta = meta.glint(false);
        }
        meta = self.hidden(stack, meta);
        if let Some((material, pattern)) = self.arg("trim").and_then(|t| t.split_once(':')) {
            meta = meta.component(
                "minecraft:trim",
                format!(
                    "{{material:\"{}\",pattern:\"{}\"}}",
                    clean(&namespaced(material)),
                    clean(&namespaced(pattern))
                ),
            );
        }
        meta
    }

    fn enchanted(&self, stack: &ItemStack, mut meta: ItemMeta) -> ItemMeta {
        if !self.enchants.is_empty() {
            let book = stack.kind().and_then(Key::name).is_ok_and(|n| n == "minecraft:enchanted_book");
            let component = if book { "minecraft:stored_enchantments" } else { "minecraft:enchantments" };
            // A custom item keeps those it has.
            let has = snbt::numbers(&stack.component(component).unwrap_or_default());
            let has = has.into_iter().filter_map(|(id, level)| Some((id, u32::try_from(level).ok()?)));
            for (id, level) in has.chain(self.enchants.iter().map(|(id, level)| (namespaced(id), *level))) {
                meta = if book { meta.store_enchant(&id, level) } else { meta.enchant(&id, level) };
            }
        }
        meta
    }

    /// Hides the parts of the tooltip the flags name.
    fn hidden(&self, stack: &ItemStack, mut meta: ItemMeta) -> ItemMeta {
        if self.flags.iter().any(|f| f.starts_with("hide_")) {
            let hidden = snbt::parse(&stack.component("minecraft:tooltip_display").unwrap_or_default());
            for component in hidden.unwrap_or_default().get("hidden_components").strings() {
                meta = meta.hide(&component);
            }
        }
        for (flag, component) in [
            ("hide_enchants", "minecraft:enchantments"),
            ("hide_attributes", "minecraft:attribute_modifiers"),
            ("hide_unbreakable", "minecraft:unbreakable"),
            ("hide_destroys", "minecraft:can_break"),
            ("hide_placed_on", "minecraft:can_place_on"),
            ("hide_dye", "minecraft:dyed_color"),
            ("hide_armor_trim", "minecraft:trim"),
            ("hide_potion_effects", "minecraft:potion_contents"),
            ("hide_additional_tooltip", "minecraft:potion_contents"),
        ] {
            if self.flag(flag) {
                meta = meta.hide(component);
            }
        }
        if self.flag("hide_tooltip") {
            meta = meta.hide_tooltip();
        }
        meta
    }
}

/// Only what a resource location may have, so a value cannot end its SNBT string.
pub(super) fn clean(id: &str) -> String {
    id.chars().filter(|c| c.is_ascii_alphanumeric() || "_-./:".contains(*c)).collect()
}

/// A stable profile id for a head texture, so equal heads stack.
pub(super) fn texture_id(value: &str) -> Uuid {
    let hash = |seed: u64| value.bytes().fold(seed, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3));
    Uuid { hi: hash(0xcbf2_9ce4_8422_2325), lo: hash(0x9e37_79b9_7f4a_7c15) | (1 << 63) }
}
