//! The menu of the bag.

use super::*;
use crate::core::i18n;
use crate::core::yaml::Node;

/// Closes the menu once the click is over.
pub(super) fn close(_ctx: &Ctx<'_>, player: Uuid) -> Result<()> {
    scheduler::run_on(Owner::of_entity(player), 0, move |ctx| ctx.player(player).close_menu()).map(|_| ())
}

/// Runs a configured command as the player, or as the console with `console:` in front.
pub(super) fn run(_ctx: &Ctx<'_>, player: Uuid, line: &str) -> Result<()> {
    let name = Player::new(player).name().unwrap_or_default();
    let line = text::fill_with(line, &[("player", &name)]);
    let (sender, line) = match line.trim().strip_prefix("console:") {
        Some(rest) => (Sender::Console, rest.trim()),
        None => (Sender::Player(player), line.trim()),
    };
    let line = line.trim_start_matches('/').to_owned();
    scheduler::run_on(Owner::of_entity(player), 0, move |ctx| {
        let world = ctx.entity(player).location()?.world;
        ctx.world(world).run_command(sender, &line).map(|_| ())
    })
    .map(|_| ())
}

impl Talismans {
    /// Opens the bag of a player.
    pub fn open_bag(self: &Arc<Self>, player: Uuid) -> Result<()> {
        let me = Arc::clone(self);
        self.engine.menus.open_fresh(player, move |ctx| me.page(ctx, player))
    }

    /// Builds the menu. Only called when no menu of ours is open, so what is stored is all.
    pub(super) fn page(self: &Arc<Self>, ctx: &Ctx<'_>, player: Uuid) -> Result<Page> {
        let state = self.state();
        let bag = &state.settings.bag;
        let items = &self.engine.items;
        self.ask_again(ctx, player);
        let (size, has_bought) = self.size(ctx, player);
        let rows = bag.rows(size);
        let slots = bag.slots.get(rows - 1).map(Vec::as_slice).unwrap_or_default();
        let shown = slots.len().min(size as usize);

        let (stacks, rest) = sorted(ctx, player, shown)?;

        let language = i18n::of(player);
        let icon_of = |node: &Node| gui::icon(&language.node(node), items, |_| None);
        let mut page = Page::new(i64::try_from(rows).unwrap_or(6), &language.tr(&bag.title));
        let mut all_filled = true;
        let mut show = |page: &mut Page, at: &[u32], icon: Option<ItemStack>| {
            // A slot that takes nothing must not look empty.
            let icon = icon.or_else(|| {
                Key::of("minecraft:black_stained_glass_pane").and_then(|pane| ItemStack::new(pane, 1)).ok()
            });
            // A talisman as an icon would take in others of its kind.
            all_filled &= icon.as_ref().is_some_and(|i| !self.is_talisman(i.handle()));
            let end = page.rows() * 9;
            for slot in at.iter().filter(|s| **s < end) {
                if let Some(copy) = icon.as_ref().and_then(|i| i.try_clone().ok()) {
                    page.set(*slot, copy);
                }
            }
        };
        show(&mut page, slots.get(shown..).unwrap_or_default(), icon_of(&bag.blocked));
        for custom in &bag.custom {
            show(&mut page, &custom.at, icon_of(&custom.icon));
            for slot in &custom.at {
                let commands = custom.commands.clone();
                page.action(*slot, move |ctx, player, click| {
                    commands
                        .iter()
                        .filter(|(on, _)| *on == click)
                        .flat_map(|(_, lines)| lines)
                        .try_for_each(|line| run(ctx, player, line))
                });
            }
        }
        if let Some((at, icon)) = &bag.close {
            show(&mut page, at, icon_of(icon));
            for slot in at {
                page.action(*slot, |ctx, player, _| close(ctx, player));
            }
        }
        if let Some(upgrade) = &bag.upgrade {
            let cap = bag.cap(upgrade);
            let icon = if size >= cap { &upgrade.max_icon } else { &upgrade.icon };
            let values = [
                ("size", size.to_string()),
                ("max_size", cap.to_string()),
                ("price", upgrade.price.show(size.saturating_add(1))),
                ("bought", has_bought.to_string()),
            ];
            let fill = |name: &str| values.iter().find(|(n, _)| *n == name).map(|(_, v)| v.clone());
            show(&mut page, &upgrade.at, gui::icon(&language.node(icon), items, fill));
            for slot in &upgrade.at {
                let me = Arc::clone(self);
                page.action(
                    *slot,
                    move |ctx, player, click| {
                        if click == Click::Left { me.buy(ctx, player) } else { Ok(()) }
                    },
                );
            }
        }
        for slot in slots.iter().take(shown) {
            page.free(*slot);
        }
        for (slot, stack) in slots.iter().zip(stacks) {
            page.set(*slot, stack);
        }
        if all_filled {
            page.shift_in();
        }
        let me = Arc::clone(self);
        page.accepts(move |_, stack| me.is_talisman(stack));
        self.keep_stored(&mut page, rest);
        Ok(page)
    }

    /// Stores the content on every change, together with what is not shown.
    fn keep_stored(self: &Arc<Self>, page: &mut Page, rest: Vec<Vec<u8>>) {
        let (me, kept) = (Arc::clone(self), Arc::new(rest));
        let store =
            move |ctx: &Ctx<'_>, player: Uuid, stacks: &[ItemStack]| me.store(ctx, player, stacks, &kept);
        page.on_change(store.clone());
        page.on_close(store);
    }

    /// Whether a stack is a talisman of the current configuration.
    pub(super) fn is_talisman(&self, stack: abi::ItemStack) -> bool {
        let state = self.state();
        let stack = lookup::lent(stack);
        stack.kind().is_ok_and(|kind| state.book.kinds.contains(&kind))
            && crate::talismans::carried::id(&stack).is_some_and(|id| state.book.find(&id).is_some())
    }

    /// Saves what is in the bag and puts its talismans to work.
    pub(super) fn store(
        self: &Arc<Self>,
        ctx: &Ctx<'_>,
        player: Uuid,
        stacks: &[ItemStack],
        rest: &[Vec<u8>],
    ) -> Result<()> {
        let mut saved = Vec::with_capacity(stacks.len() + rest.len());
        for stack in stacks.iter().filter(|s| !s.is_empty()) {
            saved.push(stack.to_nbt()?);
        }
        saved.extend_from_slice(rest);
        let entity = ctx.entity(player);
        if saved.is_empty() {
            entity.remove_data(ITEMS)?;
        } else {
            entity.put_data(ITEMS, pack(&saved))?;
        }
        self.bag_changed(ctx, player, stacks);
        Ok(())
    }

    pub(super) fn buy(self: &Arc<Self>, ctx: &Ctx<'_>, player: Uuid) -> Result<()> {
        let state = self.state();
        let bag = &state.settings.bag;
        let Some(upgrade) = &bag.upgrade else {
            return Ok(());
        };
        let (size, has_bought) = self.size(ctx, player);
        if size >= bag.cap(upgrade) {
            self.lang.send(player, "bag-upgrade-max", &[]);
            return Ok(());
        }
        let next = size + 1;
        if !upgrade.price.pay(ctx, player, next)? {
            let price = upgrade.price.show(next);
            self.lang.send(player, "bag-upgrade-cannot-afford", &[("price", &price)]);
            return Ok(());
        }
        self.set_slots(ctx, player, has_bought + 1)?;
        self.lang.send(player, "bag-upgrade-success", &[("size", &next.to_string())]);
        self.open_bag(player)
    }
}

/// The stored stacks: those that are shown, and as they are those that do not fit any more (a
/// smaller size) or cannot be read, which stay stored.
fn sorted(ctx: &Ctx<'_>, player: Uuid, shown: usize) -> Result<(Vec<ItemStack>, Vec<Vec<u8>>)> {
    let (mut stacks, mut rest) = (Vec::new(), Vec::new());
    for bytes in stored(ctx, player)? {
        match ItemStack::from_nbt(&bytes) {
            Ok(stack) if stacks.len() < shown && !stack.is_empty() => stacks.push(stack),
            _ => rest.push(bytes),
        }
    }
    Ok((stacks, rest))
}
