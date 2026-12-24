//! The configuration, compiled: skills, stats, effects, magic types and the settings around them.

use crate::core::i18n::Language;
use std::path::Path;
use std::sync::Arc;

use soulshale_plugin::Text;
use soulshale_plugin::abi::players::sound_source;
use soulshale_plugin::bossbar::{BarColor, BarStyle};

use crate::core::expr::Num;
use crate::core::files::{self, Definition};
use crate::core::text;
use crate::core::util::{nice, roman};
use crate::core::yaml::Node;
use crate::engine::conditions::Worlds;
use crate::engine::effects::world::sound_id;
use crate::engine::holder::{Block, Holder};
use crate::module::Reload;
use crate::skills::curve::{Curve, Reward};
use crate::skills::data::Slots;

mod hud;
mod read;

pub use hud::Bar;
pub use hud::Hud;
pub use hud::Sound;
pub use hud::Title;

/// The effect that gives experience for an entry of `xp-gain-methods`. The space keeps it out of
/// reach of configurations.
pub const GAIN: &str = "skill xp";

/// A description with its own placeholders.
#[derive(Debug, Default)]
pub struct Described {
    text: String,
    placeholders: Vec<(String, Num)>,
}

impl Described {
    fn parse(r: &mut Reload<'_, '_>, def: &Definition) -> Described {
        let mut placeholders = Vec::new();
        if def.node.has("placeholder") {
            let value = r.compiler.num(&def.path, def.node.get("placeholder"), 0.0);
            placeholders.push(("placeholder".to_owned(), value));
        }
        for (name, value) in def.node.get("placeholders").map() {
            let at = format!("{}, placeholder `{name}`", def.path);
            placeholders.push((name.to_string(), r.compiler.num(&at, value, 0.0)));
        }
        Described { text: def.node.str_or("description", ""), placeholders }
    }

    /// The value of one of its placeholders at a level.
    #[must_use]
    pub fn value(&self, name: &str, level: f64) -> Option<String> {
        let (_, value) = self.placeholders.iter().find(|(n, _)| n == name)?;
        Some(nice(value.at_level(level)))
    }

    /// The text at a level.
    #[must_use]
    pub fn at(&self, language: Language, level: f64) -> String {
        let text = language.tr(&self.text);
        text::fill(&text, |name| self.value(name, level).or_else(|| level_text(name, level)))
    }
}

/// `%level%`, `%level_numeral%`, `%previous_level%` and `%level_2%` (two levels further).
#[allow(clippy::cast_possible_truncation, reason = "levels are small whole numbers")]
fn level_text(name: &str, level: f64) -> Option<String> {
    let (name, numeral) = match name.strip_suffix("_numeral") {
        Some(name) => (name, true),
        None => (name, false),
    };
    let level = match name {
        "level" => level,
        "previous_level" => level - 1.0,
        _ => level + f64::from(name.strip_prefix("level_")?.parse::<u16>().ok()?),
    } as i64;
    Some(if numeral { roman(level) } else { level.to_string() })
}

/// Where something is in a menu.
#[derive(Debug, Default)]
pub struct Place {
    /// The slots, none if it is not shown.
    pub slots: Vec<u32>,
    /// The item string.
    pub icon: String,
}

impl Place {
    fn parse(node: &Node) -> Place {
        let slots = if node.bool_or("enabled", true) { places(node, "position") } else { Vec::new() };
        Place { slots, icon: node.str_or("icon", "") }
    }
}

/// The slots of a menu entry: `locations` (a list of row and column), or `row` and `column` below
/// `key`, `location` or directly in it.
#[must_use]
pub fn places(node: &Node, key: &str) -> Vec<u32> {
    let slot = |n: &Node| crate::core::gui::slot_at(n.get("row").as_i64()?, n.get("column").as_i64()?);
    let several: Vec<u32> = node.get("locations").list().iter().filter_map(slot).collect();
    if !several.is_empty() {
        return several;
    }
    let one = [node.get(key), node.get("location"), node].into_iter().find(|n| n.has("row"));
    one.and_then(slot).into_iter().collect()
}

/// A skill.
pub struct Skill {
    /// Its slot.
    pub slot: usize,
    /// Its id.
    pub id: String,
    /// Its number in [`Engine::intern`](crate::engine::Engine::intern).
    pub name_id: u32,
    /// Its name, with colors.
    pub name: String,
    /// What it is.
    pub description: Described,
    /// Its place in the menu.
    pub place: Place,
    /// `%gui_lore%`.
    pub lore: Vec<String>,
    /// The title of its own menu.
    pub level_title: Option<String>,
    /// Whether players only see it once they have level 1.
    pub hidden: bool,
    /// What levels cost.
    pub curve: Curve,
    /// What levels give.
    pub rewards: Vec<Reward>,
    /// Effects that run on a new level.
    pub level_up: Vec<Block>,
    /// `reward-messages`, by the level they start at.
    pub messages: Vec<(u32, Vec<String>)>,
}

impl Skill {
    /// Whether a player at a level may see it.
    #[must_use]
    pub fn is_known(&self, level: u32) -> bool {
        level > 0 || !self.hidden
    }

    /// The lines about the rewards of a level.
    #[must_use]
    pub fn reward_lines(&self, level: u32) -> &[String] {
        let fits = self.messages.iter().rev().find(|(from, _)| *from <= level);
        fits.or(self.messages.first()).map_or(&[], |(_, lines)| lines)
    }

    /// The levels of a stat or effect all its rewards give at a level.
    #[must_use]
    pub fn gives(&self, slot: usize, level: u32) -> i32 {
        let mine = self.rewards.iter().filter(|r| r.slot == slot);
        mine.fold(0, |sum: i32, r| sum.saturating_add(r.total(level)))
    }
}

/// A stat or an effect.
pub struct Levelled {
    /// Its slot.
    pub slot: usize,
    /// Its id.
    pub id: String,
    /// Whether it is a stat, which items can raise.
    pub stat: bool,
    /// Its number in [`Engine::intern`](crate::engine::Engine::intern).
    pub name_id: u32,
    /// Its name, with colors.
    pub name: String,
    /// What it does.
    pub description: Described,
    /// Its place in the menu of stats.
    pub place: Place,
    /// What it does.
    pub holder: Arc<Holder>,
}

/// A magic type.
pub struct Magic {
    /// Its slot.
    pub slot: usize,
    /// Its id.
    pub id: String,
    /// Its number in [`Engine::intern`](crate::engine::Engine::intern).
    pub name_id: u32,
    /// Its name, with colors.
    pub name: String,
    /// How much comes back per second.
    pub rate: Num,
    /// The most a player can have.
    pub limit: Num,
    /// Whether players join with all of it.
    pub full: bool,
}

/// The settings of `config.yml`.
#[derive(Default)]
pub struct Settings {
    /// Where the module does nothing.
    pub off: Worlds,
    /// Whether levels are ranked.
    pub board: bool,
    /// How many players each ranking keeps.
    pub board_size: usize,
    /// Seconds before a ranking is made again.
    pub board_age: u64,
    /// The permanent action bar, if it is on.
    pub hud: Option<Hud>,
    /// Milliseconds without input after which a player gains nothing, if that is on.
    pub idle: Option<i64>,
    /// The action bar message of gained experience.
    pub gain_message: Option<String>,
    /// The boss bar of gained experience.
    pub gain_bar: Option<Bar>,
    /// The sound of gained experience.
    pub gain_sound: Option<Sound>,
    /// The chat lines of a new level.
    pub level_message: Vec<String>,
    /// The title of a new level.
    pub level_title: Option<Title>,
    /// The sound of a new level.
    pub level_sound: Option<Sound>,
}

impl Settings {
    fn parse(node: &Node, notes: &mut Vec<String>) -> Settings {
        const AT: &str = "skills/config.yml";
        #[allow(clippy::cast_possible_truncation, reason = "clamped")]
        let ticks = |n: &Node, key: &str| (n.f64_or(key, 0.5).clamp(0.0, 60.0) * 20.0) as i32;
        let gain = node.get("skills.gain-xp");
        let up = node.get("skills.level-up");
        let hud = node.get("persistent-action-bar");
        let title = up.get("title");
        let message = up.get("message");
        let on = |n: &Node| n.bool_or("enabled", true);
        Settings {
            off: Worlds::new(&node.get("disabled-in-worlds").strings()),
            board: node.bool_or("leaderboard.enabled", true),
            board_size: usize::try_from(node.i64_or("leaderboard.size", 500)).unwrap_or(0).clamp(10, 10_000),
            board_age: u64::try_from(node.i64_or("leaderboard.refresh-seconds", 60)).unwrap_or(0).max(5),
            hud: hud.bool_or("enabled", false).then(|| Hud {
                format: hud.str_or("format", ""),
                permission: hud.bool_or("require-permission", false),
                off: Worlds::new(&hud.get("disabled-in-worlds").strings()),
            }),
            idle: node
                .bool_or("skills.prevent-levelling-while-afk", true)
                .then(|| node.i64_or("skills.afk-after-seconds", 300).clamp(1, 86_400) * 1000),
            gain_message: on(gain.get("action-bar")).then(|| gain.str_or("action-bar.message", "")),
            gain_bar: Bar::parse(gain.get("boss-bar"), notes),
            gain_sound: Sound::parse(gain.get("sound"), &format!("{AT}, skills.gain-xp.sound"), notes),
            level_message: if on(message) { message.get("message").strings() } else { Vec::new() },
            level_title: title.bool_or("enabled", false).then(|| Title {
                title: title.str_or("title", ""),
                subtitle: title.str_or("subtitle", ""),
                times: [ticks(title, "fade-in"), ticks(title, "stay"), ticks(title, "fade-out")],
            }),
            level_sound: Sound::parse(up.get("sound"), &format!("{AT}, skills.level-up.sound"), notes),
        }
    }
}

/// Everything read from the module's folder. Lists by slot have holes for what is not configured.
#[derive(Default)]
pub struct Config {
    skills: Vec<Option<Skill>>,
    levels: Vec<Option<Levelled>>,
    magic: Vec<Option<Magic>>,
    /// The holder every player has: one effect per way to gain experience.
    pub gains: Option<Arc<Holder>>,
    /// Settings.
    pub settings: Settings,
    /// `config.yml`, for the menus.
    pub node: Node,
    /// The sound of turning a page.
    pub page_sound: Option<Sound>,
}

impl Config {
    /// A skill by slot.
    #[must_use]
    pub fn skill(&self, slot: usize) -> Option<&Skill> {
        self.skills.get(slot)?.as_ref()
    }

    /// A stat or effect by slot.
    #[must_use]
    pub fn level(&self, slot: usize) -> Option<&Levelled> {
        self.levels.get(slot)?.as_ref()
    }

    /// A magic type by slot.
    #[must_use]
    pub fn magic(&self, slot: usize) -> Option<&Magic> {
        self.magic.get(slot)?.as_ref()
    }

    /// Every skill.
    pub fn skills(&self) -> impl Iterator<Item = &Skill> {
        self.skills.iter().flatten()
    }

    /// Every stat and effect.
    pub fn levels(&self) -> impl Iterator<Item = &Levelled> {
        self.levels.iter().flatten()
    }

    /// Every magic type.
    pub fn magics(&self) -> impl Iterator<Item = &Magic> {
        self.magic.iter().flatten()
    }

    /// A stat or effect by id.
    #[must_use]
    pub fn level_named(&self, slots: &Slots, id: &str) -> Option<&Levelled> {
        self.level(slots.levels.find(id)?)
    }

    /// Fills the placeholders of a text about a skill at a level: its own ones, and those of its
    /// rewards with the levels it gives them. Others stay.
    #[must_use]
    pub fn about(&self, language: Language, slots: &Slots, skill: &Skill, level: u32, line: &str) -> String {
        text::fill(line, |name| {
            let at = f64::from(level);
            match name {
                "skill" => Some(language.tr(&skill.name)),
                "description" => Some(skill.description.at(language, at)),
                _ => {
                    let own = level_text(name, at).or_else(|| skill.description.value(name, at));
                    own.or_else(|| self.about_reward(language, slots, skill, level, name))
                }
            }
        })
    }

    fn about_reward(
        &self,
        language: Language,
        slots: &Slots,
        skill: &Skill,
        level: u32,
        name: &str,
    ) -> Option<String> {
        let name = name.strip_prefix("ecoskills_")?;
        let (reward, ending) = ["_numeral", "_description", ""].into_iter().find_map(|ending| {
            let reward = self.level_named(slots, name.strip_suffix(ending)?)?;
            Some((reward, ending))
        })?;
        if !skill.rewards.iter().any(|r| r.slot == reward.slot) {
            return None;
        }
        let gives = skill.gives(reward.slot, level);
        Some(match ending {
            "_numeral" => roman(i64::from(gives)),
            "_description" => reward.description.at(language, f64::from(gives)),
            _ => gives.to_string(),
        })
    }

    /// Puts the lines of a many-line placeholder in, each with the indent the placeholder had.
    #[must_use]
    pub fn unfold(language: Language, skill: &Skill, level: u32, lines: &[String]) -> Vec<String> {
        let mut out = Vec::with_capacity(lines.len() + 8);
        for line in lines {
            let with = if line.contains("%rewards%") {
                skill.reward_lines(level)
            } else if line.contains("%gui_lore%") {
                &skill.lore
            } else {
                out.push(language.tr(line));
                continue;
            };
            let indent = &line[..line.len() - line.trim_start().len()];
            out.extend(with.iter().map(|l| format!("{indent}{}", language.tr(l))));
        }
        out
    }
}

/// A text for players, with the placeholders of other plugins.
#[must_use]
pub fn shown(player: soulshale_plugin::Uuid, line: &str) -> Text {
    text::colored(&text::external(Some(player), line))
}

#[cfg(test)]
mod tests {
    use super::read::gain_effect;
    use super::*;

    #[test]
    fn levels_in_texts() {
        let show = |name: &str| level_text(name, 4.0);
        assert_eq!(show("level").as_deref(), Some("4"));
        assert_eq!(show("level_numeral").as_deref(), Some("IV"));
        assert_eq!(show("previous_level").as_deref(), Some("3"));
        assert_eq!(show("level_2_numeral").as_deref(), Some("VI"));
        assert_eq!((show("levels"), show("level_x")), (None, None));
        let described = Described {
            text: "%placeholder%% of %chance% at %level%".to_owned(),
            placeholders: vec![
                ("placeholder".to_owned(), Num::parse("%level% * 0.25").unwrap()),
                ("chance".to_owned(), Num::Const(7.0)),
            ],
        };
        assert_eq!(described.at(Language::English, 2.0), "0.5% of 7 at 2");
    }

    #[test]
    fn places_in_menus() {
        let at = |yaml: &str, key: &str| places(&Node::parse(yaml).unwrap(), key);
        assert_eq!(at("position: {row: 3, column: 4}", "position"), [21]);
        assert_eq!(at("row: 1\ncolumn: 5\nlocations: []", "position"), [4]);
        assert_eq!(at("location: {row: 6, column: 5}", "position"), [49]);
        assert_eq!(
            at("row: 1\ncolumn: 5\nlocations: [{row: 1, column: 1}, {row: 1, column: 2}]", "x"),
            [0, 1]
        );
        assert!(at("position: {row: 9, column: 4}", "position").is_empty());
    }

    #[test]
    fn gain_methods_become_effects() {
        let method = Node::parse(
            "trigger: move\nmultiplier: 32\nargs: {chance: 5}\nconditions: [{id: a}]\nfilter: {x: 1}",
        )
        .unwrap();
        let effect = gain_effect("exploration", &method, &Node::parse("[{id: b}]").unwrap());
        assert_eq!(effect.str_or("args.skill", ""), "exploration");
        assert_eq!((effect.i64_or("args.multiplier", 0), effect.i64_or("args.chance", 0)), (32, 5));
        assert_eq!((effect.str_or("trigger", ""), effect.i64_or("filter.x", 0)), ("move".to_owned(), 1));
        assert_eq!(effect.get("conditions").list().len(), 2);
    }
}
