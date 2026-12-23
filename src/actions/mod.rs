//! Actions: effects every player always has, one file each.

use std::sync::{Arc, Mutex, RwLock};
use std::time::{Duration, Instant};

use soulshale_plugin::Concurrent;
use soulshale_plugin::prelude::*;

use crate::core::files;
use crate::core::lang::Lang;
use crate::core::util::{FastMap, Id, id, lock, read, write};
use crate::engine::holder::{Active, Holder};
use crate::engine::trigger::{Slot, Trigger, TriggerData, TriggerKind};
use crate::engine::{Engine, Query, Source, passes};
use crate::module::{Module, Reload, Setup};
use crate::plugin::SoulEco;

/// How old the answer of a placeholder may be.
const FRESH: Duration = Duration::from_secs(1);

/// The module.
pub struct Actions {
    engine: Arc<Engine>,
    lang: Lang,
    all: RwLock<Vec<Arc<Holder>>>,
    /// Answers of `%actions_<id>_is_met%` for online players. Conditions read the world, which a
    /// placeholder must not do, so they are worked out when a player joins, and again after
    /// every question whose answer is not fresh any more.
    met: Mutex<FastMap<(Id, u32), (bool, Instant)>>,
}

struct Given(Arc<Actions>);

impl Source for Given {
    fn other(&self, q: &Query<'_>, out: &mut Vec<Active>) {
        for holder in read(&self.0.all).iter() {
            out.push(Active { holder: Arc::clone(holder), level: 1.0, slot: Slot::None });
            if !holder.conditions.is_empty() {
                // A moment later, because conditions can ask for what the player has by then.
                self.0.ask(q.player, holder);
            }
        }
    }

    fn left(&self, player: Uuid) {
        let player = id(player);
        lock(&self.0.met).retain(|(of, _), _| *of != player);
    }
}

/// Starts the module.
pub fn start(s: &mut Setup<'_>) -> Result<Arc<dyn Module>> {
    let actions = Arc::new(Actions {
        engine: Arc::clone(s.engine),
        lang: Lang::default(),
        all: RwLock::default(),
        met: Mutex::default(),
    });
    s.engine.register_source(Arc::new(Given(Arc::clone(&actions))));
    let asked = Arc::clone(&actions);
    s.engine.register_placeholders("actions", move |player, params| {
        let met = asked.is_met(player, asked_action(params)?);
        Some(if met { "1" } else { "0" }.to_owned())
    })?;
    s.load.permission("actions.command.actions", PermissionDefault::Op)?;
    s.load.permission("actions.command.reload", PermissionDefault::Op)?;
    s.load.command(command(&actions))?;
    Ok(actions)
}

fn command(actions: &Arc<Actions>) -> Command<SoulEco, Concurrent> {
    let actions = Arc::clone(actions);
    Command::literal("actions")
        .requires("actions.command.actions")
        .executes(move |_, _, inv| {
            actions.lang.reply(inv, "invalid-command", &[]);
            Ok(0)
        })
        .then(Command::literal("reload").requires("actions.command.reload").executes(
            |plugin: &SoulEco, _, inv| {
                plugin.reload(inv.sender())?;
                Ok(1)
            },
        ))
}

/// The action a placeholder asks about.
fn asked_action(params: &str) -> Option<&str> {
    params.strip_suffix("_is_met").filter(|id| !id.is_empty())
}

impl Actions {
    /// Whether the conditions of an action hold; not for one that does not exist or is off.
    fn is_met(self: &Arc<Self>, player: Option<Uuid>, name: &str) -> bool {
        let Some(holder) = read(&self.all).iter().find(|h| &*h.id == name).cloned() else {
            return false;
        };
        if holder.conditions.is_empty() {
            return true;
        }
        let Some(player) = player else {
            return false;
        };
        let now = Instant::now();
        let known = {
            let mut met = lock(&self.met);
            met.get_mut(&(id(player), holder.uid)).map(|(is, at)| {
                let old = now.duration_since(*at) >= FRESH;
                if old {
                    // One question is enough until it is answered.
                    *at = now;
                }
                (*is, old)
            })
        };
        if known.is_none_or(|(_, old)| old) {
            self.ask(player, &holder);
        }
        known.is_some_and(|(is, _)| is)
    }

    /// Works out whether the conditions of an action hold for a player who is online.
    fn ask(self: &Arc<Self>, player: Uuid, holder: &Arc<Holder>) {
        let (actions, holder) = (Arc::clone(self), Arc::clone(holder));
        let _ = scheduler::run_on(Owner::of_entity(player), 0, move |ctx| {
            let world = ctx.entity(player).location()?.world;
            let data = TriggerData::new(TriggerKind::Static, world, player);
            let is = passes(&holder.conditions, &Trigger::new(&actions.engine, ctx, data));
            lock(&actions.met).insert((id(player), holder.uid), (is, Instant::now()));
            Ok(())
        });
    }
}

impl Module for Actions {
    fn name(&self) -> &'static str {
        "actions"
    }

    fn reload(&self, r: &mut Reload<'_, '_>) -> String {
        self.lang.reload(r.dir, "actions", &mut r.compiler.notes);
        let mut all = Vec::new();
        for def in files::definitions(r.dir, "actions/actions", &mut r.compiler.notes) {
            if def.node.bool_or("enabled", true) {
                all.push(r.holder(&def.id, &def.path, &def.node));
            }
        }
        let count = all.len();
        *write(&self.all) = all;
        lock(&self.met).clear();
        format!("{count} actions")
    }

    fn holders(&self) -> Vec<Arc<Holder>> {
        read(&self.all).clone()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::core::yaml::Node;

    #[test]
    fn placeholder_names() {
        assert_eq!(asked_action("coins_on_kill_is_met"), Some("coins_on_kill"));
        assert_eq!(asked_action("is_met_is_met"), Some("is_met"));
        assert_eq!(asked_action("_is_met"), None);
        assert_eq!(asked_action("coins_on_kill"), None);
    }

    #[test]
    fn examples_are_off() {
        let files: Vec<_> =
            files::DEFAULTS.iter().filter(|(n, _)| n.starts_with("actions/actions/")).collect();
        assert!(files.len() >= 3);
        for (name, text) in files.iter().filter(|(n, _)| !n.contains("/_")) {
            let node = Node::parse(text).unwrap();
            assert!(!node.bool_or("enabled", true), "{name}");
            assert!(!node.get("effects").list().is_empty(), "{name}");
        }
    }
}
