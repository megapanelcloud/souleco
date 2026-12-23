//! An open menu and what happens in it.

use super::*;

pub(super) struct Session {
    /// The number of the menu, so that closing another one does not end this session.
    pub(super) container: u32,
    pub(super) locked: LockedSlots,
    pub(super) top: u32,
    pub(super) actions: Vec<(u32, Action)>,
    pub(super) free: Vec<u32>,
    pub(super) accepts: Option<Accepts>,
    pub(super) shift_in: bool,
    pub(super) gives_back: bool,
    pub(super) on_change: Option<OnItems>,
    /// Whether `on_change` runs at the end of this tick's packets already.
    pub(super) changed: AtomicBool,
    pub(super) on_close: Option<OnItems>,
}

/// Returns what lay in a menu that closes. A player who leaves or died gets it as the game does
/// with what lies in an anvil then: it falls to the ground.
pub(super) fn hand_back(ctx: &Ctx<'_>, player: Uuid, left: bool, stacks: &[ItemStack]) -> Result<()> {
    let entity = ctx.entity(player);
    let falls = left || entity.health()? <= 0.0;
    for stack in stacks.iter().filter(|s| !s.is_empty()) {
        if falls {
            let at = entity.location()?;
            let item = format!("{{Item:{},PickupDelay:10s}}", stack.to_snbt()?);
            ctx.world(at.world).spawn(Key::of("minecraft:item")?, at.pos, 0.0, 0.0, &item)?;
        } else {
            ctx.player(player).give(stack)?;
        }
    }
    Ok(())
}

impl Session {
    /// Hands the content of the free slots to `f`.
    pub(super) fn hand(&self, ctx: &Ctx<'_>, player: Uuid, f: Taker<'_>) -> Result<()> {
        let menu = ctx.player(player).menu();
        let stacks = self.free.iter().map(|slot| menu.slot(*slot)).collect::<Result<Vec<_>>>()?;
        f(ctx, player, &stacks)
    }

    /// Takes care of the free slots when the menu closes; `left` if the player leaves.
    pub(super) fn end(&self, ctx: &Ctx<'_>, player: Uuid, left: bool) -> Result<()> {
        if self.gives_back {
            self.hand(ctx, player, &|ctx, player, stacks| hand_back(ctx, player, left, stacks))?;
        }
        self.on_close.as_ref().map_or(Ok(()), |f| self.hand(ctx, player, f.as_ref()))
    }
}

impl Menus {
    pub(super) fn click(self: &Arc<Self>, ctx: &Ctx<'_>, e: &mut ClickEvent<'_>) -> Result<()> {
        if e.flags() & menu_flag::PLUGIN == 0 {
            return Ok(());
        }
        let Some(session) = self.session(e.player()) else {
            return Ok(());
        };
        let in_top = u32::try_from(e.slot()).is_ok_and(|s| s < session.top);
        let shifted_in = session.shift_in && !in_top && e.click() == click::QUICK_MOVE;
        let blocked = !shifted_in && session.locked.guard_click(e);
        if !blocked && let Some(accepts) = &session.accepts {
            // A number key brings in what lies in the hotbar slot (or off hand), which the event
            // does not tell.
            let other = match (e.click(), u8::try_from(e.button())) {
                (click::SWAP, Ok(n)) if in_top => {
                    let stack = inv::get(ctx, e.player(), Slot::Inventory(n));
                    // What cannot be checked must not go in.
                    stack.inspect_err(|_| e.cancel()).ok()
                }
                _ => None,
            };
            let incoming = match e.click() {
                click::QUICK_MOVE if !in_top => Some(e.item().handle()),
                click::PICKUP | click::QUICK_CRAFT if in_top => Some(e.cursor().handle()),
                _ => other.as_ref().map(ItemStack::handle),
            };
            if let Some(stack) = incoming
                && stack != soulshale_plugin::abi::item_stack::EMPTY
                && !accepts(ctx, stack)
            {
                e.cancel();
            }
        }
        if !e.is_cancelled() && (in_top || e.click() != click::PICKUP) {
            self.changed(e.player(), &session)?;
        }
        let Ok(slot) = u32::try_from(e.slot()) else {
            return Ok(());
        };
        let kind = match (e.click(), e.button()) {
            (click::PICKUP, 0) => Click::Left,
            (click::PICKUP, _) => Click::Right,
            (click::QUICK_MOVE, 0) => Click::ShiftLeft,
            (click::QUICK_MOVE, _) => Click::ShiftRight,
            _ => return Ok(()),
        };
        if let Some((_, action)) = session.actions.iter().find(|(s, _)| *s == slot) {
            action(ctx, e.player(), kind)?;
        }
        Ok(())
    }

    pub(super) fn drag(self: &Arc<Self>, ctx: &Ctx<'_>, e: &mut DragEvent<'_>) -> Result<()> {
        if e.flags() & menu_flag::PLUGIN == 0 {
            return Ok(());
        }
        let Some(session) = self.session(e.player()) else {
            return Ok(());
        };
        let top = session.top;
        if session.locked.guard_drag(e) || !e.slots().iter().any(|s| u32::try_from(*s).is_ok_and(|s| s < top))
        {
            return Ok(());
        }
        if session.accepts.as_ref().is_some_and(|accepts| !accepts(ctx, e.cursor().handle())) {
            e.cancel();
        } else if !e.is_cancelled() {
            self.changed(e.player(), &session)?;
        }
        Ok(())
    }

    pub(super) fn close(&self, ctx: &Ctx<'_>, e: &mut MenuEvent<'_>) -> Result<()> {
        if let Some(session) = self.remove(e.player(), Some(e.container())) {
            session.end(ctx, e.player(), e.flags() & menu_flag::PLAYER_LEFT != 0)?;
        }
        Ok(())
    }

    /// Runs `on_change` once the clicks of this tick are done.
    pub(super) fn changed(self: &Arc<Self>, player: Uuid, session: &Arc<Session>) -> Result<()> {
        if session.on_change.is_none() || session.changed.swap(true, Ordering::AcqRel) {
            return Ok(());
        }
        let (menus, session) = (Arc::clone(self), Arc::clone(session));
        scheduler::run_on(Owner::of_entity(player), 0, move |ctx| {
            session.changed.store(false, Ordering::Release);
            // A menu that closed meanwhile has handed its items to `on_close`.
            match (&session.on_change, menus.session(player)) {
                (Some(f), Some(now)) if Arc::ptr_eq(&now, &session) => session.hand(ctx, player, f.as_ref()),
                _ => Ok(()),
            }
        })
        .map(|_| ())
    }
}
