//! `/skills`, `/stats` and `/ecoskills`.

use std::collections::VecDeque;
use std::sync::{Arc, Mutex};

use soulshale_plugin::prelude::*;
use soulshale_plugin::{Concurrent, Invocation, Sender, SuggestRequest};

use crate::core::files;
use crate::core::text;
use crate::core::util::{id, lock, nice};
use crate::module::Setup;
use crate::plugin::SoulEco;
use crate::skills::Skills;
use crate::skills::config::Config;
use crate::skills::data::{Progress, Values};
use crate::skills::show::Loud;
use crate::skills::store::{State, add, recount, reset};

mod run;

type Cmd = Command<SoulEco, Concurrent>;

/// Lines on a page of `/skills top`.
const PAGE: usize = 10;

/// Registers the permissions that multiply experience and returns them, the best first.
pub fn multipliers(s: &mut Setup<'_>) -> Result<Vec<(String, f64)>> {
    let mut all: Vec<(String, f64)> =
        [("quadruple", 4.0), ("triple", 3.0), ("double", 2.0), ("50percent", 1.5)]
            .map(|(name, by)| (format!("ecoskills.xpmultiplier.{name}"), by))
            .to_vec();
    let node = files::load(s.dir, "skills/config.yml", s.notes);
    for percent in node.get("skills.xp-multiplier-permissions").list() {
        match percent.as_f64().filter(|p| (0.0..=1e6).contains(p)) {
            Some(p) => all.push((format!("ecoskills.xpmultiplier.{}", nice(p)), 1.0 + p / 100.0)),
            None => {
                s.notes.push("skills/config.yml: xp-multiplier-permissions may only have numbers".to_owned())
            }
        }
    }
    all.sort_by(|a, b| b.1.total_cmp(&a.1));
    all.dedup_by(|a, b| a.0 == b.0);
    for (node, _) in &all {
        s.load.permission(node, PermissionDefault::False)?;
    }
    Ok(all)
}

/// Registers the commands and their permissions.
pub fn register(load: &mut Load<SoulEco, Concurrent>, skills: &Arc<Skills>) -> Result<()> {
    for node in ["reload", "reset", "give", "set", "recount"] {
        load.permission(&format!("ecoskills.command.{node}"), PermissionDefault::Op)?;
    }
    for node in ["ecoskills", "skills", "stats", "top", "toggleactionbar", "togglexpgainsound"] {
        load.permission(&format!("ecoskills.command.{node}"), PermissionDefault::True)?;
    }
    load.permission("ecoskills.enable-persistent-action-bar", PermissionDefault::False)?;
    for name in ["skills", "skill"] {
        load.command(skills_command(skills, name))?;
    }
    for name in ["stats", "stat", "attributes"] {
        let s = Arc::clone(skills);
        load.command(Command::literal(name).requires("ecoskills.command.stats").executes(
            move |_, ctx, inv| {
                match inv.sender() {
                    Sender::Player(player) => s.open_stats(ctx, player)?,
                    _ => s.lang.reply(inv, "not-player", &[]),
                }
                Ok(1)
            },
        ))?;
    }
    load.command(admin_command(skills))
}

/// The start of ids that fit what was typed.
fn matching(request: &SuggestRequest<'_>, ids: impl IntoIterator<Item = String>) -> Vec<String> {
    let typed = request.remaining().to_ascii_lowercase();
    ids.into_iter().filter(|id| id.starts_with(&typed)).collect()
}

fn numbers() -> impl Iterator<Item = String> {
    (1..=5).map(|n| n.to_string())
}

fn skills_command(skills: &Arc<Skills>, name: &str) -> Cmd {
    let (open, one, names) = (Arc::clone(skills), Arc::clone(skills), Arc::clone(skills));
    shared(Command::literal(name).requires("ecoskills.command.skills"), skills)
        .then(
            Command::argument("skill", ArgType::Word)
                .suggests(move |_, _, r| Ok(matching(r, names.config().skills().map(|s| s.id.clone()))))
                .executes(move |_, ctx, inv| {
                    let Sender::Player(player) = inv.sender() else {
                        one.lang.reply(inv, "not-player", &[]);
                        return Ok(0);
                    };
                    let config = one.config();
                    let slot =
                        one.slots.skills.find(&inv.string("skill").unwrap_or_default().to_ascii_lowercase());
                    match slot.and_then(|s| config.skill(s)) {
                        Some(skill) => one.open_levels(ctx, player, skill.slot, None)?,
                        None => one.lang.reply(inv, "invalid-skill", &[]),
                    }
                    Ok(1)
                }),
        )
        .executes(move |_, ctx, inv| {
            match inv.sender() {
                Sender::Player(player) => open.open_skills(ctx, player)?,
                _ => open.lang.reply(inv, "not-player", &[]),
            }
            Ok(1)
        })
}

/// What `/skills` and `/ecoskills` both have: the leaderboard and the switches of a player.
fn shared(command: Cmd, skills: &Arc<Skills>) -> Cmd {
    let (first, second, third) = (Arc::clone(skills), Arc::clone(skills), Arc::clone(skills));
    let names = Arc::clone(skills);
    let top = Command::literal("top")
        .requires("ecoskills.command.top")
        .executes(move |_, _, inv| first.top(inv, None, None))
        .then(
            Command::argument("skill", ArgType::Word)
                .suggests(move |_, _, r| {
                    let ids: Vec<String> = names.config().skills().map(|s| s.id.clone()).collect();
                    Ok(matching(r, numbers().chain(ids)))
                })
                .executes(move |_, _, inv| second.top(inv, inv.string("skill"), None))
                .then(
                    Command::argument("page", ArgType::Integer { min: Some(1), max: None })
                        .executes(move |_, _, inv| third.top(inv, inv.string("skill"), inv.int("page"))),
                ),
        );
    let (bar, sound) = (Arc::clone(skills), Arc::clone(skills));
    command
        .then(top)
        .then(Command::literal("toggleactionbar").requires("ecoskills.command.toggleactionbar").executes(
            move |_, _, inv| {
                let settings = &bar.config().settings;
                if settings.hud.is_none() && settings.gain_message.is_none() {
                    bar.lang.reply(inv, "actionbar-disabled", &[]);
                    return Ok(0);
                }
                Ok(bar.toggle(inv, |v| &mut v.no_bar, ["disabled-actionbar", "enabled-actionbar"]))
            },
        ))
        .then(Command::literal("togglexpgainsound").requires("ecoskills.command.togglexpgainsound").executes(
            move |_, _, inv| {
                Ok(sound.toggle(inv, |v| &mut v.quiet, ["disabled-xp-gain-sound", "enabled-xp-gain-sound"]))
            },
        ))
}

fn player_argument(skills: &Arc<Skills>, what: Everyone) -> Cmd {
    let s = Arc::clone(skills);
    Command::argument("player", ArgType::PlayerProfiles).executes(move |_, _, inv| {
        s.each(inv.sender(), inv.entities("player"), what);
        Ok(1)
    })
}

/// `reset` and `recount`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Everyone {
    Reset,
    Recount,
}

fn admin_command(skills: &Arc<Skills>) -> Cmd {
    let help = Arc::clone(skills);
    let reload = Arc::clone(skills);
    let mut command = shared(Command::literal("ecoskills").requires("ecoskills.command.ecoskills"), skills)
        .executes(move |_, _, inv| {
            help.lang.reply(inv, "help", &[]);
            Ok(1)
        })
        .then(Command::literal("reload").requires("ecoskills.command.reload").executes(move |_, _, inv| {
            reload.lang.reply(inv, "use-souleco-reload", &[]);
            Ok(1)
        }));
    for (name, what) in [("reset", Everyone::Reset), ("recount", Everyone::Recount)] {
        let s = Arc::clone(skills);
        command = command.then(
            Command::literal(name)
                .requires(&format!("ecoskills.command.{name}"))
                .then(Command::literal("all").executes(move |_, _, inv| {
                    s.everyone(inv.sender(), what);
                    Ok(1)
                }))
                .then(player_argument(skills, what)),
        );
    }
    for gives in [true, false] {
        let (ids, plain, loud) = (Arc::clone(skills), Arc::clone(skills), Arc::clone(skills));
        let mut amount = Command::argument("amount", ArgType::Double { min: Some(0.0), max: Some(1e15) })
            .executes(move |_, _, inv| Ok(plain.amount(inv, gives, false)));
        if gives {
            amount =
                amount.then(Command::argument("notify", ArgType::Bool).executes(move |_, _, inv| {
                    Ok(loud.amount(inv, true, inv.bool("notify").unwrap_or(false)))
                }));
        }
        let name = if gives { "give" } else { "set" };
        let id = Command::argument("id", ArgType::Word)
            .suggests(move |_, _, r| {
                let config = ids.config();
                let all = config.skills().map(|s| &s.id).chain(config.levels().map(|l| &l.id));
                Ok(matching(r, all.chain(config.magics().map(|m| &m.id)).cloned()))
            })
            .then(amount);
        command = command.then(
            Command::literal(name)
                .requires(&format!("ecoskills.command.{name}"))
                .then(Command::argument("player", ArgType::PlayerProfiles).then(id)),
        );
    }
    command
}

/// Something `give` and `set` can change.
#[derive(Clone, Copy, Debug)]
pub(super) enum Thing {
    Skill(usize),
    Level(usize),
    Magic(usize),
}

/// Work of commands, done one after the other: `reset` and `give` in one tick must not swap.
#[derive(Default)]
pub struct Jobs(Mutex<(VecDeque<Job>, bool)>);

type Job = Box<dyn FnOnce(&Arc<Skills>) + Send>;

impl Skills {}
