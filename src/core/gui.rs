//! Menus: a small layer over the server's chest menus.
//!
//! A [`Page`] is built from configured masks and buttons and opened through [`Menus`]. Every slot
//! of a page is locked; a click runs the action of its button. The click handlers rest while no
//! menu is open, so menus cost nothing then.

use std::sync::Arc;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use soulshale_plugin::abi::events::{click, menu_flag};
use soulshale_plugin::event::{ClickEvent, DragEvent, MenuEvent};
use soulshale_plugin::prelude::*;
use soulshale_plugin::{Concurrent, Subscription, raw};

use crate::core::inv;
use crate::core::lookup::{CustomItems, ItemSpec};
use crate::core::text;
use crate::core::util::{self, FastMap, Id, id, lock};
use crate::core::yaml::Node;
use crate::engine::trigger::Slot;

mod session;

use session::Session;

/// How a button was clicked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Click {
    /// The left button.
    Left,
    /// The right button.
    Right,
    /// The left button with shift.
    ShiftLeft,
    /// The right button with shift.
    ShiftRight,
}

type Action = Arc<dyn Fn(&Ctx<'_>, Uuid, Click) -> Result<()> + Send + Sync>;
type OnItems = Arc<dyn Fn(&Ctx<'_>, Uuid, &[ItemStack]) -> Result<()> + Send + Sync>;
/// What [`OnItems`] is to those who only call it.
type Taker<'a> = &'a dyn Fn(&Ctx<'_>, Uuid, &[ItemStack]) -> Result<()>;

/// A menu page being built.
pub struct Page {
    rows: u32,
    title: Text,
    slots: Vec<(u32, ItemStack)>,
    actions: Vec<(u32, Action)>,
    free: Vec<u32>,
    accepts: Option<Accepts>,
    shift_in: bool,
    gives_back: bool,
    on_change: Option<OnItems>,
    on_close: Option<OnItems>,
}

/// Decides whether a stack may go into the free slots.
type Accepts = Arc<dyn Fn(&Ctx<'_>, soulshale_plugin::abi::ItemStack) -> bool + Send + Sync>;

impl Page {
    /// An empty page of 1 to 6 rows with a configured title.
    #[must_use]
    pub fn new(rows: i64, title: &str) -> Page {
        Page {
            rows: u32::try_from(rows.clamp(1, 6)).unwrap_or(6),
            title: text::colored(title),
            slots: Vec::new(),
            actions: Vec::new(),
            free: Vec::new(),
            accepts: None,
            shift_in: false,
            on_change: None,
            on_close: None,
            gives_back: false,
        }
    }

    /// The number of rows.
    #[must_use]
    pub fn rows(&self) -> u32 {
        self.rows
    }

    /// Fills the background from a `mask` section: `materials` (or `items`) and a `pattern` of
    /// nine digits per row, 0 for nothing.
    pub fn mask(&mut self, mask: &Node, items: &CustomItems) {
        let materials = if mask.has("materials") { mask.get("materials") } else { mask.get("items") };
        let stacks: Vec<Option<ItemStack>> = materials
            .strings()
            .iter()
            .map(|m| {
                let stack = ItemSpec::parse(m).ok()?.build(items)?;
                stack.with(&ItemMeta::new().hide_tooltip()).ok()
            })
            .collect();
        for (row, line) in (0u32..self.rows).zip(mask.get("pattern").strings()) {
            for (column, c) in (0u32..9).zip(line.chars()) {
                let Some(index) = c.to_digit(10).filter(|d| *d > 0) else {
                    continue;
                };
                if let Some(Some(stack)) = stacks.get(index as usize - 1)
                    && let Ok(copy) = stack.try_clone()
                {
                    self.slots.push((row * 9 + column, copy));
                }
            }
        }
    }

    /// Puts an item without an action.
    pub fn set(&mut self, slot: u32, stack: ItemStack) {
        if slot < self.rows * 9 {
            self.slots.retain(|(s, _)| *s != slot);
            self.actions.retain(|(s, _)| *s != slot);
            self.slots.push((slot, stack));
        }
    }

    /// Puts a button.
    pub fn button(
        &mut self,
        slot: u32,
        stack: ItemStack,
        action: impl Fn(&Ctx<'_>, Uuid, Click) -> Result<()> + Send + Sync + 'static,
    ) {
        self.set(slot, stack);
        self.action(slot, action);
    }

    /// Runs something when a slot is clicked, whatever it shows.
    pub fn action(
        &mut self,
        slot: u32,
        action: impl Fn(&Ctx<'_>, Uuid, Click) -> Result<()> + Send + Sync + 'static,
    ) {
        if slot < self.rows * 9 {
            self.actions.push((slot, Arc::new(action)));
        }
    }

    /// Lets players put items into and take them out of a slot. The items are handed to
    /// [`on_close`](Self::on_close) in slot order.
    pub fn free(&mut self, slot: u32) {
        if slot < self.rows * 9 && !self.free.contains(&slot) {
            self.free.push(slot);
        }
    }

    /// Only stacks this accepts may be put into free slots.
    pub fn accepts(
        &mut self,
        f: impl Fn(&Ctx<'_>, soulshale_plugin::abi::ItemStack) -> bool + Send + Sync + 'static,
    ) {
        self.accepts = Some(Arc::new(f));
    }

    /// Lets a shift click move items from the inventory into free slots although other slots are
    /// locked. Every locked slot must show an item then: what lands in an empty one is lost.
    pub fn shift_in(&mut self) {
        self.shift_in = true;
    }

    /// Runs after a click may have changed the free slots, before anything can save the player,
    /// with what [`on_close`](Self::on_close) gets. Whoever stores the items here loses and
    /// doubles nothing when the server dies with the menu open.
    pub fn on_change(
        &mut self,
        f: impl Fn(&Ctx<'_>, Uuid, &[ItemStack]) -> Result<()> + Send + Sync + 'static,
    ) {
        self.on_change = Some(Arc::new(f));
    }

    /// What lies in the free slots when the menu closes goes back to the player.
    pub fn give_back(&mut self) {
        self.gives_back = true;
    }

    /// Runs when the menu closes, with the content of the free slots in the order they were
    /// freed (empty stacks included).
    pub fn on_close(
        &mut self,
        f: impl Fn(&Ctx<'_>, Uuid, &[ItemStack]) -> Result<()> + Send + Sync + 'static,
    ) {
        self.on_close = Some(Arc::new(f));
    }
}

/// The slot of a configured `row` and `column`, both from 1.
#[must_use]
pub fn slot_at(row: i64, column: i64) -> Option<u32> {
    if !(1..=6).contains(&row) || !(1..=9).contains(&column) {
        return None;
    }
    u32::try_from((row - 1) * 9 + column - 1).ok()
}

/// A configured item: `item`, `name`, `lore` with `%name%` filled in.
#[must_use]
pub fn icon(
    node: &Node,
    items: &CustomItems,
    mut fill: impl FnMut(&str) -> Option<String>,
) -> Option<ItemStack> {
    let spec = node.get("item").text().or_else(|| node.get("material").text())?;
    let stack = ItemSpec::parse(&spec).ok()?.build(items)?;
    let mut meta = ItemMeta::new();
    if let Some(name) = node.get("name").text() {
        meta = meta.name(text::item(&text::fill(&name, &mut fill)));
    }
    if node.has("lore") {
        let lines = node.get("lore").strings();
        meta = meta.lore(lines.iter().map(|l| text::item(&text::fill(l, &mut fill))));
    }
    stack.with(&meta).ok()
}

/// The open menus of every player.
#[derive(Default)]
pub struct Menus {
    open: Mutex<FastMap<Id, Arc<Session>>>,
    count: AtomicUsize,
    handlers: Mutex<Vec<Subscription>>,
}

impl Menus {
    /// Registers the click, drag and close handlers, resting until a menu opens.
    pub fn register<P: ConcurrentPlugin>(load: &mut Load<P, Concurrent>, menus: &Arc<Menus>) -> Result<()> {
        let (a, b, c) = (Arc::clone(menus), Arc::clone(menus), Arc::clone(menus));
        let subs = [
            load.on::<event::InventoryClick>().handle(move |_, ctx, e| a.click(ctx, e))?,
            load.on::<event::InventoryDrag>().handle(move |_, ctx, e| b.drag(ctx, e))?,
            load.on::<event::InventoryClose>().nested().handle(move |_, ctx, e| c.close(ctx, e))?,
        ];
        lock(&menus.handlers).extend(subs);
        menus.arm();
        Ok(())
    }

    /// Lets the handlers work while a menu is open. The count is read under the lock, so of two
    /// worlds that open and close at the same time the later call sees both changes; an open menu
    /// without handlers would give its icons away.
    fn arm(&self) {
        let handlers = lock(&self.handlers);
        let on = self.count.load(Ordering::Acquire) > 0;
        for sub in handlers.iter() {
            let _ = raw::events::set_armed(sub.0, on);
        }
    }

    fn insert(&self, player: Uuid, session: Session) {
        {
            let mut open = lock(&self.open);
            open.insert(id(player), Arc::new(session));
            self.count.store(open.len(), Ordering::Release);
        }
        self.arm();
    }

    /// Ends the session of a player, if it is that of the menu `container` or for any menu.
    fn remove(&self, player: Uuid, container: Option<u32>) -> Option<Arc<Session>> {
        let session = {
            let mut open = lock(&self.open);
            let key = id(player);
            if container.is_some_and(|c| open.get(&key).is_some_and(|s| s.container != c)) {
                return None;
            }
            let session = open.remove(&key)?;
            self.count.store(open.len(), Ordering::Release);
            session
        };
        self.arm();
        Some(session)
    }

    /// Opens a page for a player, replacing an open one, once the current event is over: a menu
    /// that opened later than its session began would be closed together with the old one.
    pub fn open(self: &Arc<Self>, _ctx: &Ctx<'_>, player: Uuid, page: Page) -> Result<()> {
        let menus = Arc::clone(self);
        scheduler::run_on(Owner::of_entity(player), 0, move |ctx| menus.open_now(ctx, player, page))
            .map(|_| ())
    }

    /// [`open`](Self::open) for a page that shows items it keeps: the open menu is closed first,
    /// so that `build` finds what the player put into it.
    pub fn open_fresh(
        self: &Arc<Self>,
        player: Uuid,
        build: impl FnOnce(&Ctx<'_>) -> Result<Page> + Send + 'static,
    ) -> Result<()> {
        let menus = Arc::clone(self);
        scheduler::run_on(Owner::of_entity(player), 0, move |ctx| {
            menus.end(ctx, player)?;
            let page = build(ctx)?;
            menus.open_now(ctx, player, page)
        })
        .map(|_| ())
    }

    /// Closes the menu of a player, if it is one of ours, and hands its items over.
    pub fn end(&self, ctx: &Ctx<'_>, player: Uuid) -> Result<()> {
        let Some(session) = self.remove(player, None) else {
            return Ok(());
        };
        let handed = session.end(ctx, player, false);
        ctx.player(player).close_menu()?;
        handed
    }

    /// Closes every menu, when the plugin stops: without its handlers an open menu would give
    /// its icons away.
    pub fn close_all(&self, ctx: &Ctx<'_>) {
        let players: Vec<Id> = lock(&self.open).keys().copied().collect();
        for player in players {
            if let Err(e) = self.end(ctx, Uuid::from_u128(player)) {
                util::failed("closing a menu", &e);
            }
        }
    }

    fn open_now(&self, ctx: &Ctx<'_>, player: Uuid, page: Page) -> Result<()> {
        let top = page.rows * 9;
        let locked = page.free.iter().fold(LockedSlots::top(top), |l, s| l.unlock(*s));
        let mut menu = Menu::chest(page.rows, page.title);
        for (slot, stack) in page.slots {
            menu = menu.set(slot, stack);
        }
        // This closes the old menu, whose close handler ends the old session. No click can come
        // before the new one begins: the player's world is busy with this call.
        let container = ctx.player(player).open(&menu)?;
        self.insert(
            player,
            Session {
                container,
                locked,
                top,
                actions: page.actions,
                free: page.free,
                accepts: page.accepts,
                shift_in: page.shift_in,
                on_change: page.on_change,
                changed: AtomicBool::new(false),
                on_close: page.on_close,
                gives_back: page.gives_back,
            },
        );
        Ok(())
    }

    fn session(&self, player: Uuid) -> Option<Arc<Session>> {
        if self.count.load(Ordering::Acquire) == 0 {
            return None;
        }
        lock(&self.open).get(&id(player)).cloned()
    }

    /// Forgets a player who left.
    pub fn forget(&self, player: Uuid) {
        self.remove(player, None);
    }
}
