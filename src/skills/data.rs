//! What is kept about a player: levels, experience, base levels of stats and effects, magic.
//!
//! Every skill, stat, effect and magic type gets a slot number the first time its name is seen.
//! Slots stay the same until the server stops, so a player's numbers are plain lists that survive
//! a reload, and progress in something that is not configured right now is still saved.

use std::fmt::Write as _;
use std::sync::RwLock;
use std::time::Instant;

use crate::core::files::valid_id;
use crate::core::util::{read, write};
use crate::core::yaml::Node;
use crate::skills::curve::{MOST_LEVELS, MOST_XP};

/// The version of the file format.
const VERSION: i64 = 1;
/// More names than any configuration has; a file cannot make the lists grow without end.
const MOST_NAMES: usize = 4096;

/// Names with their slots.
#[derive(Default)]
pub struct Names(RwLock<Vec<Box<str>>>);

impl Names {
    /// The slot of a name, a new one if needed.
    pub fn slot(&self, name: &str) -> Option<usize> {
        if let Some(slot) = self.find(name) {
            return Some(slot);
        }
        let mut names = write(&self.0);
        if let Some(slot) = names.iter().position(|n| **n == *name) {
            return Some(slot);
        }
        if names.len() >= MOST_NAMES || !valid_id(name) {
            return None;
        }
        names.push(name.into());
        Some(names.len() - 1)
    }

    /// The slot of a name that has one.
    #[must_use]
    pub fn find(&self, name: &str) -> Option<usize> {
        read(&self.0).iter().position(|n| **n == *name)
    }

    /// Every name in the order of the slots.
    #[must_use]
    pub fn all(&self) -> Vec<Box<str>> {
        read(&self.0).clone()
    }
}

/// The slots of everything a player can have.
#[derive(Default)]
pub struct Slots {
    /// Skills.
    pub skills: Names,
    /// Stats and effects.
    pub levels: Names,
    /// Magic types.
    pub magic: Names,
}

/// The state of a skill.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Progress {
    /// The level.
    pub level: u32,
    /// Experience towards the next one.
    pub xp: f64,
}

/// The amount of a magic type at a moment. It grows by itself, so it is only written down when
/// something changes it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pool {
    /// How much there was; infinite for "full".
    pub amount: f64,
    /// When.
    pub at: Instant,
}

/// The numbers of one player.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Values {
    /// The name, for the leaderboard.
    pub name: Box<str>,
    /// Skills by slot.
    pub skills: Vec<Progress>,
    /// Levels of stats and effects by slot, as rewards and commands gave them.
    pub base: Vec<i32>,
    /// The same with what items and other effects add. Not saved.
    pub total: Vec<i32>,
    /// Magic by slot. Not saved.
    pub magic: Vec<Pool>,
    /// By how much each magic type regenerates faster. Not saved.
    pub regen: Vec<f32>,
    /// Whether the player switched the sound of experience off.
    pub quiet: bool,
    /// Whether the player switched the permanent action bar off.
    pub no_bar: bool,
}

/// The entry of a slot, growing the list if needed.
pub fn at<T: Clone>(list: &mut Vec<T>, slot: usize, empty: T) -> Option<&mut T> {
    if slot >= MOST_NAMES {
        return None;
    }
    if list.len() <= slot {
        list.resize(slot + 1, empty);
    }
    list.get_mut(slot)
}

impl Values {
    /// The progress of a skill.
    #[must_use]
    pub fn skill(&self, slot: usize) -> Progress {
        self.skills.get(slot).copied().unwrap_or_default()
    }

    /// The level of a stat or effect that rewards gave.
    #[must_use]
    pub fn base(&self, slot: usize) -> i32 {
        self.base.get(slot).copied().unwrap_or(0)
    }

    /// The level of a stat or effect that counts.
    #[must_use]
    pub fn total(&self, slot: usize) -> i32 {
        self.total.get(slot).copied().unwrap_or(0)
    }

    /// Sets the progress of a skill.
    pub fn set_skill(&mut self, slot: usize, progress: Progress) {
        if let Some(entry) = at(&mut self.skills, slot, Progress::default()) {
            *entry = progress;
        }
    }

    /// Sets the base level of a stat or effect.
    pub fn set_base(&mut self, slot: usize, level: i32) {
        if let Some(entry) = at(&mut self.base, slot, 0) {
            *entry = level;
        }
    }

    /// Adds to the base level of a stat or effect.
    pub fn add_base(&mut self, slot: usize, levels: i32) {
        self.set_base(slot, self.base(slot).saturating_add(levels));
    }

    /// Whether there is anything to save.
    #[must_use]
    pub fn is_blank(&self) -> bool {
        !self.quiet
            && !self.no_bar
            && self.skills.iter().all(|p| *p == Progress::default())
            && self.base.iter().all(|b| *b == 0)
    }

    /// The content of the player's file.
    #[must_use]
    pub fn to_text(&self, slots: &Slots) -> String {
        let mut out = String::with_capacity(512);
        // Names of offline-mode and Bedrock players may have more than letters.
        let name: String = self.name.chars().filter(|c| !c.is_control() && !"\"\\".contains(*c)).collect();
        out.push_str(
            "# Skills of a player. SoulEco writes this file; edit it only while they are offline.\n",
        );
        let _ = writeln!(out, "version: {VERSION}\nname: \"{name}\"\nskills:");
        for (id, p) in slots.skills.all().iter().zip(&self.skills) {
            if *p != Progress::default() {
                let _ = writeln!(out, "  {id}: {{level: {}, xp: {}}}", p.level, p.xp);
            }
        }
        out.push_str("levels:\n");
        for (id, level) in slots.levels.all().iter().zip(&self.base) {
            if *level != 0 {
                let _ = writeln!(out, "  {id}: {level}");
            }
        }
        let _ = writeln!(out, "xp-sound: {}\naction-bar: {}", !self.quiet, !self.no_bar);
        // The last line tells a whole file from one that was cut off.
        out.push_str("end: true\n");
        out
    }

    /// Reads [`to_text`](Self::to_text) back. An error means the file is damaged.
    pub fn parse(text: &str, slots: &Slots) -> Result<Values, String> {
        let node = Node::parse(text)?;
        match node.get("version").as_i64() {
            Some(VERSION) => {}
            Some(other) => return Err(format!("the version {other} is unknown")),
            None => return Err("it has no version".to_owned()),
        }
        if !node.bool_or("end", false) {
            return Err("its end is missing".to_owned());
        }
        let mut values = Values {
            name: node.str_or("name", "").into(),
            quiet: !node.bool_or("xp-sound", true),
            no_bar: !node.bool_or("action-bar", true),
            ..Values::default()
        };
        for (id, entry) in node.get("skills").map() {
            let level = entry.get("level").as_i64().and_then(|l| u32::try_from(l).ok());
            let (Some(level), Some(xp)) = (level, entry.get("xp").as_f64()) else {
                return Err(format!("the skill `{id}` is not readable"));
            };
            let slot = slots.skills.slot(id).ok_or_else(|| format!("`{id}` is no name of a skill"))?;
            values.set_skill(slot, Progress { level: level.min(MOST_LEVELS), xp: xp.clamp(0.0, MOST_XP) });
        }
        for (id, level) in node.get("levels").map() {
            let level = level.as_i64().and_then(|l| i32::try_from(l).ok());
            let level = level.ok_or_else(|| format!("the level of `{id}` is not readable"))?;
            let slot = slots.levels.slot(id).ok_or_else(|| format!("`{id}` is no name"))?;
            values.set_base(slot, level);
        }
        Ok(values)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slots_are_stable() {
        let names = Names::default();
        assert_eq!((names.slot("a"), names.slot("b"), names.slot("a")), (Some(0), Some(1), Some(0)));
        assert_eq!((names.find("b"), names.find("c")), (Some(1), None));
        assert_eq!(names.slot("Not valid"), None);
    }

    #[test]
    fn files_round_trip() {
        let slots = Slots::default();
        let mining = slots.skills.slot("mining").unwrap();
        let old = slots.skills.slot("not_configured_any_more").unwrap();
        let (defense, speed) = (slots.levels.slot("defense").unwrap(), slots.levels.slot("speed").unwrap());
        let mut v = Values { name: "Te\"st\\er".into(), quiet: true, ..Values::default() };
        assert!(!v.is_blank() && Values::default().is_blank());
        v.set_skill(mining, Progress { level: 3, xp: 0.1 + 0.2 });
        v.set_skill(old, Progress { level: 7, xp: 1e15 });
        v.set_base(speed, -4);
        v.add_base(defense, 6);
        let text = v.to_text(&slots);
        let back = Values::parse(&text, &slots).unwrap();
        assert_eq!(&*back.name, "Tester");
        assert_eq!((back.skills.clone(), back.base.clone()), (v.skills.clone(), v.base.clone()));
        assert!(back.quiet && !back.no_bar);
        // Another server start gives other slots to the same names.
        let other = Slots::default();
        other.skills.slot("combat").unwrap();
        let moved = Values::parse(&text, &other).unwrap();
        assert_eq!(moved.skill(other.skills.find("mining").unwrap()), v.skill(mining));
        assert_eq!(moved.to_text(&other).lines().count(), text.lines().count());
    }

    #[test]
    fn damaged_files_are_errors() {
        let slots = Slots::default();
        let mut v = Values::default();
        v.set_skill(slots.skills.slot("mining").unwrap(), Progress { level: 3, xp: 4.0 });
        v.set_base(slots.levels.slot("defense").unwrap(), 3);
        let text = v.to_text(&slots);
        assert!(Values::parse(&text, &slots).is_ok());
        // Cut off anywhere before the last word it must never read as a smaller player.
        for end in 0..text.len() - "true\n".len() {
            let cut = text.get(..end).unwrap_or("");
            assert!(Values::parse(cut, &slots).is_err(), "{cut}");
        }
        for broken in [
            "",
            "version: 2\nend: true",
            "end: true",
            "version: 1\nskills: {a: 3}\nend: true",
            "version: 1\nlevels: {a: x}\nend: true",
            "version: 1\nlevels: {A b: 1}\nend: true",
        ] {
            assert!(Values::parse(broken, &slots).is_err(), "{broken}");
        }
    }
}
