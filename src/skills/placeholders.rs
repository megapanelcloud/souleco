//! `%ecoskills_...%`. Every answer comes from memory; for players who are not on the server, and
//! while a file is read, levels are 0.

use crate::core::i18n::{self, Language};
use std::sync::Arc;

use soulshale_plugin::{Result, Uuid};

use crate::core::util::{nice, roman};
use crate::skills::Skills;
use crate::skills::board::Rank;
use crate::skills::config::{Config, Levelled, Magic, Skill};
use crate::skills::data::Values;
use crate::skills::store::PlayerData;

/// Registers the namespace.
pub fn register(skills: &Arc<Skills>) -> Result<()> {
    let s = Arc::clone(skills);
    skills.engine.register_numbers("ecoskills", move |player, name| s.number(player, name));
    let s = Arc::clone(skills);
    skills.engine.register_placeholders("ecoskills", move |player, name| s.answer(player, name))
}

/// What a name with an ending is about.
enum About<'c> {
    Skill(&'c Skill),
    Level(&'c Levelled),
    Magic(&'c Magic),
}

/// The endings of names; the longer of two that fit comes first.
const ENDINGS: [&str; 12] = [
    "",
    "_numeral",
    "_name",
    "_description",
    "_base",
    "_bonus",
    "_current_xp",
    "_required_xp",
    "_percentage_progress",
    "_limit",
    "_leaderboard_rank",
    "_leaderboard_rank_display",
];

#[allow(clippy::cast_precision_loss, reason = "few skills")]
fn levels(config: &Config, values: &Values) -> (f64, f64) {
    let sum: f64 = config.skills().map(|s| f64::from(values.skill(s.slot).level)).sum();
    (sum, config.skills().count() as f64)
}

impl Skills {
    fn about<'c>(&self, config: &'c Config, id: &str) -> Option<About<'c>> {
        let skill = || self.slots.skills.find(id).and_then(|s| config.skill(s)).map(About::Skill);
        let level = || config.level_named(&self.slots, id).map(About::Level);
        let magic = || self.slots.magic.find(id).and_then(|s| config.magic(s)).map(About::Magic);
        skill().or_else(level).or_else(magic)
    }

    /// The numbers expressions use most: levels, base levels and magic. No text is made.
    fn number(&self, player: Uuid, name: &str) -> Option<f64> {
        let config = self.config();
        let data = self.store.get(player)?;
        let read = |f: &dyn Fn(&Values) -> f64| Some(data.values(f).unwrap_or(0.0));
        if let Some(about) = self.about(&config, name) {
            return match about {
                About::Skill(s) => read(&|v| f64::from(v.skill(s.slot).level)),
                About::Level(l) => read(&|v| f64::from(v.total(l.slot))),
                About::Magic(m) => Some(self.magic(&data, m).floor()),
            };
        }
        if let Some(id) = name.strip_suffix("_limit")
            && let Some(About::Magic(magic)) = self.about(&config, id)
        {
            return Some(self.magic_limit(player, magic).floor());
        }
        if let Some(id) = name.strip_suffix("_base")
            && let Some(About::Level(level)) = self.about(&config, id)
        {
            return read(&|v| f64::from(v.base(level.slot)));
        }
        match name {
            "total_skill_level" => read(&|v| levels(&config, v).0),
            "average_skill_level" => read(&|v| {
                let (sum, count) = levels(&config, v);
                if count > 0.0 { sum / count } else { 0.0 }
            }),
            _ => None,
        }
    }

    /// The answer to a name without `ecoskills_`.
    #[must_use]
    pub fn answer(&self, player: Option<Uuid>, name: &str) -> Option<String> {
        let config = self.config();
        let data = player.and_then(|p| self.store.get(p));
        for ending in ENDINGS {
            if let Some(id) = name.strip_suffix(ending)
                && let Some(about) = self.about(&config, id)
                && let Some(answer) = self.about_one(data.as_deref(), player, &about, ending)
            {
                return Some(answer);
            }
        }
        if let ("total_skill_level" | "average_skill_level", Some(player)) = (name, player) {
            return Some(nice(self.number(player, name).unwrap_or(0.0)));
        }
        if config.settings.board { self.about_board(&config, player, name) } else { None }
    }

    fn about_one(
        &self,
        data: Option<&PlayerData>,
        player: Option<Uuid>,
        about: &About<'_>,
        ending: &str,
    ) -> Option<String> {
        // Names need no player.
        let language = i18n::of_reader(player);
        let read = |f: &dyn Fn(&Values) -> f64| data.and_then(|d| d.values(f)).unwrap_or(0.0);
        #[allow(clippy::cast_possible_truncation, reason = "levels are small whole numbers")]
        let numeral = |level: f64| roman(level as i64);
        match about {
            About::Skill(skill) => {
                let level = || read(&|v| f64::from(v.skill(skill.slot).level));
                let now = || data.and_then(|d| d.values(|v| v.skill(skill.slot))).unwrap_or_default();
                Some(match ending {
                    "" => nice(level()),
                    "_numeral" => numeral(level()),
                    "_name" => language.tr(&skill.name),
                    "_description" => skill.description.at(language, level()),
                    "_current_xp" => nice(now().xp),
                    "_required_xp" => self.required(skill, now().level),
                    "_percentage_progress" => {
                        let now = now();
                        nice(skill.curve.progress(now.level, now.xp) * 100.0)
                    }
                    "_leaderboard_rank" | "_leaderboard_rank_display" => {
                        let rank = self.board.tops(self).of(player?, Some(skill.slot));
                        self.rank_text(language, rank, ending.ends_with("display"))
                    }
                    _ => return None,
                })
            }
            About::Level(levelled) => {
                let level = || read(&|v| f64::from(v.total(levelled.slot)));
                let base = || read(&|v| f64::from(v.base(levelled.slot)));
                Some(match ending {
                    "" => nice(level()),
                    "_numeral" => numeral(level()),
                    "_name" => language.tr(&levelled.name),
                    "_description" => levelled.description.at(language, level()),
                    "_base" if levelled.stat => nice(base()),
                    "_bonus" if levelled.stat => bonus(level() - base()),
                    // Only skills are ranked.
                    "_leaderboard_rank" => self.lang.word(language, "top.empty-position", &[]),
                    _ => return None,
                })
            }
            About::Magic(magic) => {
                let amount = || data.map_or(0.0, |d| self.magic(d, magic).floor());
                Some(match ending {
                    "" => nice(amount()),
                    "_numeral" => numeral(amount()),
                    "_name" => language.tr(&magic.name),
                    "_limit" => nice(player.map_or(0.0, |p| self.magic_limit(p, magic).floor())),
                    _ => return None,
                })
            }
        }
    }

    fn rank_text(&self, language: Language, rank: Option<usize>, display: bool) -> String {
        match rank {
            Some(rank) if display => format!("#{rank}"),
            Some(rank) => rank.to_string(),
            None => self.lang.word(language, "top.empty-position", &[]),
        }
    }

    /// `[<skill>_]leaderboard_...` and `top_[<skill>_]<n>_...`.
    fn about_board(&self, config: &Config, player: Option<Uuid>, name: &str) -> Option<String> {
        let skill_slot = |id: &str| self.slots.skills.find(id).filter(|s| config.skill(*s).is_some());
        // The skill is in front of `leaderboard`, or behind `top`.
        let (skill, rest) = if let Some(rest) = name.strip_prefix("top_") {
            match rest.split_once('_') {
                Some((n, _)) if n.parse::<usize>().is_ok() => (None, format!("top_{rest}")),
                _ => {
                    let (rest, field) = rest.rsplit_once('_')?;
                    let (id, n) = rest.rsplit_once('_')?;
                    (Some(skill_slot(id)?), format!("top_{n}_{field}"))
                }
            }
        } else if let Some(rest) = name.strip_prefix("leaderboard_") {
            (None, rest.to_owned())
        } else {
            let (id, rest) = name.split_once("_leaderboard_")?;
            (Some(skill_slot(id)?), rest.to_owned())
        };
        let tops = self.board.tops(self);
        match rest.as_str() {
            "rank" | "rank_display" => {
                let language = i18n::of_reader(player);
                Some(self.rank_text(language, tops.of(player?, skill), rest.ends_with("display")))
            }
            "tracked" => Some(tops.list(skill).len().to_string()),
            _ => {
                let (n, field) = rest.strip_prefix("top_")?.split_once('_')?;
                let place = n.parse::<usize>().ok()?.checked_sub(1)?;
                let show: fn(&Rank) -> String = match field {
                    "name" => |r| r.name.to_string(),
                    "value" | "level" | "amount" => |r| r.level.to_string(),
                    _ => return None,
                };
                let found = tops.list(skill).get(place).map(show);
                let none = || self.lang.word(i18n::of_reader(player), "top.empty-position", &[]);
                Some(found.unwrap_or_else(none))
            }
        }
    }
}

/// What items add to a stat: `+5`, `-3`, nothing for none.
fn bonus(by: f64) -> String {
    if by > 0.0 {
        format!("+{}", nice(by))
    } else if by < 0.0 {
        nice(by)
    } else {
        String::new()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bonuses() {
        assert_eq!([5.0, -3.0, 0.0].map(bonus), ["+5", "-3", ""]);
    }
}
