//! What a module of the plugin is: enchantments, talismans, skills, items, actions.

use std::path::Path;
use std::sync::Arc;

use soulshale_plugin::prelude::*;
use soulshale_plugin::{Concurrent, Load};

use crate::core::util::FastMap;
use crate::core::yaml::Node;
use crate::engine::compile::Compiler;
use crate::engine::filters::tracked_blocks;
use crate::engine::holder::{Block, Holder};
use crate::engine::placed::Tracked;
use crate::engine::{Engine, chains};
use crate::plugin::SoulEco;
use crate::tools::Modules;

/// What a module gets in `load`: register effects, sources, commands, permissions, placeholders
/// and handlers here. Registry entries of data packs and tags are not known yet.
pub struct Setup<'s> {
    /// The server's registration interface.
    pub load: &'s mut Load<SoulEco, Concurrent>,
    /// The effects engine.
    pub engine: &'s Arc<Engine>,
    /// The folder of the plugin; a module uses the folder with its name in it.
    pub dir: &'s Path,
    /// The names of all modules that are switched on.
    pub modules: &'s [&'static str],
    /// Problems to show the admin.
    pub notes: &'s mut Vec<String>,
    /// Where a module puts itself to offer functions to AI agents.
    pub offers: &'s mut Modules,
}

/// What a module gets to read its configuration.
pub struct Reload<'r, 'e> {
    /// The folder of the plugin.
    pub dir: &'r Path,
    /// Compiles effects and collects problems.
    pub compiler: &'r mut Compiler<'e>,
    tracked: &'r mut Tracked,
    chains: &'r mut FastMap<String, Arc<[Block]>>,
}

impl<'r, 'e> Reload<'r, 'e> {
    /// For one run over all modules.
    pub fn new(
        dir: &'r Path,
        compiler: &'r mut Compiler<'e>,
        tracked: &'r mut Tracked,
        chains: &'r mut FastMap<String, Arc<[Block]>>,
    ) -> Reload<'r, 'e> {
        Reload { dir, compiler, tracked, chains }
    }

    /// Compiles the effects of a definition. Use it instead of the compiler itself: it also
    /// finds the blocks whose placing must be remembered.
    pub fn holder(&mut self, id: &str, at: &str, node: &Node) -> Arc<Holder> {
        self.track(node.get("effects"));
        self.compiler.holder(id, at, node)
    }

    /// Remembers the blocks of `player_placed` filters in a list of effects or gain methods.
    pub fn track(&mut self, node: &Node) {
        self.tracked.add(tracked_blocks(node));
    }

    /// Reads the `named_chains:` of a configuration (`- id: name, effects: [...]`).
    pub fn chains(&mut self, at: &str, node: &Node) {
        let runs = |chain: &Node| (chain.str_or("id", ""), chains::references(chain.get("effects")));
        let cyclic = chains::cyclic(&node.list().iter().map(runs).collect());
        for chain in node.list() {
            let id = chain.str_or("id", "");
            if cyclic.contains(&id) {
                let problem = "it runs itself, directly or through other chains; it is left out";
                self.compiler.note(&format!("{at}, chain `{id}`"), problem);
                continue;
            }
            let blocks = self.compiler.chain(&format!("{at}, chain `{id}`"), chain.get("effects"));
            self.chains.insert(id, blocks.into());
        }
    }
}

/// A module. It is created in `load` only if it is switched on in `config.yml`.
pub trait Module: Send + Sync {
    /// Its name: its folder and its switch.
    fn name(&self) -> &'static str;

    /// Reads and compiles the configuration, at start and on `/souleco reload`. Returns what it
    /// loaded for the log, e.g. `103 enchantments`. May run on any thread.
    fn reload(&self, r: &mut Reload<'_, '_>) -> String;

    /// Every module has read its configuration: do here what needs the custom items of the
    /// others (recipes). Runs after each [`reload`](Self::reload).
    fn link(&self, _notes: &mut Vec<String>) {}

    /// Every holder a player could get from it, so that the engine arms the right handlers.
    fn holders(&self) -> Vec<Arc<Holder>>;

    /// The server starts using the plugin; called after the first [`reload`](Self::reload).
    fn enable(&self, _ctx: &Ctx<'_>) -> Result<()> {
        Ok(())
    }

    /// The server stops using the plugin: save what is unsaved.
    fn disable(&self, _ctx: &Ctx<'_>) -> Result<()> {
        Ok(())
    }
}
