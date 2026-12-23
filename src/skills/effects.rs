//! The effects and conditions about skills, stats and magic, for the configuration of every
//! module.

use std::sync::Arc;

use soulshale_plugin::Uuid;
use soulshale_plugin::abi::game_mode;

use crate::core::expr::Num;
use crate::engine::compile::{Args, Built};
use crate::engine::conditions::when;
use crate::engine::effects::run;
use crate::engine::holder::{Active, Check, Holder, Passive, PassiveEntry};
use crate::engine::trigger::{Slot, Trigger, TriggerKind};
use crate::skills::Skills;
use crate::skills::config::{Config, GAIN, Magic};
use crate::skills::data::Values;
use crate::skills::show::Loud;
use crate::skills::store::PlayerData;

/// Registers all of them.
pub fn register(skills: &Arc<Skills>) {
    experience(skills);
    stats(skills);
    magic(skills);
    conditions(skills);
}

/// The id of a skill, stat or magic type in an argument.
fn named(args: &mut Args<'_, '_>, key: &'static str) -> Option<String> {
    Some(args.need_text(key)?.trim().to_ascii_lowercase())
}

impl Skills {
    /// Gives experience as playing does: not to players who are idle, in creative mode or in a
    /// world that is switched off, and multiplied by permissions and effects.
    fn gain_by_playing(self: &Arc<Self>, t: &Trigger<'_>, skill: &str, amount: f64) -> bool {
        let player = t.data.player;
        let config = self.config();
        let skill = self.slots.skills.find(skill).and_then(|slot| config.skill(slot));
        let (Some(skill), Some(data)) = (skill, self.store.get(player)) else {
            return false;
        };
        if amount.is_nan() || amount <= 0.0 || config.settings.off.contains(t.data.world) {
            return false;
        }
        let me = t.player();
        let mode = me.game_mode().unwrap_or(0);
        if mode == i64::from(game_mode::CREATIVE) || mode == i64::from(game_mode::SPECTATOR) {
            return false;
        }
        if config.settings.idle.is_some_and(|most| me.idle_millis().unwrap_or(0) >= most) {
            return false;
        }
        let effects = self.engine.multiplier(t.ctx, player, Passive::SkillXp, skill.name_id);
        // Experience given because experience was gained must not go round in circles.
        let fires = t.data.kind != TriggerKind::GainSkillXp;
        self.gain(&data, skill, amount * self.multiplier(&data) * effects, Loud { shown: true, fires });
        true
    }
}

fn experience(skills: &Arc<Skills>) {
    let engine = &skills.engine;
    // An entry of `xp-gain-methods`.
    let s = Arc::clone(skills);
    engine.register_effect(GAIN, move |args| {
        let skill = named(args, "skill")?;
        let multiplier = args.num("multiplier", 1.0);
        let value = args.has("value").then(|| args.num("value", 0.0));
        let s = Arc::clone(&s);
        run(move |t| {
            let amount = value.as_ref().map_or(t.data.value, |v| v.eval(t)) * multiplier.eval(t);
            Ok(s.gain_by_playing(t, &skill, amount))
        })
    });
    let s = Arc::clone(skills);
    engine.register_effect("give_skill_xp_naturally", move |args| {
        let (skill, amount) = (named(args, "skill")?, args.need_num("amount")?);
        let s = Arc::clone(&s);
        run(move |t| Ok(s.gain_by_playing(t, &skill, amount.eval(t))))
    });
    let s = Arc::clone(skills);
    engine.register_effect("give_skill_xp", move |args| {
        let (skill, amount) = (named(args, "skill")?, args.need_num("amount")?);
        let s = Arc::clone(&s);
        run(move |t| {
            let config = s.config();
            let skill = s.slots.skills.find(&skill).and_then(|slot| config.skill(slot));
            let (Some(skill), Some(data)) = (skill, s.store.get(t.data.player)) else {
                return Ok(false);
            };
            s.gain(&data, skill, amount.eval(t), Loud { shown: false, fires: false });
            Ok(true)
        })
    });
    engine.register_effect("skill_xp_multiplier", |args| several(args, Passive::SkillXp, "skills"));
    // The hit is a critical one; the chance is the `chance` every effect has.
    engine.register_effect("make_skill_crit", |args| {
        let multiplier = args.need_num("multiplier")?;
        run(move |t| {
            t.out.amount *= multiplier.eval(t);
            Ok(true)
        })
    });
}

/// A multiplier for the names in a list, for all without one.
fn several(args: &mut Args<'_, '_>, kind: Passive, key: &'static str) -> Option<Built> {
    let multiplier = args.need_num("multiplier")?;
    let names = args.node(key).strings();
    if names.is_empty() {
        return Some(Built::Passive(kind, 0, multiplier));
    }
    let engine = args.compiler.engine;
    let one = |n: &String| (kind, engine.intern(&n.trim().to_ascii_lowercase()), multiplier.clone());
    Some(Built::Passives(names.iter().map(one).collect()))
}

fn stats(skills: &Arc<Skills>) {
    let engine = &skills.engine;
    for (id, kind, key) in
        [("add_stat", Passive::AddStat, "amount"), ("multiply_stat", Passive::MultiplyStat, "multiplier")]
    {
        engine.register_effect(id, move |args| {
            let stat = args.compiler.engine.intern(&named(args, "stat")?);
            Some(Built::Passive(kind, stat, args.need_num(key)?))
        });
    }
    engine.register_effect("multiply_all_stats", |args| {
        Some(Built::Passive(Passive::MultiplyAllStats, 0, args.need_num("multiplier")?))
    });
    for (id, kind, key) in [
        ("add_stat_temporarily", Passive::AddStat, "amount"),
        ("multiply_stat_temporarily", Passive::MultiplyStat, "multiplier"),
    ] {
        engine.register_effect(id, move |args| {
            let stat = args.compiler.engine.intern(&named(args, "stat")?);
            let (amount, duration) = (args.need_num(key)?, args.need_num("duration")?);
            // The amount is found when it starts and handed on as the level of the holder.
            let holder = Arc::new(Holder {
                uid: Holder::next_uid(),
                id: "stat for a time".into(),
                blocks: Box::default(),
                passives: vec![PassiveEntry {
                    kind,
                    param: stat,
                    value: Num::parse("%level%").ok()?,
                    conditions: Box::default(),
                }]
                .into(),
                attributes: Box::default(),
                auras: Box::default(),
                conditions: Box::default(),
            });
            run(move |t| {
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "clamped")]
                let ticks = duration.eval(t).clamp(1.0, 1e7) as u64;
                let active = Active { holder: Arc::clone(&holder), level: amount.eval(t), slot: Slot::None };
                t.engine.give_temporary(t.ctx, t.data.player, active, ticks);
                Ok(true)
            })
        });
    }
}

/// Finds a magic type and the player for an effect or condition.
fn with_magic<R>(
    skills: &Skills,
    player: Uuid,
    name: &str,
    f: impl FnOnce(&Config, &PlayerData, &Magic) -> R,
) -> Option<R> {
    let config = skills.config();
    let magic = config.magic(skills.slots.magic.find(name)?)?;
    Some(f(&config, &*skills.store.get(player)?, magic))
}

fn magic(skills: &Arc<Skills>) {
    let engine = &skills.engine;
    for (id, key, change) in [
        ("give_magic", "amount", (|have, by| have + by) as fn(f64, f64) -> f64),
        ("multiply_magic", "multiplier", |have, by| have * by),
    ] {
        let s = Arc::clone(skills);
        engine.register_effect(id, move |args| {
            let (name, by) = (named(args, "type")?, args.need_num(key)?);
            let s = Arc::clone(&s);
            run(move |t| {
                let by = by.eval(t);
                let done = with_magic(&s, t.data.player, &name, |config, data, magic| {
                    s.change_magic(config, data, magic, |have| Some(change(have, by)))
                });
                Ok(done.unwrap_or(false))
            })
        });
    }
    engine.register_effect("magic_regen_multiplier", |args| several(args, Passive::MagicRegen, "types"));
}

type Compare = fn(f64, f64) -> bool;

/// A condition that compares a number of the player with an argument.
fn compare(
    skills: &Arc<Skills>,
    id: &str,
    keys: [&'static str; 2],
    compare: Compare,
    get: fn(&Skills, Uuid, &str) -> Option<f64>,
) {
    let s = Arc::clone(skills);
    skills.engine.register_condition(id, move |args| -> Option<Box<dyn Check>> {
        let (name, limit) = (named(args, keys[0])?, args.need_num(keys[1])?);
        let s = Arc::clone(&s);
        when(1, move |t| compare(get(&s, t.data.player, &name).unwrap_or(0.0), limit.eval(t)))
    });
}

fn number(skills: &Skills, player: Uuid, f: impl FnOnce(&Values) -> f64) -> Option<f64> {
    skills.store.get(player)?.values(f)
}

#[allow(clippy::float_cmp, reason = "levels are whole numbers")]
fn conditions(skills: &Arc<Skills>) {
    let level = |s: &Skills, player: Uuid, name: &str| {
        let slot = s.slots.skills.find(name)?;
        number(s, player, |v| f64::from(v.skill(slot).level))
    };
    compare(skills, "has_skill_level", ["skill", "level"], |a, b| a >= b, level);
    let stat = |s: &Skills, player: Uuid, name: &str| {
        let slot = s.slots.levels.find(name)?;
        number(s, player, |v| f64::from(v.total(slot)))
    };
    let kinds: [(&str, Compare); 3] =
        [("stat_above", |a, b| a >= b), ("stat_below", |a, b| a < b), ("stat_equals", |a, b| a == b)];
    for (id, how) in kinds {
        compare(skills, id, ["stat", "level"], how, stat);
    }
    let amount = |s: &Skills, player: Uuid, name: &str| {
        with_magic(s, player, name, |_, data, magic| s.magic(data, magic))
    };
    compare(skills, "above_magic", ["type", "amount"], |a, b| a >= b, amount);
    compare(skills, "below_magic", ["type", "amount"], |a, b| a <= b, amount);
}
