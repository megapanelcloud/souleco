//! What modules register and what expressions and effects look up.

use super::*;

impl Engine {
    /// Adds an effect. Modules call it in `load`, before anything is compiled.
    pub fn register_effect(
        &self,
        id: &str,
        build: impl Fn(&mut compile::Args<'_, '_>) -> Option<compile::Built> + Send + Sync + 'static,
    ) {
        write(&self.effects).insert(id.to_owned(), Arc::new(build));
    }

    /// The effect with an id.
    #[must_use]
    pub fn effect(&self, id: &str) -> Option<BuildEffect> {
        read(&self.effects).get(id).cloned()
    }

    /// Adds a condition. Modules call it in `load`, before anything is compiled.
    pub fn register_condition(
        &self,
        id: &str,
        build: impl Fn(&mut compile::Args<'_, '_>) -> Option<Box<dyn holder::Check>> + Send + Sync + 'static,
    ) {
        write(&self.conditions).insert(id.to_owned(), Arc::new(build));
    }

    /// The condition a module added with an id.
    #[must_use]
    pub fn condition(&self, id: &str) -> Option<BuildCondition> {
        read(&self.conditions).get(id).cloned()
    }

    /// Sets who keeps what effects cost. There is one; later ones are ignored.
    pub fn register_purse(&self, purse: Arc<dyn Purse>) {
        let _ = self.purse.set(purse);
    }

    /// Whether effects can cost something.
    #[must_use]
    pub fn has_purse(&self) -> bool {
        self.purse.get().is_some()
    }

    /// Notes that a module is switched off, so that effects only it knows are skipped in silence.
    pub fn switched_off(&self, module: &'static str) {
        write(&self.off).push(module);
    }

    /// Whether an effect or condition belongs to a module that is switched off.
    #[must_use]
    pub fn is_switched_off(&self, effect: &str) -> bool {
        compile::module_of(effect).is_some_and(|m| read(&self.off).contains(&m))
    }

    /// Adds a source of holders and returns its number for [`refresh`](Self::refresh).
    pub fn register_source(&self, source: Arc<dyn Source>) -> usize {
        let mut sources = write(&self.sources);
        sources.push(source);
        sources.len() - 1
    }

    /// Provides placeholders `%<namespace>_<params>%` to other plugins and to expressions. The
    /// answer must come from memory: it can be asked from any thread.
    pub fn register_placeholders(
        &self,
        namespace: &str,
        f: impl Fn(Option<Uuid>, &str) -> Option<String> + Send + Sync + 'static,
    ) -> Result<()> {
        let f: Placeholders = Arc::new(f);
        let host = Arc::clone(&f);
        services::register_placeholders(namespace, services::ServicePriority::Normal, move |p, params| {
            host(p, params)
        })?;
        write(&self.placeholders).push((namespace.to_owned(), f));
        Ok(())
    }

    /// Answers the placeholders of a namespace that are numbers directly, without a text, for
    /// expressions of effects. `None` leaves it to [`register_placeholders`](Self::register_placeholders).
    pub fn register_numbers(
        &self,
        namespace: &str,
        f: impl Fn(Uuid, &str) -> Option<f64> + Send + Sync + 'static,
    ) {
        write(&self.numbers).push((namespace.to_owned(), Arc::new(f)));
    }

    /// A number for a name (a stat, a skill), the same for the same name; never 0.
    #[allow(clippy::cast_possible_truncation, reason = "one per configured name")]
    pub fn intern(&self, name: &str) -> u32 {
        let find = |names: &[String]| names.iter().position(|n| n == name).map(|i| i as u32);
        if let Some(id) = find(&read(&self.names)) {
            return id;
        }
        let mut names = write(&self.names);
        find(&names).unwrap_or_else(|| {
            names.push(name.to_owned());
            names.len() as u32 - 1
        })
    }

    /// Replaces the named chains of `run_chain`.
    pub fn set_chains(&self, chains: FastMap<String, Arc<[Block]>>) {
        *write(&self.chains) = chains;
    }

    /// A named chain.
    #[must_use]
    pub fn chain(&self, name: &str) -> Option<Arc<[Block]>> {
        read(&self.chains).get(name).cloned()
    }

    /// What a furnace makes of an item. The recipes are read when an effect first asks.
    #[must_use]
    pub fn smelted(&self, item: Key) -> Option<Smelted> {
        self.smelting.get_or_init(smelting_recipes).get(&item).copied()
    }

    /// Replaces the settings.
    pub fn set_settings(&self, node: &Node) {
        *write(&self.settings) = Arc::new(Settings {
            cooldown_message: node.str_or("cooldown.message", ""),
            cooldown_action_bar: node.bool_or("cooldown.action-bar", true),
        });
    }

    /// Forgets what the previous configuration used. Call before compiling a new one.
    pub fn begin_reload(&self) {
        lock(&self.nested).clear();
    }

    /// Notes the triggers and permanent effects of a holder an effect gives for a time.
    pub fn note_nested(&self, holder: &Holder) {
        let passives = holder.passives.iter().fold(0, |m, p| m | 1u64 << p.kind as u8);
        let entry = (holder.mask(), passives);
        let mut nested = lock(&self.nested);
        if !nested.contains(&entry) {
            nested.push(entry);
        }
    }

    /// Tells the engine which triggers and permanent effects the loaded configuration uses, and
    /// rests every handler that has nothing to do.
    pub fn arm<'h>(&self, holders: impl IntoIterator<Item = &'h Holder>) {
        let (mut used, mut passives) = (0, 0);
        let mut left: Vec<&Holder> = holders.into_iter().collect();
        let mut nested: Vec<Arc<Holder>> = Vec::new();
        while let Some(holder) = left.pop() {
            used |= holder.mask();
            passives |= holder.passives.iter().fold(0, |m, p| m | 1u64 << p.kind as u8);
            nested.extend(holder.auras.iter().map(|a| Arc::clone(&a.holder)));
        }
        for holder in &nested {
            used |= holder.mask();
            passives |= holder.passives.iter().fold(0, |m, p| m | 1u64 << p.kind as u8);
        }
        for (mask, kinds) in lock(&self.nested).iter() {
            used |= mask;
            passives |= kinds;
        }
        self.used.store(used, Ordering::Release);
        self.used_passives.store(passives, Ordering::Release);
        let slots = read(&self.sources).iter().fold(SlotSet::default(), |s, src| s.union(src.slots()));
        events::arm(&lock(&self.handlers), used, passives, slots, self.placed.is_used());
    }

    /// The number behind a placeholder: from this plugin's modules directly, from other plugins
    /// through the server. 0 when it is unknown or no number.
    #[must_use]
    pub fn placeholder(&self, player: Uuid, name: &str) -> f64 {
        let number = name.split_once('_').and_then(|(namespace, params)| {
            let find = |(n, f): &(String, Numbers)| (n == namespace).then(|| Arc::clone(f));
            let f = read(&self.numbers).iter().find_map(find)?;
            f(player, params)
        });
        if let Some(number) = number {
            return if number.is_finite() { number } else { 0.0 };
        }
        let own = name.split_once('_').and_then(|(namespace, params)| {
            let f =
                read(&self.placeholders).iter().find(|(n, _)| n == namespace).map(|(_, f)| Arc::clone(f))?;
            f(Some(player), params)
        });
        let value = own.or_else(|| services::resolve_placeholders(Some(player), &format!("%{name}%")).ok());
        value
            .and_then(|v| v.trim().replace(',', "").parse::<f64>().ok())
            .filter(|v| v.is_finite())
            .unwrap_or(0.0)
    }
}
