//! What is kept about the players: bag, ender chest, permissions.

use super::*;

impl Carrier {
    pub(super) fn ask(&mut self, player: Uuid, settings: &Settings) {
        self.base = match settings.bag.size {
            0 => numbered(player, "talismans.bagsize", MOST_SLOTS).unwrap_or(bag::UNLIMITED),
            size => size,
        };
        self.limit = if settings.limit == 0 { ask_limit(player) } else { settings.limit };
        self.asked = Some(Instant::now());
    }
}

/// The items in a player's ender chest. The server finds these slots by name only, which takes a
/// moment (a quarter of a millisecond for all), so this is for joining.
pub(super) fn ender_chest(ctx: &Ctx<'_>, player: Uuid) -> Vec<ItemStack> {
    let entity = ctx.entity(player);
    let slot = |n| entity.slot(&format!("enderchest.{n}")).ok().filter(|s| !s.is_empty());
    (0..ENDER_SLOTS).filter_map(slot).collect()
}

/// The highest number of a permission; a permission is asked by its whole name, so every number
/// that counts is tried.
pub(super) fn numbered(player: Uuid, node: &str, most: u32) -> Option<u32> {
    let player = Player::new(player);
    bag::highest(most, |n| player.has_permission(&format!("{node}.{n}")).unwrap_or(false))
}

impl Talismans {
    /// What is known about a player, read when it is not known yet.
    pub(super) fn carrier(&self, ctx: &Ctx<'_>, player: Uuid) -> Carrier {
        if let Some(known) = lock(&self.carriers).get(&id(player)) {
            return known.clone();
        }
        let state = self.state();
        let mut fresh = Carrier { bought: bag::bought(ctx, player), ..Carrier::default() };
        fresh.ask(player, &state.settings);
        let works = bag::total(fresh.base, fresh.bought) as usize;
        match bag::first(ctx, player, works.min(state.settings.bag.most())) {
            Ok(stacks) => fresh.bag = carried::all(&stacks, &state.book.kinds, &FastSet::default()),
            Err(e) => soulshale_plugin::warn!("{e}"),
        }
        if state.reads_ender_chest() {
            fresh.ender = carried::all(&ender_chest(ctx, player), &state.book.kinds, &state.boxes);
        }
        lock(&self.carriers).insert(id(player), fresh.clone());
        fresh
    }

    pub(super) fn refresh(&self, ctx: &Ctx<'_>, player: Uuid) {
        if let Some(source) = self.source.get() {
            self.engine.refresh(ctx, player, *source);
        }
    }

    /// Changes one of a player's lists; true when it is another one now.
    pub(super) fn change(
        &self,
        player: Uuid,
        list: impl FnOnce(&mut Carrier) -> &mut Vec<Box<str>>,
        now: Vec<Box<str>>,
    ) -> bool {
        let mut carriers = lock(&self.carriers);
        let Some(carrier) = carriers.get_mut(&id(player)) else {
            return false;
        };
        let list = list(carrier);
        let changed = *list != now;
        *list = now;
        changed
    }

    /// The bag shows these items now.
    pub(super) fn bag_changed(&self, ctx: &Ctx<'_>, player: Uuid, stacks: &[ItemStack]) {
        let state = self.state();
        let (size, _) = self.size(ctx, player);
        let works = stacks.iter().filter(|s| !s.is_empty()).take(size as usize);
        let now = carried::all(works, &state.book.kinds, &FastSet::default());
        if self.change(player, |c| &mut c.bag, now) {
            self.refresh(ctx, player);
        }
    }

    /// A menu that looks like an ender chest closes; its content is still in it. One without a
    /// block (a chest minecart, or the ender chest opened by another plugin) does not tell what it
    /// is.
    pub(super) fn chest_closed(&self, ctx: &Ctx<'_>, player: Uuid, pos: Option<BlockPos>) -> Result<()> {
        let state = self.state();
        let stacks = if let Some(pos) = pos {
            let world = ctx.entity(player).location()?.world;
            if ctx.world(world).block(pos)?.kind()?.name()? != "minecraft:ender_chest" {
                return Ok(());
            }
            inv::special_in_menu(ctx, player, ENDER_SLOTS)?
        } else {
            ender_chest(ctx, player)
        };
        let now = carried::all(&stacks, &state.book.kinds, &state.boxes);
        if self.change(player, |c| &mut c.ender, now) {
            self.refresh(ctx, player);
        }
        Ok(())
    }

    /// The size of the bag and how many of its slots were bought.
    pub(super) fn size(&self, ctx: &Ctx<'_>, player: Uuid) -> (u32, u32) {
        let carrier = self.carrier(ctx, player);
        (bag::total(carrier.base, carrier.bought), carrier.bought)
    }

    /// Sets the slots a player bought.
    pub(super) fn set_slots(&self, ctx: &Ctx<'_>, player: Uuid, slots: u32) -> Result<()> {
        bag::set_bought(ctx, player, slots)?;
        self.forget(ctx, player);
        Ok(())
    }

    /// Reads everything about a player again.
    pub(super) fn forget(&self, ctx: &Ctx<'_>, player: Uuid) {
        lock(&self.carriers).remove(&id(player));
        self.refresh(ctx, player);
    }

    /// Asks for the permissions of a player again, now.
    pub(super) fn ask_again(&self, ctx: &Ctx<'_>, player: Uuid) {
        let mut carrier = self.carrier(ctx, player);
        let before = (carrier.base, carrier.limit);
        carrier.ask(player, &self.state().settings);
        if before == (carrier.base, carrier.limit) {
            if let Some(known) = lock(&self.carriers).get_mut(&id(player)) {
                known.asked = carrier.asked;
            }
        } else {
            self.forget(ctx, player);
        }
    }

    pub(super) fn ask_soon(self: &Arc<Self>, player: Uuid) -> Result<()> {
        let me = Arc::clone(self);
        scheduler::run_on(Owner::of_entity(player), 0, move |ctx| {
            me.ask_again(ctx, player);
            Ok(())
        })
        .map(|_| ())
    }

    /// How many talismans may work for a player.
    pub(super) fn limit(&self, player: Uuid, state: &State) -> usize {
        if state.settings.limit > 0 {
            return state.settings.limit;
        }
        let known = lock(&self.carriers).get(&id(player)).map(|c| (c.limit, c.asked));
        match known {
            Some((limit, Some(asked))) if asked.elapsed() < FRESH => limit,
            _ => {
                let limit = ask_limit(player);
                if let Some(carrier) = lock(&self.carriers).get_mut(&id(player)) {
                    (carrier.limit, carrier.asked) = (limit, Some(Instant::now()));
                }
                limit
            }
        }
    }
}
