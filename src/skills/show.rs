//! What players see and hear of their progress.
//!
//! A gain only changes numbers and asks for one task of the player, which shows everything that
//! came together until it runs: at once for the first gain, then four times a second at most. So
//! breaking a whole vein costs one action bar message.

use crate::core::i18n;
use std::sync::Arc;
use std::time::{Duration, Instant};

use soulshale_plugin::abi::game_mode;
use soulshale_plugin::bossbar::BossBar;
use soulshale_plugin::prelude::*;
use soulshale_plugin::scheduler::TaskId;

use crate::core::text;
use crate::core::util::{lock, nice};
use crate::engine::trigger::{Trigger, TriggerData, TriggerKind};
use crate::skills::Skills;
use crate::skills::config::{Bar, Config, Skill, shown};
use crate::skills::store::PlayerData;

/// Between two updates while a player keeps gaining.
const PAUSE: Duration = Duration::from_millis(250);
/// The same in ticks.
const PAUSE_TICKS: u64 = 5;
/// `%gained_xp%` adds up as long as the gains come closer than this.
const TOGETHER: Duration = Duration::from_secs(3);
/// So long the permanent action bar leaves a message about experience alone.
const READ: Duration = Duration::from_millis(1500);
/// So long it leaves an action bar message of somebody else alone.
const FOREIGN: Duration = Duration::from_secs(3);
/// Of more new levels at once only the last one is announced.
const ANNOUNCED: u32 = 5;

/// Experience of one skill that is not shown yet.
struct Gained {
    slot: usize,
    amount: f64,
    /// Whether effects may react to it.
    fires: bool,
}

/// New levels that are not announced yet.
struct Risen {
    slot: usize,
    from: u32,
    to: u32,
}

/// What is about to be shown to a player.
#[derive(Default)]
pub struct Show {
    /// Whether a task will come and show it.
    waiting: bool,
    gained: Vec<Gained>,
    risen: Vec<Risen>,
    /// When something was shown last.
    last: Option<Instant>,
    /// What was gained lately, by skill.
    sums: Vec<(usize, f64, Instant)>,
    bar: Option<BossBar>,
    bar_until: Option<Instant>,
    /// The timer of the permanent action bar.
    hud: Option<TaskId>,
    hud_last: (String, Option<Instant>),
    /// Set while a message of the permanent bar is on its way to the client.
    hud_sent: bool,
    /// When somebody else last showed something in the action bar.
    foreign: Option<Instant>,
}

impl Show {
    /// Ends what runs: the timer. The boss bar ends with it.
    pub fn stop(self) {
        if let Some(task) = self.hud {
            let _ = task.cancel();
        }
    }
}

/// How a gain is treated.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Loud {
    /// Whether the player sees the experience.
    pub shown: bool,
    /// Whether effects may react to it.
    pub fires: bool,
}

impl Skills {
    /// Gives experience as it is. New levels bring their rewards and are always announced.
    pub fn gain(self: &Arc<Self>, data: &Arc<PlayerData>, skill: &Skill, amount: f64, loud: Loud) {
        if amount.is_nan() || amount <= 0.0 {
            return;
        }
        let Some((from, to)) = data.gain(skill, amount) else {
            return;
        };
        if from == to && !loud.shown {
            return;
        }
        let delay = {
            let mut show = lock(&data.show);
            if loud.shown {
                match show.gained.iter_mut().find(|g| g.slot == skill.slot && g.fires == loud.fires) {
                    Some(g) => g.amount += amount,
                    None => show.gained.push(Gained { slot: skill.slot, amount, fires: loud.fires }),
                }
            }
            if from != to {
                match show.risen.last_mut().filter(|r| r.slot == skill.slot && r.to == from) {
                    Some(r) => r.to = to,
                    None => show.risen.push(Risen { slot: skill.slot, from, to }),
                }
            }
            // A new level does not wait.
            if show.waiting && from == to {
                return;
            }
            show.waiting = true;
            let busy = show.last.is_some_and(|at| at.elapsed() < PAUSE);
            if busy && from == to { PAUSE_TICKS } else { 0 }
        };
        let (skills, player) = (Arc::clone(self), data.uuid);
        let task = scheduler::run_on(Owner::of_entity(player), delay, move |ctx| {
            skills.show(ctx, player);
            Ok(())
        });
        if task.is_err() {
            lock(&data.show).waiting = false;
        }
    }

    /// Shows what came together. Runs on the player's owner.
    fn show(self: &Arc<Self>, ctx: &Ctx<'_>, player: Uuid) {
        let Some(data) = self.store.get(player) else {
            return;
        };
        let (gained, risen) = {
            let mut show = lock(&data.show);
            show.waiting = false;
            show.last = Some(Instant::now());
            (std::mem::take(&mut show.gained), std::mem::take(&mut show.risen))
        };
        let config = self.config();
        if !risen.is_empty() {
            // The rewards are in the numbers already; now they start to work.
            self.refresh(ctx, player);
            for r in &risen {
                if let Some(skill) = config.skill(r.slot) {
                    self.level_up(ctx, &data, &config, skill, r);
                }
            }
        }
        for g in gained.iter().filter(|g| g.fires) {
            if let Some(skill) = config.skill(g.slot) {
                self.fire(ctx, player, TriggerKind::GainSkillXp, skill, g.amount);
            }
        }
        if let Some(last) = gained.last()
            && let Some(skill) = config.skill(last.slot)
        {
            self.show_gain(&data, &config, skill, last.amount);
        }
    }

    fn fire(&self, ctx: &Ctx<'_>, player: Uuid, kind: TriggerKind, skill: &Skill, value: f64) {
        if self.engine.wants(player, kind.bit()).is_none() {
            return;
        }
        let Ok(at) = ctx.entity(player).location() else {
            return;
        };
        let mut data = TriggerData::new(kind, at.world, player).value(value);
        data.param = skill.name_id;
        self.engine.fire(ctx, data);
    }

    fn level_up(&self, ctx: &Ctx<'_>, data: &PlayerData, config: &Config, skill: &Skill, risen: &Risen) {
        let player = data.uuid;
        let world = ctx.entity(player).location().map(|l| l.world);
        for level in risen.from + 1..=risen.to {
            let value = f64::from(level);
            self.fire(ctx, player, TriggerKind::LevelUpSkill, skill, value);
            if let Ok(world) = world
                && !skill.level_up.is_empty()
            {
                let mut about = TriggerData::new(TriggerKind::LevelUpSkill, world, player).value(value);
                about.param = skill.name_id;
                let mut t = Trigger::new(&self.engine, ctx, about);
                for block in &skill.level_up {
                    if level % block.every.max(1) == 0 {
                        self.engine.run_blocks(&mut t, std::slice::from_ref(block), value);
                    }
                }
            }
        }
        let first = if risen.to - risen.from > ANNOUNCED { risen.to } else { risen.from + 1 };
        let online = Player::new(player);
        let language = i18n::of(player);
        for level in first..=risen.to {
            let lines = Config::unfold(language, skill, level, &config.settings.level_message);
            for line in &lines {
                let _ = online.send(shown(player, &config.about(language, &self.slots, skill, level, line)));
            }
        }
        if let Some(title) = &config.settings.level_title {
            let line = |t: &str| {
                shown(player, &config.about(language, &self.slots, skill, risen.to, &language.tr(t)))
            };
            let [fade_in, stay, fade_out] = title.times;
            let _ = online.title(&line(&title.title), &line(&title.subtitle), fade_in, stay, fade_out);
        }
        if let Some(sound) = &config.settings.level_sound {
            sound.play(online);
        }
    }

    /// The texts about experience: action bar, boss bar and sound.
    fn show_gain(self: &Arc<Self>, data: &Arc<PlayerData>, config: &Config, skill: &Skill, amount: f64) {
        let Some((now, quiet, no_bar)) = data.values(|v| (v.skill(skill.slot), v.quiet, v.no_bar)) else {
            return;
        };
        let settings = &config.settings;
        let online = Player::new(data.uuid);
        if settings.gain_message.is_some() || settings.gain_bar.is_some() {
            let gained = {
                let mut show = lock(&data.show);
                let at = Instant::now();
                show.sums.retain(|(_, _, last)| at.duration_since(*last) < TOGETHER);
                let known = show.sums.iter_mut().find(|(slot, ..)| *slot == skill.slot);
                if let Some((_, sum, last)) = known {
                    (*sum, *last) = (*sum + amount, at);
                    *sum
                } else {
                    show.sums.push((skill.slot, amount, at));
                    amount
                }
            };
            let progress = skill.curve.progress(now.level, now.xp);
            let language = i18n::of(data.uuid);
            let line = |template: &str| {
                let line = text::fill(&language.tr(template), |name| {
                    Some(match name {
                        "skill" if skill.is_known(now.level) => language.tr(&skill.name),
                        "skill" => self.lang.word(language, "learning-skill", &[]),
                        "current_xp" => nice(now.xp),
                        "required_xp" => self.required(skill, now.level),
                        "gained_xp" => nice(gained),
                        "percentage_progress" => nice(progress * 100.0),
                        _ => return None,
                    })
                });
                shown(data.uuid, &config.about(language, &self.slots, skill, now.level, &line))
            };
            if let Some(message) = settings.gain_message.as_ref().filter(|_| !no_bar) {
                let _ = online.action_bar(line(message));
            }
            if let Some(bar) = &settings.gain_bar {
                self.show_bar(data, bar, line(&bar.format), progress);
            }
        }
        if let Some(sound) = settings.gain_sound.as_ref().filter(|_| !quiet) {
            sound.play(online);
        }
    }

    #[allow(clippy::cast_possible_truncation, reason = "0 to 1")]
    fn show_bar(self: &Arc<Self>, data: &Arc<PlayerData>, bar: &Bar, name: Text, progress: f64) {
        let old = lock(&data.show).bar.take();
        let shown = match old {
            Some(mut old) => {
                let _ = old.set_name(name);
                let _ = old.set_progress(progress as f32);
                Ok(old)
            }
            None => BossBar::new(name, progress as f32, bar.color, bar.style)
                .and_then(|new| new.show(&[data.uuid]).map(|()| new)),
        };
        let Ok(shown) = shown else {
            return;
        };
        let hides = {
            let mut show = lock(&data.show);
            show.bar = Some(shown);
            let until = Instant::now() + Duration::from_millis(bar.ticks * 50);
            show.bar_until.replace(until).is_some()
        };
        if !hides {
            self.hide_bar(data.uuid, bar.ticks);
        }
    }

    /// Takes the boss bar away once nothing was gained for its time.
    fn hide_bar(self: &Arc<Self>, player: Uuid, ticks: u64) {
        let skills = Arc::clone(self);
        let _ = scheduler::run_on(Owner::of_entity(player), ticks, move |_| {
            let Some(data) = skills.store.get(player) else {
                return Ok(());
            };
            let mut show = lock(&data.show);
            let left = show.bar_until.and_then(|until| until.checked_duration_since(Instant::now()));
            if let Some(left) = left.filter(|l| l.as_millis() > 25) {
                drop(show);
                skills.hide_bar(player, u64::try_from(left.as_millis() / 50).unwrap_or(1).max(1));
            } else {
                show.bar_until = None;
                let bar = show.bar.take();
                drop(show);
                drop(bar);
            }
            Ok(())
        });
    }

    // The permanent action bar.

    /// Starts or stops the timer of a player's permanent action bar. Without one configured
    /// there is no timer.
    pub fn arm_hud(self: &Arc<Self>, data: &PlayerData) {
        let player = data.uuid;
        let wanted = self.config().settings.hud.is_some() && data.is_online();
        let old = {
            let mut show = lock(&data.show);
            if show.hud.is_some() == wanted { None } else { show.hud.take() }
        };
        if let Some(task) = old {
            let _ = task.cancel();
        }
        if wanted && lock(&data.show).hud.is_none() {
            let skills = Arc::clone(self);
            let task = scheduler::every(Owner::of_entity(player), 20, 20, move |ctx| {
                skills.show_hud(ctx, player);
                Ok(())
            });
            lock(&data.show).hud = task.ok();
        }
    }

    fn show_hud(&self, ctx: &Ctx<'_>, player: Uuid) {
        let config = self.config();
        let (Some(hud), Some(data)) = (&config.settings.hud, self.store.get(player)) else {
            return;
        };
        if data.values(|v| v.no_bar) != Some(false)
            || lock(&data.show).last.is_some_and(|at| at.elapsed() < READ)
            || lock(&data.show).foreign.is_some_and(|at| at.elapsed() < FOREIGN)
            || (hud.permission
                && !Player::new(player)
                    .has_permission("ecoskills.enable-persistent-action-bar")
                    .unwrap_or(false))
        {
            return;
        }
        let me = ctx.player(player);
        let mode = me.game_mode().unwrap_or(0);
        let world = ctx.entity(player).location().map(|l| l.world);
        if [game_mode::CREATIVE, game_mode::SPECTATOR].map(i64::from).contains(&mode)
            || world.is_ok_and(|w| hud.off.contains(w) || config.settings.off.contains(w))
        {
            return;
        }
        let line = text::fill(&hud.format, |name| match name {
            "health" => Some(me.health().unwrap_or(0.0).ceil().to_string()),
            "max_health" => Some(me.max_health().unwrap_or(0.0).ceil().to_string()),
            _ => self.answer(Some(player), name.strip_prefix("ecoskills_")?),
        });
        let line = text::external(Some(player), &line);
        {
            // The client shows a message for three seconds; the same one is sent every two.
            let mut show = lock(&data.show);
            let fresh = show.hud_last.1.is_some_and(|at| at.elapsed() < Duration::from_millis(1900));
            if fresh && show.hud_last.0 == line {
                return;
            }
            show.hud_last = (line.clone(), Some(Instant::now()));
            show.hud_sent = true;
        }
        let _ = Player::new(player).action_bar(text::colored(&line));
    }

    /// An action bar message is sent to a player, by anybody.
    pub fn heard_action_bar(&self, player: Uuid) {
        if self.config().settings.hud.is_none() {
            return;
        }
        let Some(data) = self.store.get(player) else {
            return;
        };
        let mut show = lock(&data.show);
        if !std::mem::take(&mut show.hud_sent) {
            show.foreign = Some(Instant::now());
        }
    }
}
