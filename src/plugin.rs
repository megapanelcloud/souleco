//! The plugin: starts the modules and connects them to the server.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::Instant;

use soulshale_plugin::prelude::*;
use soulshale_plugin::{Concurrent, Load, Sender, data_dir};

use crate::core::files;
use crate::core::gui::Menus;
use crate::core::i18n;
use crate::core::lang::Lang;
use crate::core::recipes::Recipes;
use crate::core::util::{FastMap, lock};
use crate::engine::compile::Compiler;
use crate::engine::placed::Tracked;
use crate::engine::{Engine, delivery, events};
use crate::module::{Module, Reload, Setup};
use crate::tools::gate::Gate;
use crate::tools::kept::Kept;
use crate::tools::{self, Modules};

/// Builds a module in `load`.
type Start = fn(&mut Setup<'_>) -> Result<Arc<dyn Module>>;

/// Every module with its switch in `config.yml`. Items come first: the others may name them.
const MODULES: &[(&str, Start)] = &[
    ("items", crate::items::start),
    ("skills", crate::skills::start),
    ("enchants", crate::enchants::start),
    ("talismans", crate::talismans::start),
    ("actions", crate::actions::start),
];

/// The plugin.
pub struct SoulEco {
    /// What all modules share.
    pub engine: Arc<Engine>,
    core: Arc<Core>,
}

struct Core {
    engine: Arc<Engine>,
    modules: Vec<Arc<dyn Module>>,
    dir: PathBuf,
    lang: Lang,
    /// Problems from `load`, told once with those of the first reload.
    early: Mutex<Vec<String>>,
    /// Closed when the plugin stops, for changes by functions.
    gate: Arc<Gate>,
}

impl Core {
    /// Reads the configuration of every module. Returns the problems and a summary.
    fn reload(&self) -> (Vec<String>, Vec<String>) {
        let mut notes = std::mem::take(&mut *lock(&self.early));
        let config = files::load(&self.dir, "config.yml", &mut notes);
        self.lang.reload(&self.dir, "core", &mut notes);
        i18n::reload(&self.dir, &config, &mut notes);
        self.engine.set_settings(&config);
        for (key, _) in config.map() {
            if !["modules", "cooldown", "named_chains", "item-language", "item_language"]
                .contains(&key.as_ref())
            {
                notes.push(format!("config.yml: there is no setting `{key}`"));
            }
        }
        self.engine.begin_reload();
        let mut compiler = Compiler::new(&self.engine);
        let (mut tracked, mut chains) = (Tracked::default(), FastMap::default());
        let mut loaded = Vec::new();
        {
            let mut r = Reload::new(&self.dir, &mut compiler, &mut tracked, &mut chains);
            r.chains("config.yml", config.get("named_chains"));
            for module in &self.modules {
                loaded.push(module.reload(&mut r));
            }
        }
        notes.append(&mut compiler.notes);
        for module in &self.modules {
            module.link(&mut notes);
        }
        // A file several parts read is told about once.
        let mut told = std::collections::HashSet::new();
        notes.retain(|note| told.insert(note.clone()));
        self.engine.set_chains(chains);
        self.engine.placed.track(tracked);
        self.arm();
        (notes, loaded)
    }

    fn arm(&self) {
        let holders: Vec<_> = self.modules.iter().flat_map(|m| m.holders()).collect();
        self.engine.arm(holders.iter().map(|h| &**h));
    }

    /// Finds the effects of every player again, each on the owner of their world.
    fn refresh_players(&self) {
        for state in self.engine.players() {
            let (engine, player) = (Arc::clone(&self.engine), state.uuid);
            let _ = scheduler::run_on(Owner::of_entity(player), 0, move |ctx| {
                engine.refresh_all(ctx, player);
                Ok(())
            });
        }
    }

    /// `/souleco reload`: reads the files away from the tick, then answers.
    fn command_reload(self: &Arc<Self>, sender: Sender) -> Result<()> {
        let core = Arc::clone(self);
        scheduler::run_async(move || {
            let start = Instant::now();
            let (notes, loaded) = core.reload();
            core.refresh_players();
            tell_notes(&notes);
            let time = start.elapsed().as_millis().to_string();
            let problems = notes.len().to_string();
            let values = [("time", time.as_str()), ("loaded", &loaded.join(", ")), ("problems", &problems)];
            let name = if notes.is_empty() { "reloaded" } else { "reloaded-with-problems" };
            if let Sender::Player(player) = sender {
                core.lang.send(player, name, &values);
            }
            soulshale_plugin::info!("reloaded in {time} ms: {}", loaded.join(", "));
        })
        .map(|_| ())
    }
}

fn tell_notes(notes: &[String]) {
    const MOST: usize = 50;
    for note in notes.iter().take(MOST) {
        soulshale_plugin::warn!("{note}");
    }
    if notes.len() > MOST {
        soulshale_plugin::warn!("... and {} more problems", notes.len() - MOST);
    }
}

impl SoulEco {
    /// `/souleco reload`, for the `reload` commands of the modules.
    pub fn reload(&self, sender: Sender) -> Result<()> {
        self.core.command_reload(sender)
    }
}

impl ConcurrentPlugin for SoulEco {
    fn load(load: &mut Load<Self, Concurrent>) -> Result<Self> {
        let dir = data_dir()?;
        let mut notes = Vec::new();
        files::write_root_defaults(&dir, &mut notes);
        files::write_defaults(&dir, "core", &mut notes);
        let config = files::load(&dir, "config.yml", &mut notes);
        let engine = Engine::new()?;
        Menus::register(load, &engine.menus)?;
        Recipes::register(load, &engine.recipes)?;
        i18n::reload(&dir, &config, &mut notes);
        events::register(load, &engine)?;
        readers(load)?;
        let mut modules = Vec::new();
        let mut offers = Modules::default();
        let on = |name: &str| config.bool_or(&format!("modules.{name}"), true);
        let names: Vec<_> = MODULES.iter().map(|(name, _)| *name).filter(|n| on(n)).collect();
        for (name, _) in MODULES.iter().filter(|(name, _)| !names.contains(name)) {
            engine.switched_off(name);
        }
        for (name, start) in MODULES.iter().filter(|(name, _)| names.contains(name)) {
            files::write_defaults(&dir, name, &mut notes);
            let mut setup = Setup {
                load,
                engine: &engine,
                dir: &dir,
                modules: &names,
                notes: &mut notes,
                offers: &mut offers,
            };
            // One that cannot start must not keep the others from running.
            match start(&mut setup) {
                Ok(module) => modules.push(module),
                Err(e) => notes.push(format!("the module {name} could not start: {e}")),
            }
        }
        commands(load)?;
        let gate = Arc::new(Gate::default());
        // Without the functions the plugin still works.
        if let Err(e) = tools::register(load, &offers, &gate, Kept::new(&dir)) {
            notes.push(format!("the functions for AI agents could not be offered: {e}"));
        }
        let core = Arc::new(Core {
            engine: Arc::clone(&engine),
            modules,
            dir,
            lang: Lang::default(),
            early: Mutex::new(notes),
            gate,
        });
        Ok(SoulEco { engine, core })
    }

    fn enable(&self, ctx: &Ctx<'_>) -> Result<()> {
        let start = Instant::now();
        let (notes, loaded) = self.core.reload();
        tell_notes(&notes);
        for module in &self.core.modules {
            if let Err(e) = module.enable(ctx) {
                soulshale_plugin::error!("could not enable {}: {e}", module.name());
            }
        }
        self.engine.set_running(true);
        // Players are online already when the plugin is loaded into a running server.
        for player in Player::online()? {
            let (engine, player) = (Arc::clone(&self.engine), player.uuid());
            scheduler::run_on(Owner::of_entity(player), 0, move |ctx| {
                engine.join(ctx, player);
                Ok(())
            })?;
        }
        soulshale_plugin::info!("ready in {} ms: {}", start.elapsed().as_millis(), loaded.join(", "));
        Ok(())
    }

    fn disable(&self, ctx: &Ctx<'_>) -> Result<()> {
        // Before anything is saved: functions change nothing from here on.
        self.core.gate.close();
        // Items in open menus go where they belong before anything is taken down.
        self.engine.menus.close_all(ctx);
        // What waits for the next tick: the server drops the tasks of a plugin that stops.
        delivery::finish(&self.engine, ctx);
        self.engine.set_running(false);
        for state in self.engine.players() {
            self.engine.leave(ctx, state.uuid);
        }
        for module in &self.core.modules {
            if let Err(e) = module.disable(ctx) {
                soulshale_plugin::error!("could not stop {}: {e}", module.name());
            }
        }
        self.engine.recipes.clear();
        Ok(())
    }
}

/// Keeps the language of every player.
fn readers(load: &mut Load<SoulEco, Concurrent>) -> Result<()> {
    // Sent as the player joins and on every change.
    load.on::<event::PlayerClientOptions>().handle(|_, _, e| {
        i18n::set_locale(e.player(), e.locale());
        Ok(())
    })?;
    load.on::<event::PlayerLeave>().priority(Priority::MONITOR).handle(|_, _, e| {
        i18n::forget(e.player());
        Ok(())
    })?;
    Ok(())
}

fn commands(load: &mut Load<SoulEco, Concurrent>) -> Result<()> {
    load.permission("souleco.command.souleco", PermissionDefault::Op)?;
    load.permission("souleco.command.reload", PermissionDefault::Op)?;
    load.command(
        Command::literal("souleco")
            .requires("souleco.command.souleco")
            .then(Command::literal("reload").requires("souleco.command.reload").executes(
                |plugin: &SoulEco, _, inv| {
                    plugin.reload(inv.sender())?;
                    Ok(1)
                },
            ))
            .executes(|plugin: &SoulEco, _, inv| {
                let modules: Vec<_> = plugin.core.modules.iter().map(|m| m.name()).collect();
                let version = env!("CARGO_PKG_VERSION");
                let values = [("version", version), ("modules", &modules.join(", "))];
                plugin.core.lang.reply(inv, "about", &values);
                Ok(1)
            }),
    )
}
