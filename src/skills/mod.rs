//! Skills: players gain experience by what they do; levels raise stats and effects.
//!
//! * Every way to gain experience is a block of one holder all players have, so it uses the
//!   filters of the engine and only the events the configuration needs.
//! * Stats and effects are holders with the level a player has in them. Items can raise stats:
//!   the levels that count are found each time something about a player changes, not on a timer.
//! * [`store`] keeps players in memory while they are online and writes their files.

mod board;
mod commands;
mod config;
mod curve;
mod data;
mod effects;
mod magic;
mod menus;
mod placeholders;
mod show;
mod store;
pub(crate) mod tools;

use soulshale_plugin::abi::network::packet_state;
use soulshale_plugin::network;
use std::sync::{Arc, OnceLock, RwLock, Weak};
use std::time::{Duration, Instant};

use soulshale_plugin::prelude::*;

use crate::core::lang::Lang;
use crate::core::util::{lock, nice, read, write};
use crate::engine::holder::{Active, ActiveSet, Holder, Passive};
use crate::engine::trigger::Slot;
use crate::engine::{Engine, Query, Source};
use crate::module::{Module, Reload, Setup};
use crate::skills::board::Board;
use crate::skills::config::{Config, Skill};
use crate::skills::data::{Slots, at};
use crate::skills::store::{Allowed, PlayerData, Store};

/// How long the answer of the permissions counts.
const ASK_AGAIN: Duration = Duration::from_secs(10);

/// The module.
pub struct Skills {
    /// Itself, for work that goes on in the background.
    me: Weak<Skills>,
    jobs: commands::Jobs,
    engine: Arc<Engine>,
    slots: Slots,
    config: RwLock<Arc<Config>>,
    lang: Lang,
    store: Store,
    board: Board,
    /// Permissions that multiply experience, the best first.
    multipliers: Vec<(String, f64)>,
    /// The number of [`Given`] in the engine.
    source: OnceLock<usize>,
}

/// Gives players the ways to gain experience, their stats and their effects.
struct Given(Arc<Skills>);

impl Source for Given {
    fn other(&self, q: &Query<'_>, out: &mut Vec<Active>) {
        let config = self.0.config();
        if let Some(gains) = &config.gains
            && !is_off(&config, q)
        {
            out.push(Active { holder: Arc::clone(gains), level: 1.0, slot: Slot::None });
        }
    }

    fn derived(&self, q: &Query<'_>, others: &ActiveSet, out: &mut Vec<Active>) {
        let config = self.0.config();
        if let Some(data) = self.0.store.get(q.player) {
            self.0.levels_of(q, &config, &data, others, out);
        }
    }
}

fn is_off(config: &Config, q: &Query<'_>) -> bool {
    q.ctx.entity(q.player).location().is_ok_and(|l| config.settings.off.contains(l.world))
}

/// A level of a stat with everything that changes it.
#[allow(clippy::cast_possible_truncation, reason = "saturates")]
fn total(base: i32, added: f64, multiplied: f64) -> i32 {
    ((f64::from(base) + added) * multiplied) as i32
}

impl Skills {
    /// The configuration.
    #[must_use]
    pub fn config(&self) -> Arc<Config> {
        Arc::clone(&read(&self.config))
    }

    /// Finds the levels of stats and effects that count, and gives their holders.
    fn levels_of(
        &self,
        q: &Query<'_>,
        config: &Config,
        data: &PlayerData,
        others: &ActiveSet,
        out: &mut Vec<Active>,
    ) {
        let Some(base) = data.values(|v| v.base.clone()) else {
            return;
        };
        let sum = |kind, name, product| q.engine.passive_in(q, others, kind, name, product);
        let all = sum(Passive::MultiplyAllStats, 0, true);
        let mut totals = base;
        for stat in config.levels().filter(|l| l.stat) {
            let added = sum(Passive::AddStat, stat.name_id, false);
            let multiplied = sum(Passive::MultiplyStat, stat.name_id, true) * all;
            if let Some(level) = at(&mut totals, stat.slot, 0) {
                *level = total(*level, added, multiplied);
            }
        }
        let first = out.len();
        if !is_off(config, q) {
            for levelled in config.levels().filter(|l| !l.holder.is_empty()) {
                let level = totals.get(levelled.slot).copied().unwrap_or(0);
                if level != 0 {
                    let holder = Arc::clone(&levelled.holder);
                    out.push(Active { holder, level: f64::from(level), slot: Slot::None });
                }
            }
        }
        // A stat can make magic come back faster, too.
        let own = |name: u32| {
            let given = out.get(first..).unwrap_or_default();
            given.iter().fold(1.0, |product, active| {
                let mine = active.holder.passives.iter();
                let mine =
                    mine.filter(|p| p.kind == Passive::MagicRegen && (p.param == name || p.param == 0));
                mine.fold(product, |product, p| product * p.value.at_level(active.level))
            })
        };
        let regen: Vec<(usize, f64)> = config
            .magics()
            .map(|m| (m.slot, sum(Passive::MagicRegen, m.name_id, true) * own(m.name_id)))
            .collect();
        {
            let mut kept = lock(&data.kept);
            kept.values.total = totals;
            for (slot, multiplier) in regen {
                magic::set_regen(&mut kept.values, slot, multiplier);
            }
        }
        self.start_magic(data, config);
    }

    /// Lets new levels work. Runs on the player's owner.
    fn refresh(&self, ctx: &Ctx<'_>, player: Uuid) {
        if let Some(source) = self.source.get() {
            self.engine.refresh(ctx, player, *source);
        }
    }

    /// [`refresh`](Self::refresh) from any thread.
    fn refresh_soon(self: &Arc<Self>, player: Uuid) {
        let skills = Arc::clone(self);
        let _ = scheduler::run_on(Owner::of_entity(player), 0, move |ctx| {
            skills.refresh(ctx, player);
            if let Some(data) = skills.store.get(player) {
                skills.arm_hud(&data);
            }
            Ok(())
        });
    }

    /// By how much the permissions of a player multiply experience.
    fn multiplier(&self, data: &PlayerData) -> f64 {
        let known = *lock(&data.allowed);
        if let Some(known) = known.filter(|k| k.at.elapsed() < ASK_AGAIN) {
            return known.multiplier;
        }
        let player = Player::new(data.uuid);
        let has = |node: &str| player.has_permission(node).unwrap_or(false);
        let multiplier = self.multipliers.iter().find(|(node, _)| has(node)).map_or(1.0, |(_, m)| *m);
        *lock(&data.allowed) = Some(Allowed { multiplier, at: Instant::now() });
        multiplier
    }

    /// The cost of the next level as a text.
    fn required(&self, skill: &Skill, level: u32) -> String {
        skill.curve.next(level).map_or_else(|| self.lang.raw("infinity", &[]), nice)
    }
}

/// Starts the module.
pub fn start(s: &mut Setup<'_>) -> Result<Arc<dyn Module>> {
    let folder = s.dir.join("data").join("skills");
    let multipliers = commands::multipliers(s)?;
    let skills = Arc::new_cyclic(|me| Skills {
        me: Weak::clone(me),
        jobs: commands::Jobs::default(),
        engine: Arc::clone(s.engine),
        slots: Slots::default(),
        config: RwLock::default(),
        lang: Lang::default(),
        board: Board::new(folder.join("ranking.txt")),
        store: Store::new(folder),
        multipliers,
        source: OnceLock::new(),
    });
    let source = s.engine.register_source(Arc::new(Given(Arc::clone(&skills))));
    let _ = skills.source.set(source);
    s.engine.register_purse(Arc::new(magic::Costs(Arc::clone(&skills))));
    effects::register(&skills);
    placeholders::register(&skills)?;
    listen_action_bar(&skills)?;
    commands::register(s.load, &skills)?;
    let (joins, leaves) = (Arc::clone(&skills), Arc::clone(&skills));
    // Before the engine looks for the holders of the player.
    s.load.on::<event::PlayerJoin>().priority(Priority::LOWEST).handle(move |_, _, e| {
        let name = Player::new(e.player()).name().unwrap_or_default();
        joins.join(e.player(), &name);
        Ok(())
    })?;
    s.load.on::<event::PlayerLeave>().priority(Priority::HIGHEST).handle(move |_, _, e| {
        leaves.leave(e.player());
        Ok(())
    })?;
    s.offers.skills = Some(Arc::clone(&skills));
    Ok(Arc::new(Running(skills)))
}

/// Notes every action bar message sent to a player, so that the permanent one can step back.
fn listen_action_bar(skills: &Arc<Skills>) -> Result<()> {
    let id = network::packet_id(packet_state::PLAY, true, "minecraft:set_action_bar_text")?;
    let skills = Arc::clone(skills);
    network::listen(true, packet_state::PLAY, id).handle(move |packet| {
        skills.heard_action_bar(packet.player());
        Ok(())
    })?;
    Ok(())
}

/// The module as the plugin sees it.
struct Running(Arc<Skills>);

impl Module for Running {
    fn name(&self) -> &'static str {
        "skills"
    }

    fn reload(&self, r: &mut Reload<'_, '_>) -> String {
        let skills = &self.0;
        skills.lang.reload(r.dir, "skills", &mut r.compiler.notes);
        let config = Config::read(r, &skills.slots);
        let stats = config.levels().filter(|l| l.stat).count();
        let loaded = format!(
            "{} skills, {stats} stats and {} effects",
            config.skills().count(),
            config.levels().count() - stats
        );
        *write(&skills.config) = Arc::new(config);
        for data in skills.store.everybody() {
            skills.arm_hud(&data);
        }
        loaded
    }

    fn holders(&self) -> Vec<Arc<Holder>> {
        let config = self.0.config();
        config.levels().map(|l| &l.holder).chain(&config.gains).cloned().collect()
    }

    fn enable(&self, _ctx: &Ctx<'_>) -> Result<()> {
        for player in Player::online()? {
            self.0.join(player.uuid(), &player.name().unwrap_or_default());
        }
        let minutes = self.0.config().node.i64_or("save-every-minutes", 5).clamp(1, 60);
        let ticks = u64::try_from(minutes).unwrap_or(5) * 60 * 20;
        let skills = Arc::clone(&self.0);
        scheduler::every(Owner::Background, ticks, ticks, move |_| {
            skills.save_all();
            skills.board.keep(&skills);
            Ok(())
        })?;
        Ok(())
    }

    fn disable(&self, _ctx: &Ctx<'_>) -> Result<()> {
        self.0.finish();
        self.0.board.keep(&self.0);
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stats_add_then_multiply() {
        assert_eq!(total(10, 5.0, 1.5), 22);
        assert_eq!(total(0, 0.0, 3.0), 0);
        assert_eq!(total(3, -5.0, 1.0), -2);
        assert_eq!(total(i32::MAX, 1e30, 2.0), i32::MAX);
    }
}
