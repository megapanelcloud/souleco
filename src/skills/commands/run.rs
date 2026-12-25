//! What the commands do.

use super::*;
use crate::core::i18n;

/// An amount as levels.
#[allow(clippy::cast_possible_truncation, reason = "saturates")]
pub(super) fn whole(amount: f64) -> i32 {
    amount as i32
}

impl Skills {
    /// Does something away from the tick, after everything asked for earlier.
    pub(in crate::skills) fn in_order(
        self: &Arc<Self>,
        job: impl FnOnce(&Arc<Skills>) + Send + 'static,
    ) -> Result<()> {
        {
            let mut jobs = lock(&self.jobs.0);
            jobs.0.push_back(Box::new(job));
            if std::mem::replace(&mut jobs.1, true) {
                return Ok(());
            }
        }
        let skills = Arc::clone(self);
        let started = scheduler::run_async(move || {
            loop {
                let job = {
                    let mut jobs = lock(&skills.jobs.0);
                    let job = jobs.0.pop_front();
                    jobs.1 = job.is_some();
                    job
                };
                let Some(job) = job else { return };
                job(&skills);
            }
        });
        if started.is_err() {
            let mut jobs = lock(&self.jobs.0);
            jobs.0.clear();
            jobs.1 = false;
        }
        started.map(|_| ())
    }

    /// Answers whoever ran a command, from any thread.
    pub(super) fn tell(&self, to: Sender, name: &str, values: &[(&str, &str)]) {
        match to {
            Sender::Player(player) => self.lang.send(player, name, values),
            _ => soulshale_plugin::info!(
                "{}",
                text::plain(&self.lang.raw(&format!("messages.{name}"), values))
            ),
        }
    }

    pub(in crate::skills) fn name_of(player: Uuid) -> String {
        let known = soulshale_plugin::OfflinePlayer::of(player).name();
        known.ok().flatten().unwrap_or_else(|| crate::core::util::uuid_text(player))
    }

    pub(super) fn toggle(
        &self,
        inv: &Invocation<'_>,
        flag: fn(&mut Values) -> &mut bool,
        names: [&str; 2],
    ) -> i32 {
        let Sender::Player(player) = inv.sender() else {
            self.lang.reply(inv, "not-player", &[]);
            return 0;
        };
        let Some(data) = self.store.get(player) else {
            return 0;
        };
        let off = {
            let mut kept = lock(&data.kept);
            if kept.state != State::Ready {
                drop(kept);
                self.lang.reply(inv, "still-loading", &[]);
                return 0;
            }
            let off = flag(&mut kept.values);
            *off = !*off;
            *off
        };
        data.touch();
        let [disabled, enabled] = names;
        self.lang.reply(inv, if off { disabled } else { enabled }, &[]);
        1
    }

    pub(in crate::skills) fn thing(&self, config: &Config, id: &str) -> Option<(Thing, String)> {
        let skill = self.slots.skills.find(id).and_then(|s| config.skill(s));
        if let Some(skill) = skill {
            return Some((Thing::Skill(skill.slot), skill.name.clone()));
        }
        if let Some(level) = config.level_named(&self.slots, id) {
            return Some((Thing::Level(level.slot), level.name.clone()));
        }
        let magic = self.slots.magic.find(id).and_then(|s| config.magic(s))?;
        Some((Thing::Magic(magic.slot), magic.name.clone()))
    }

    /// `/ecoskills give` and `set`.
    pub(super) fn amount(self: &Arc<Self>, inv: &Invocation<'_>, gives: bool, notify: bool) -> i32 {
        let config = self.config();
        let id = inv.string("id").unwrap_or_default().to_ascii_lowercase();
        let Some((thing, name)) = self.thing(&config, &id) else {
            self.lang.reply(inv, "invalid-skill-stat-magic", &[]);
            return 0;
        };
        let amount = inv.float("amount").unwrap_or(0.0);
        let players = inv.entities("player");
        if players.is_empty() {
            self.lang.reply(inv, "invalid-player", &[]);
            return 0;
        }
        let sender = inv.sender();
        let language = i18n::of_reader(inv.player().ok().map(|p| p.uuid()));
        let count = i32::try_from(players.len()).unwrap_or(i32::MAX);
        // Players who are not online are read from their files: away from the tick.
        let started = self.in_order(move |skills| {
            for player in players {
                if !skills.is_known(player) {
                    skills.tell(sender, "invalid-player", &[]);
                    continue;
                }
                let done = if gives {
                    skills.give(player, thing, amount, notify)
                } else {
                    skills.set(player, thing, amount)
                };
                let message = match (&done, thing, gives) {
                    (Err(_), ..) => "failed",
                    (_, Thing::Skill(_), true) if notify => "gained-skill-xp",
                    (_, Thing::Skill(_), true) => "gave-skill-xp",
                    (_, Thing::Skill(_), false) => "set-skill-level",
                    (_, Thing::Level(_), true) => "gave-stat",
                    (_, Thing::Magic(_), true) => "gave-magic",
                    (_, _, false) => "set-stat",
                };
                // What it came to: levels are whole and end at the highest one.
                let amount = nice(*done.as_ref().unwrap_or(&amount));
                let problem = done.err().unwrap_or_default();
                let values = [
                    ("player", &*text::literal(&Skills::name_of(player))),
                    ("amount", &amount),
                    ("obj", &language.tr(&name)),
                    ("problem", &problem),
                ];
                skills.tell(sender, message, &values);
            }
        });
        if started.is_ok() { count } else { 0 }
    }

    /// Returns what was given.
    pub(in crate::skills) fn give(
        self: &Arc<Self>,
        player: Uuid,
        thing: Thing,
        amount: f64,
        notify: bool,
    ) -> Result<f64, String> {
        let config = self.config();
        let online = self.store.get(player).filter(|d| d.is_online());
        match thing {
            Thing::Skill(slot) => {
                let skill = config.skill(slot).ok_or("it is not configured any more")?;
                match online {
                    Some(data) => self.gain(&data, skill, amount, Loud { shown: notify, fires: notify }),
                    None => self.change(player, |v, _| add(v, skill, amount)).map(|_| ())?,
                }
                Ok(amount)
            }
            Thing::Level(slot) => self.change(player, |v, _| {
                v.add_base(slot, whole(amount));
                f64::from(whole(amount))
            }),
            Thing::Magic(slot) => {
                self.pour(online.as_deref(), &config, slot, |have| have + amount).map(|()| amount)
            }
        }
    }

    /// Returns what it was set to.
    pub(in crate::skills) fn set(
        self: &Arc<Self>,
        player: Uuid,
        thing: Thing,
        amount: f64,
    ) -> Result<f64, String> {
        match thing {
            Thing::Skill(slot) => self.change(player, |v, config| {
                let most = config.skill(slot).map_or(0, |s| s.curve.most());
                let level = u32::try_from(whole(amount)).unwrap_or(0).min(most);
                v.set_skill(slot, Progress { level, xp: 0.0 });
                f64::from(level)
            }),
            Thing::Level(slot) => self.change(player, |v, _| {
                v.set_base(slot, whole(amount));
                f64::from(whole(amount))
            }),
            Thing::Magic(slot) => {
                let online = self.store.get(player).filter(|d| d.is_online());
                self.pour(online.as_deref(), &self.config(), slot, |_| amount).map(|()| amount)
            }
        }
    }

    pub(super) fn pour(
        &self,
        data: Option<&crate::skills::store::PlayerData>,
        config: &Config,
        slot: usize,
        f: impl FnOnce(f64) -> f64,
    ) -> Result<(), String> {
        // Magic is not saved, so there is nothing to change for someone who is away.
        let data = data.ok_or("the player is not online")?;
        let magic = config.magic(slot).ok_or("it is not configured any more")?;
        self.change_magic(config, data, magic, |have| Some(f(have)));
        Ok(())
    }

    /// `reset` or `recount` for some players.
    pub(super) fn each(self: &Arc<Self>, sender: Sender, players: Vec<Uuid>, what: Everyone) {
        let _ = self.in_order(move |skills| {
            for player in players {
                if !skills.is_known(player) {
                    skills.tell(sender, "invalid-player", &[]);
                    continue;
                }
                let done = skills.again(player, what);
                let name = match (&done, what) {
                    (Err(_), _) => "failed",
                    (_, Everyone::Reset) => "reset-player",
                    (_, Everyone::Recount) => "recounted-player",
                };
                let problem = done.err().unwrap_or_default();
                let player = text::literal(&Skills::name_of(player));
                skills.tell(sender, name, &[("player", &player), ("problem", &problem)]);
            }
        });
    }

    pub(in crate::skills) fn again(self: &Arc<Self>, player: Uuid, what: Everyone) -> Result<(), String> {
        self.change(player, |values, config| match what {
            Everyone::Reset => reset(values),
            Everyone::Recount => recount(values, config),
        })
    }

    /// `reset all` or `recount all`: everyone who has a file or is online.
    pub(super) fn everyone(self: &Arc<Self>, sender: Sender, what: Everyone) {
        let (start, end) = match what {
            Everyone::Reset => ("resetting-all-players", "reset-all-players"),
            Everyone::Recount => ("recounting-all-players", "recounted-all-players"),
        };
        self.tell(sender, start, &[]);
        let _ = self.in_order(move |skills| {
            let mut players = skills.store.saved();
            players.extend(skills.store.everybody().iter().map(|d| d.uuid));
            players.sort_unstable_by_key(|p| id(*p));
            players.dedup_by_key(|p| id(*p));
            let failed = players.iter().filter(|p| skills.again(**p, what).is_err()).count();
            skills.board.forget();
            if failed > 0 {
                skills.tell(sender, "some-failed", &[("count", &failed.to_string())]);
            }
            skills.tell(sender, end, &[]);
        });
    }

    /// `top [<skill>] [<page>]`; a number instead of a skill is the page of all skills.
    pub(super) fn top(
        self: &Arc<Self>,
        inv: &Invocation<'_>,
        skill: Option<&str>,
        page: Option<i64>,
    ) -> Result<i32> {
        let config = self.config();
        let number = skill.and_then(|s| s.parse::<i64>().ok());
        let slot = match skill.filter(|_| number.is_none()) {
            Some(name) => {
                let slot = self.slots.skills.find(&name.to_ascii_lowercase());
                match slot.filter(|s| config.skill(*s).is_some()) {
                    Some(slot) => Some(slot),
                    None => {
                        self.lang.reply(inv, "invalid-skill", &[]);
                        return Ok(0);
                    }
                }
            }
            None => None,
        };
        if !config.settings.board {
            self.lang.reply(inv, "leaderboard-disabled", &[]);
            return Ok(0);
        }
        let page = usize::try_from(page.or(number).unwrap_or(1)).unwrap_or(1).max(1);
        let (skills, sender) = (Arc::clone(self), inv.sender());
        let language = i18n::of_reader(inv.player().ok().map(|p| p.uuid()));
        scheduler::run_async(move || {
            let tops = skills.board.now(&skills);
            let first = (page - 1).saturating_mul(PAGE);
            let mut lines = Vec::new();
            for (i, rank) in tops.list(slot).iter().enumerate().skip(first).take(PAGE) {
                let values = [
                    ("rank", &*(i + 1).to_string()),
                    ("player", &*text::literal(&rank.name)),
                    ("level", &rank.level.to_string()),
                ];
                lines.push(skills.lang.word(language, "top-line-format", &values));
            }
            if lines.is_empty() {
                lines.push(skills.lang.word(language, "top.no-records", &[]));
            }
            for line in language.lines(&skills.lang.lines("top.format")) {
                let shown =
                    if line.contains("%lines%") { lines.as_slice() } else { std::slice::from_ref(&line) };
                for line in shown {
                    match sender {
                        Sender::Player(player) => {
                            let _ =
                                Player::new(player).send(text::colored(&text::external(Some(player), line)));
                        }
                        _ => soulshale_plugin::info!("{}", text::plain(line)),
                    }
                }
            }
        })?;
        Ok(1)
    }
}
