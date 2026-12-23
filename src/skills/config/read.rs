//! Reading the files of the module.

use super::*;

/// Puts a value into its slot.
pub(super) fn put<T>(list: &mut Vec<Option<T>>, slot: usize, value: T) {
    if list.len() <= slot {
        list.resize_with(slot + 1, || None);
    }
    if let Some(entry) = list.get_mut(slot) {
        *entry = Some(value);
    }
}

/// An entry of `xp-gain-methods` as an effect of the holder every player has.
pub(super) fn gain_effect(skill: &str, method: &Node, conditions: &Node) -> Node {
    let text = |t: &str| Node::Str(t.into());
    let mut args: Vec<(Box<str>, Node)> = method.get("args").map().to_vec();
    args.push(("skill".into(), text(skill)));
    for key in ["multiplier", "value"] {
        if method.has(key) {
            args.push((key.into(), method.get(key).clone()));
        }
    }
    let mut entry: Vec<(Box<str>, Node)> = vec![("id".into(), text(GAIN)), ("args".into(), Node::Map(args))];
    for key in ["trigger", "triggers", "filters", "filter"] {
        if method.has(key) {
            entry.push((key.into(), method.get(key).clone()));
        }
    }
    let all: Vec<Node> = method.get("conditions").list().iter().chain(conditions.list()).cloned().collect();
    entry.push(("conditions".into(), Node::List(all)));
    Node::Map(entry)
}

impl Config {
    /// Reads the folder.
    pub fn read(r: &mut Reload<'_, '_>, slots: &Slots) -> Config {
        let dir: &Path = r.dir;
        let node = files::load(dir, "skills/config.yml", &mut r.compiler.notes);
        let mut config = Config {
            settings: Settings::parse(&node, &mut r.compiler.notes),
            page_sound: Sound::parse(
                node.get("level-gui.page-change-sound"),
                "skills/config.yml, level-gui.page-change-sound",
                &mut r.compiler.notes,
            ),
            node,
            ..Config::default()
        };
        // Stats and effects first: skills refer to them.
        for (folder, stat) in [("skills/stats", true), ("skills/effects", false)] {
            for def in files::definitions(dir, folder, &mut r.compiler.notes) {
                config.read_levelled(r, slots, &def, stat);
            }
        }
        for def in files::definitions(dir, "skills/magic_types", &mut r.compiler.notes) {
            let Some(slot) = slots.magic.slot(&def.id) else { continue };
            let magic = Magic {
                slot,
                name_id: r.compiler.engine.intern(&def.id),
                name: def.node.str_or("name", &def.id),
                rate: r.compiler.num(&def.path, def.node.get("regen-rate"), 0.0),
                limit: r.compiler.num(&def.path, def.node.get("limit"), 100.0),
                full: def.node.bool_or("join-on-full", true),
                id: def.id,
            };
            put(&mut config.magic, slot, magic);
        }
        let mut gains = Vec::new();
        for def in files::definitions(dir, "skills/skills", &mut r.compiler.notes) {
            config.read_skill(r, slots, &def, &mut gains);
        }
        if !gains.is_empty() {
            let gains = Node::Map(vec![("effects".into(), Node::List(gains))]);
            config.gains = Some(r.holder("skills", "skills/skills", &gains));
        }
        config
    }

    pub(super) fn read_levelled(
        &mut self,
        r: &mut Reload<'_, '_>,
        slots: &Slots,
        def: &Definition,
        stat: bool,
    ) {
        let Some(slot) = slots.levels.slot(&def.id) else { return };
        if self.levels.get(slot).is_some_and(Option::is_some) {
            r.compiler.note(&def.path, "a stat has the same id; skipped");
            return;
        }
        let levelled = Levelled {
            slot,
            stat,
            name_id: r.compiler.engine.intern(&def.id),
            name: def.node.str_or("name", &def.id),
            description: Described::parse(r, def),
            place: Place::parse(def.node.get("gui")),
            holder: r.holder(&def.id, &def.path, &def.node),
            id: def.id.clone(),
        };
        put(&mut self.levels, slot, levelled);
    }

    pub(super) fn read_skill(
        &mut self,
        r: &mut Reload<'_, '_>,
        slots: &Slots,
        def: &Definition,
        gains: &mut Vec<Node>,
    ) {
        let Some(slot) = slots.skills.slot(&def.id) else { return };
        let curve = match Curve::parse(&def.node) {
            Ok(curve) => curve,
            Err(e) => {
                r.compiler.note(&def.path, format_args!("{e}; skipped"));
                return;
            }
        };
        let mut rewards = Vec::new();
        for reward in def.node.get("rewards").list() {
            let id = reward.str_or("reward", "");
            match self.level_named(slots, &id) {
                Some(levelled) => rewards.push(Reward::parse(reward, levelled.slot)),
                None => r.compiler.note(&def.path, format_args!("there is no stat or effect `{id}`")),
            }
        }
        let mut messages: Vec<(u32, Vec<String>)> = Vec::new();
        for (level, lines) in def.node.get("reward-messages").map() {
            match level.parse() {
                Ok(level) => messages.push((level, lines.strings())),
                Err(_) => r.compiler.note(&def.path, format_args!("reward-messages: `{level}` is no level")),
            }
        }
        messages.sort_by_key(|(level, _)| *level);
        for (i, method) in def.node.get("xp-gain-methods").list().iter().enumerate() {
            if !method.has("trigger") && !method.has("triggers") {
                r.compiler
                    .note(&def.path, format_args!("xp-gain-methods, entry {}: a trigger is missing", i + 1));
                continue;
            }
            gains.push(gain_effect(&def.id, method, def.node.get("conditions")));
        }
        let up = format!("{}, level-up-effects", def.path);
        let gui = def.node.get("gui");
        let skill = Skill {
            slot,
            name_id: r.compiler.engine.intern(&def.id),
            name: def.node.str_or("name", &def.id),
            description: Described::parse(r, def),
            place: Place::parse(gui),
            lore: gui.get("lore").strings(),
            level_title: gui.get("level-title").text(),
            hidden: def.node.bool_or("hide-before-level-1", false),
            curve,
            rewards,
            level_up: r.compiler.chain(&up, def.node.get("level-up-effects")),
            messages,
            id: def.id.clone(),
        };
        put(&mut self.skills, slot, skill);
    }
}
