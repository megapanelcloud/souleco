//! The functions for skills, stats, effects and magic.

use std::fmt::Write as _;
use std::sync::Arc;

use soulshale_plugin::calls::Data;
use soulshale_plugin::prelude::*;
use soulshale_plugin::{OfflinePlayer, data};

use crate::core::i18n::Language;
use crate::core::text;
use crate::core::util::uuid_text;
use crate::skills::Skills;
use crate::skills::commands::{Everyone, Thing};
use crate::skills::config::Config;
use crate::skills::data::{Slots, Values};
use crate::tools::gate::Gate;
use crate::tools::table::{Id, PAGE, cut};
use crate::tools::{Done, Job, No, Pending, Request, Start, as_uuid, count};

/// The most entries of each kind a player's answer holds.
const EACH: usize = PAGE as usize;

fn name(translatable: &str) -> String {
    cut(&text::plain(&Language::English.tr(translatable)), 64)
}

fn listed(id: &str, title: &str, kind: &str, max_level: Option<u32>) -> Data {
    data!({ "id": id, "name": name(title), "kind": kind, "max_level": max_level })
}

/// Everything `/ecoskills give` can name.
fn everything(config: &Config) -> Vec<Data> {
    let skills = config.skills().map(|s| listed(&s.id, &s.name, "skill", Some(s.curve.most())));
    let levels = config.levels().map(|l| {
        let kind = if l.stat { "stat" } else { "effect" };
        listed(&l.id, &l.name, kind, None)
    });
    let magics = config.magics().map(|m| listed(&m.id, &m.name, "magic", None));
    skills.chain(levels).chain(magics).collect()
}

pub(crate) fn now(skills: Option<&Arc<Skills>>, request: &Request<'_>) -> Done {
    let skills = skills.ok_or_else(|| No::not_found("module"))?;
    let all = everything(&skills.config());
    let shown = all.get(request.page(all.len())?).unwrap_or_default();
    Ok(data!({ "skills": shown.to_vec(), "total": count(all.len()) }))
}

pub(crate) fn later(skills: Option<&Arc<Skills>>, gate: &Arc<Gate>, request: &Request<'_>) -> Start {
    let skills = skills.ok_or_else(|| No::not_found("module"))?;
    match request.tool.id {
        Id::SkillsPlayer => player_skills(skills, request),
        Id::SkillsTop => top(skills, request),
        Id::ProgressGive => progress(skills, gate, request, true),
        Id::ProgressSet => progress(skills, gate, request, false),
        Id::ProgressReset => reset(skills, gate, request),
        _ => Err(No::not_found("function")),
    }
}

/// A player who is here or was here before, by name or UUID. Reads files.
fn known(skills: &Skills, typed: &str) -> std::result::Result<(Uuid, String), No> {
    let found = match as_uuid(typed) {
        Some(player) => Some((player, Skills::name_of(player))),
        None => match Player::find(typed) {
            Ok(player) => player.name().ok().map(|name| (player.uuid(), name)),
            Err(_) => OfflinePlayer::find(typed).ok().map(|(player, name)| (player.uuid, name)),
        },
    };
    let found = found.filter(|(player, _)| skills.is_known(*player));
    found.ok_or_else(|| No::not_found("player"))
}

fn saved(skills: &Skills, player: Uuid) -> std::result::Result<Values, No> {
    skills.snapshot(player).map_err(|_| unreadable())
}

fn unreadable() -> No {
    No::refused("failed", "The file of this player cannot be read.")
}

/// Runs `work` away from the tick and answers with what comes of it.
fn away(work: impl FnOnce() -> Done + Send + 'static) -> Job {
    Box::new(move |pending: Pending| {
        // Without a thread the answer is dropped, and the caller learns that it is unclear.
        let _ = scheduler::run_async(move || pending.finish(work()));
    })
}

/// The saved numbers of a player as fields.
fn numbers(config: &Config, values: &Values) -> (Vec<Data>, Vec<Data>) {
    let skills = config.skills().take(EACH).map(|skill| {
        let progress = values.skill(skill.slot);
        data!({
            "id": skill.id.as_str(),
            "level": progress.level,
            "xp": (progress.xp * 100.0).round() / 100.0,
            "max_level": skill.curve.most(),
        })
    });
    let levels = config.levels().take(EACH).map(|levelled| {
        data!({
            "id": levelled.id.as_str(),
            "level": values.base(levelled.slot),
        })
    });
    (skills.collect(), levels.collect())
}

fn player_skills(skills: &Arc<Skills>, request: &Request<'_>) -> Start {
    let (skills, typed) = (Arc::clone(skills), request.text("player")?);
    Ok(away(move || {
        let (player, name) = known(&skills, &typed)?;
        let values = saved(&skills, player)?;
        let (levels, stats) = numbers(&skills.config(), &values);
        Ok(data!({
            "player": name,
            "uuid": uuid_text(player),
            "skills": levels,
            "stats_and_effects": stats,
        }))
    }))
}

fn top(skills: &Arc<Skills>, request: &Request<'_>) -> Start {
    let config = skills.config();
    let slot = match request.optional_text("skill")? {
        Some(id) => {
            let slot = skills.slots.skills.find(&id.to_ascii_lowercase());
            let slot = slot.filter(|s| config.skill(*s).is_some());
            Some(slot.ok_or_else(|| No::not_found("skill"))?)
        }
        None => None,
    };
    if !config.settings.board {
        return Err(No::refused("off", "The leaderboard is switched off."));
    }
    let (from, limit) = (request.whole("from")?, request.whole("limit")?);
    let skills = Arc::clone(skills);
    Ok(away(move || {
        let tops = skills.board.now(&skills);
        let all = tops.list(slot);
        let range = crate::tools::table::page(all.len(), from, limit);
        let first = range.start;
        let ranks: Vec<Data> = all
            .get(range)
            .unwrap_or_default()
            .iter()
            .zip(first + 1..)
            .map(|(rank, place)| {
                data!({ "rank": count(place), "player": cut(&rank.name, 32), "level": rank.level })
            })
            .collect();
        Ok(data!({ "top": ranks, "total": count(all.len()) }))
    }))
}

/// What a thing was before, for the owner of the server; `None` for magic, which is not saved.
fn was(values: &Values, thing: Thing, id: &str) -> Option<String> {
    match thing {
        Thing::Skill(slot) => {
            let progress = values.skill(slot);
            Some(format!("{id} level {} xp {}", progress.level, progress.xp))
        }
        Thing::Level(slot) => Some(format!("{id} level {}", values.base(slot))),
        Thing::Magic(_) => None,
    }
}

/// Everything `reset` deletes, in one line.
fn all_of(values: &Values, slots: &Slots) -> String {
    let mut line = String::from("skills");
    for (id, p) in slots.skills.all().iter().zip(&values.skills) {
        if p.level > 0 || p.xp > 0.0 {
            let _ = write!(line, " {id}={}:{}", p.level, p.xp);
        }
    }
    line.push_str(" levels");
    for (id, level) in slots.levels.all().iter().zip(&values.base) {
        if *level != 0 {
            let _ = write!(line, " {id}={level}");
        }
    }
    line
}

/// Queues a change behind those of the commands, so that they keep their order, and keeps it
/// out of a plugin that stops.
fn change(
    skills: &Arc<Skills>,
    gate: &Arc<Gate>,
    typed: String,
    make: impl FnOnce(&Arc<Skills>, Uuid, &str) -> std::result::Result<(Data, Option<String>), No>
    + Send
    + 'static,
) -> Job {
    let (skills, gate) = (Arc::clone(skills), Arc::clone(gate));
    Box::new(move |pending: Pending| {
        // Without a thread the answer is dropped, and the caller learns that it is unclear.
        let _ = skills.in_order(move |skills| {
            let Some(_pass) = gate.enter() else {
                let no = No::refused("stopping", "SoulEco is stopping.");
                return pending.finish(Err(no));
            };
            let made = known(skills, &typed).and_then(|(player, name)| {
                let (answer, before) = make(skills, player, &name)?;
                Ok((answer, before.map(|before| (player, before))))
            });
            match made {
                Ok((answer, before)) => pending.changed(answer, before),
                Err(no) => pending.finish(Err(no)),
            }
        });
    })
}

fn progress(skills: &Arc<Skills>, gate: &Arc<Gate>, request: &Request<'_>, gives: bool) -> Start {
    let id = request.text("id")?.to_ascii_lowercase();
    let amount = request.number("amount")?.unwrap_or(0.0);
    let typed = request.text("player")?;
    let config = skills.config();
    let (thing, _) =
        skills.thing(&config, &id).ok_or_else(|| No::not_found("skill, stat, effect or magic type"))?;
    Ok(change(skills, gate, typed, move |skills, player, name| {
        let online = skills.store.get(player).is_some_and(|d| d.is_online());
        if matches!(thing, Thing::Magic(_)) && !online {
            return Err(No::refused("offline", "Magic needs the player online."));
        }
        let before = was(&saved(skills, player)?, thing, &id);
        let done =
            if gives { skills.give(player, thing, amount, false) } else { skills.set(player, thing, amount) };
        let done = done.map_err(|why| No::refused("failed", why))?;
        let answer = data!({
            "player": name,
            "uuid": uuid_text(player),
            "id": id,
            "amount": done,
        });
        Ok((answer, before))
    }))
}

fn reset(skills: &Arc<Skills>, gate: &Arc<Gate>, request: &Request<'_>) -> Start {
    let typed = request.text("player")?;
    Ok(change(skills, gate, typed, |skills, player, name| {
        let before = all_of(&saved(skills, player)?, &skills.slots);
        let done = skills.again(player, Everyone::Reset);
        done.map_err(|why| No::refused("failed", why))?;
        skills.board.forget();
        let answer = data!({ "player": name, "uuid": uuid_text(player), "reset": true });
        Ok((answer, Some(before)))
    }))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skills::data::Progress;

    #[test]
    fn what_was_before_fits_into_one_line() {
        let slots = Slots::default();
        let mining = slots.skills.slot("mining").unwrap();
        let defense = slots.levels.slot("defense").unwrap();
        let mut values = Values::default();
        values.set_skill(mining, Progress { level: 3, xp: 5.5 });
        values.set_base(defense, 4);
        assert_eq!(all_of(&values, &slots), "skills mining=3:5.5 levels defense=4");
        assert_eq!(was(&values, Thing::Skill(mining), "mining").unwrap(), "mining level 3 xp 5.5");
        assert_eq!(was(&values, Thing::Level(defense), "defense").unwrap(), "defense level 4");
        assert!(was(&values, Thing::Magic(0), "mana").is_none());
    }
}
