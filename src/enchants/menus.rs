//! The menus: every enchantment, or those that fit an item, and the page about one of them.

use crate::core::i18n::{self, Language};
use std::sync::{Arc, Mutex};

use soulshale_plugin::prelude::*;

use crate::core::gui::{Page, icon, slot_at};
use crate::core::lookup::{CustomItems, ItemSpec};
use crate::core::text;
use crate::core::util::lock;
use crate::core::yaml::Node;
use crate::enchants::defs::Enchant;
use crate::enchants::{Enchants, Live, item};
use crate::engine::effects::world::{play_sound, sound_id};

/// The longest line of a configured `word-wrap`; 0 for no limit.
pub fn width(config: &Node, path: &str) -> usize {
    usize::try_from(config.i64_or(path, 32)).unwrap_or(0)
}

/// Breaks a line at spaces so that no line shows more than `width` characters; colour codes go on
/// in the next line.
pub fn wrap(line: &str, width: usize) -> Vec<String> {
    if width == 0 || text::plain(line).chars().count() <= width {
        return vec![line.to_owned()];
    }
    let (mut out, mut current, mut length) = (Vec::new(), String::new(), 0);
    let mut codes = String::new();
    for word in line.split(' ') {
        let letters = text::plain(word).chars().count();
        if length > 0 && length + 1 + letters > width {
            out.push(std::mem::replace(&mut current, codes.clone()));
            length = 0;
        }
        if length > 0 {
            current.push(' ');
            length += 1;
        }
        current.push_str(word);
        length += letters;
        keep_codes(&mut codes, word);
    }
    out.push(current);
    out
}

/// Adds the colour codes of a word to those that still hold.
fn keep_codes(codes: &mut String, word: &str) {
    let mut rest = word;
    while let Some(at) = rest.find('&') {
        let tail = &rest[at + 1..];
        let code = match tail.chars().next().map(|c| c.to_ascii_lowercase()) {
            Some('#') => tail.get(..7),
            Some('0'..='9' | 'a'..='f' | 'r') => {
                codes.clear();
                tail.get(..1)
            }
            Some('k'..='o') => tail.get(..1),
            _ => None,
        };
        if let Some(code) = code {
            if code.starts_with('#') {
                codes.clear();
            }
            codes.push('&');
            codes.push_str(code);
        }
        rest = tail;
    }
}

/// The description in lines, in a colour of its own around the values.
pub fn description(
    e: &Enchant,
    language: Language,
    level: u32,
    player: Option<Uuid>,
    format: &str,
    width: usize,
) -> Vec<String> {
    let text = e.describe(language, level, player).replace("&r", format);
    wrap(&format!("{format}{text}"), width)
}

/// The slots of a configured item: its `locations`, or its `row` and `column`.
fn slots(node: &Node) -> Vec<u32> {
    let one = |n: &Node| slot_at(n.i64_or("row", 0), n.i64_or("column", 0));
    let many: Vec<u32> = node.get("locations").list().iter().filter_map(one).collect();
    if many.is_empty() { one(node).into_iter().collect() } else { many }
}

/// What an open menu shows.
struct View {
    page: usize,
    list: Vec<Arc<Enchant>>,
    item: bool,
}

/// The configured places of the menu.
struct Layout {
    area: Vec<u32>,
    /// The slots of the page buttons and how they look: back, forward; active and not.
    turn: [(Vec<u32>, Option<ItemStack>, Option<ItemStack>); 2],
    empty: Option<ItemStack>,
    title: String,
    sound: Option<(String, f32, f32)>,
}

impl Layout {
    fn read(gui: &Node, items: &CustomItems) -> Layout {
        let build = |node: &Node| ItemSpec::parse(&node.text()?).ok()?.build(items);
        let turn = |name: &str| {
            let node = gui.get("page-change").get(name);
            (slots(node), build(node.get("item")), build(node.get("item-inactive")))
        };
        let area = gui.get("enchant-area");
        let (row, column) = (area.i64_or("row", 3), area.i64_or("column", 2));
        let (rows, columns) = (area.i64_or("height", 3).clamp(1, 6), area.i64_or("width", 7).clamp(1, 9));
        let places = (row..row + rows).flat_map(|r| (column..column + columns).map(move |c| slot_at(r, c)));
        let last = gui.i64_or("rows", 6).clamp(1, 6) * 9;
        let sound = gui.get("page-change.sound");
        #[allow(clippy::cast_possible_truncation, reason = "a volume and a pitch")]
        let sound = sound
            .bool_or("enabled", true)
            .then(|| {
                let id = sound_id(&sound.str_or("sound", "ui.button.click"))?;
                Some((id, sound.f64_or("volume", 1.0) as f32, sound.f64_or("pitch", 1.0) as f32))
            })
            .flatten();
        Layout {
            area: places.flatten().filter(|s| i64::from(*s) < last).collect(),
            turn: [turn("backwards"), turn("forwards")],
            empty: build(gui.get("empty-item")),
            title: gui.str_or("title", "Enchantments &7(%page%/%max_page%)"),
            sound,
        }
    }

    fn pages(&self, count: usize) -> usize {
        count.div_ceil(self.area.len().max(1)).max(1)
    }

    fn title(&self, view: &View) -> String {
        let (page, pages) = ((view.page + 1).to_string(), self.pages(view.list.len()).to_string());
        text::fill_with(&self.title, &[("page", &page), ("max_page", &pages)])
    }
}

impl Enchants {
    /// What the menu lists: everything a player may see, or what can be put on an item.
    fn listed(live: &Live, stack: &ItemStack, hidden: bool, language: Language) -> Vec<Arc<Enchant>> {
        let vanilla = live.config.bool_or("enchant-gui.show-vanilla", true);
        let has = item::read(stack);
        let shown = |e: &&Arc<Enchant>| {
            (e.own || vanilla)
                && (hidden || !e.hidden)
                && (stack.is_empty()
                    || (has.iter().all(|(k, _)| *k != e.key) && live.applies(e, stack, &has)))
        };
        let mut list: Vec<_> = live.book.all.iter().filter(shown).cloned().collect();
        list.sort_by_cached_key(|e| text::plain(&language.tr(&e.name)).to_lowercase());
        list
    }

    /// Whether a player may see hidden enchantments.
    pub(super) fn sees_hidden(player: Uuid) -> bool {
        Player::new(player).has_permission("ecoenchants.seehidden").unwrap_or(false)
    }

    /// The icon of an enchantment with everything about it; `more` says that a click shows the
    /// page about it.
    fn icon(&self, live: &Live, e: &Enchant, level: u32, player: Uuid, more: bool) -> Result<ItemStack> {
        let language = i18n::of(player);
        let node = live.config.get("enchantinfo.item");
        let width = width(node, "word-wrap");
        let mut lore = description(e, language, level, Some(player), "&f", width);
        for line in self.about(live, language, e, &node.get("lore").strings()) {
            lore.extend(wrap(&line, width));
        }
        if more {
            lore.extend([String::new(), language.tr("&eClick for details")]);
        }
        let mut meta = ItemMeta::new()
            .name(text::item(&e.title_in(language, level)))
            .lore(lore.iter().map(|l| text::item(l)))
            .hide("minecraft:stored_enchantments");
        if live.knows(e) {
            meta = meta.store_enchant(&e.key, level);
        }
        ItemStack::of("minecraft:enchanted_book", 1)?.with(&meta)
    }

    /// The level a page shows when none was asked for.
    fn shown_level(live: &Live, e: &Enchant) -> u32 {
        let highest = live.config.bool_or("enchantinfo.item.show-max-level", true);
        if highest { live.max_level(e).max(1) } else { 1 }
    }

    /// Opens the page about one enchantment.
    pub(super) fn open_info(
        &self,
        ctx: &Ctx<'_>,
        player: Uuid,
        e: &Enchant,
        level: Option<u32>,
    ) -> Result<()> {
        let live = self.live();
        let level =
            level.map_or_else(|| Self::shown_level(&live, e), |l| l.clamp(1, live.max_level(e).max(1)));
        let language = i18n::of(player);
        let gui = live.config.get("enchantinfo");
        let mut page = Page::new(gui.i64_or("rows", 3), &e.title_in(language, level));
        page.mask(gui.get("mask"), &self.engine.items);
        // Closing stands in the middle of the last row, unless the page shows the item there.
        let close = page.rows() * 9 - 5;
        let taken = slots(gui.get("item"));
        if !taken.contains(&close) {
            let meta = ItemMeta::new().name(text::item(&language.tr("&cClose")));
            page.button(close, ItemStack::of("minecraft:barrier", 1)?.with(&meta)?, |_, player, _| {
                scheduler::run_on(Owner::of_entity(player), 0, move |ctx| ctx.player(player).close_menu())
                    .map(|_| ())
            });
        }
        for slot in taken {
            page.set(slot, self.icon(&live, e, level, player, false)?);
        }
        self.engine.menus.open(ctx, player, page)
    }

    /// Opens the menu of all enchantments.
    pub(super) fn open_gui(self: &Arc<Self>, ctx: &Ctx<'_>, player: Uuid) -> Result<()> {
        let live = self.live();
        let language = i18n::of(player);
        let gui = &language.node(live.config.get("enchant-gui"));
        let layout = Arc::new(Layout::read(gui, &self.engine.items));
        let nothing = ItemStack::of("minecraft:air", 1)?;
        let list = Self::listed(&live, &nothing, Self::sees_hidden(player), language);
        let view = View { page: 0, list, item: false };
        let mut page = Page::new(gui.i64_or("rows", 6), &layout.title(&view));
        page.mask(gui.get("mask"), &self.engine.items);
        let info = gui.get("info");
        for slot in slots(info) {
            if let Some(stack) = icon(info, &self.engine.items, |_| None) {
                page.set(slot, stack);
            }
        }
        let close = gui.get("close-button");
        if close.bool_or("enabled", false) {
            for slot in slots(close) {
                if let Some(stack) = icon(close, &self.engine.items, |_| None) {
                    page.button(slot, stack, |_, player, _| {
                        scheduler::run_on(Owner::of_entity(player), 0, move |ctx| {
                            ctx.player(player).close_menu()
                        })
                        .map(|_| ())
                    });
                }
            }
        }
        let stacks = self.stacks(&live, &layout, &view, player)?;
        let view = Arc::new(Mutex::new(view));
        for (slot, stack) in stacks {
            let place = layout.area.iter().position(|s| *s == slot);
            let by = if layout.turn[1].0.contains(&slot) { 1isize } else { -1 };
            let (module, layout, view) = (Arc::clone(self), Arc::clone(&layout), Arc::clone(&view));
            page.button(slot, stack, move |ctx, player, _| {
                let Some(place) = place else {
                    return module.turn(ctx, player, &layout, &view, by);
                };
                let chosen = {
                    let view = lock(&view);
                    view.list.get(view.page * layout.area.len() + place).cloned()
                };
                chosen.map_or(Ok(()), |e| module.open_info(ctx, player, &e, None))
            });
        }
        if let Some(slot) = slot_at(gui.i64_or("item-row", 1), gui.i64_or("item-column", 5)) {
            page.free(slot);
            page.give_back();
        }
        let module = Arc::clone(self);
        page.on_change(move |ctx, player, stacks| {
            let Some(stack) = stacks.first() else {
                return Ok(());
            };
            let live = module.live();
            // A book is an enchanted one to be: it fits nothing, so it shows everything.
            let filter = !stack.is_empty() && stack.kind()?.name()? != "minecraft:book";
            let shown = if filter { stack } else { &nothing };
            let list = Self::listed(&live, shown, Self::sees_hidden(player), language);
            let changed = {
                let mut view = lock(&view);
                let same =
                    view.list.len() == list.len() && view.list.iter().zip(&list).all(|(a, b)| a.key == b.key);
                if view.item != filter {
                    view.page = 0;
                }
                view.item = filter;
                view.page = view.page.min(layout.pages(list.len()) - 1);
                view.list = list;
                !same
            };
            if changed { module.show(ctx, player, &layout, &view) } else { Ok(()) }
        });
        self.engine.menus.open(ctx, player, page)
    }

    /// The icons of the current page and its buttons.
    fn stacks(
        &self,
        live: &Live,
        layout: &Layout,
        view: &View,
        player: Uuid,
    ) -> Result<Vec<(u32, ItemStack)>> {
        let mut out = Vec::new();
        let first = view.page * layout.area.len();
        for (i, slot) in layout.area.iter().enumerate() {
            let stack = match (view.list.get(first + i), &layout.empty) {
                (Some(e), _) => self.icon(live, e, Self::shown_level(live, e), player, true)?,
                (None, Some(empty)) => empty.try_clone()?,
                (None, None) => ItemStack::of("minecraft:air", 1)?,
            };
            out.push((*slot, stack));
        }
        let more = [view.page > 0, view.page + 1 < layout.pages(view.list.len())];
        for ((slots, active, inactive), more) in layout.turn.iter().zip(more) {
            for slot in slots {
                let stack = match if more { active } else { inactive } {
                    Some(stack) => stack.try_clone()?,
                    None => ItemStack::of("minecraft:air", 1)?,
                };
                out.push((*slot, stack));
            }
        }
        Ok(out)
    }

    /// Turns the page.
    fn turn(
        &self,
        ctx: &Ctx<'_>,
        player: Uuid,
        layout: &Layout,
        view: &Mutex<View>,
        by: isize,
    ) -> Result<()> {
        {
            let mut view = lock(view);
            let Some(page) = view.page.checked_add_signed(by) else {
                return Ok(());
            };
            if page >= layout.pages(view.list.len()) {
                return Ok(());
            }
            view.page = page;
        }
        if let Some((sound, volume, pitch)) = &layout.sound {
            let at = ctx.entity(player).location()?;
            let _ = play_sound(at.world, at.pos, sound, *volume, *pitch);
        }
        self.show(ctx, player, layout, view)
    }

    /// Shows what the view says in the open menu.
    fn show(&self, ctx: &Ctx<'_>, player: Uuid, layout: &Layout, view: &Mutex<View>) -> Result<()> {
        let live = self.live();
        let view = {
            let view = lock(view);
            View { page: view.page, list: view.list.clone(), item: view.item }
        };
        let menu = ctx.player(player).menu();
        for (slot, stack) in self.stacks(&live, layout, &view, player)? {
            menu.set_slot(slot, &stack)?;
        }
        menu.set_title(&text::colored(&layout.title(&view)))
    }
}

/// Gives a player a stack, on the ground if there is no room.
pub fn give(player: Uuid, stack: ItemStack) -> Result<()> {
    scheduler::run_on(Owner::of_entity(player), 0, move |ctx| ctx.player(player).give(&stack)).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wraps_with_colours() {
        assert_eq!(wrap("&fshort", 32), ["&fshort"]);
        assert_eq!(wrap("&fone two &athree four&f five", 9), ["&fone two", "&f&athree", "&afour&f five"]);
        assert_eq!(wrap("a very long line without end", 0).len(), 1);
        let mut codes = "&f&l".to_owned();
        keep_codes(&mut codes, "x&ny");
        assert_eq!(codes, "&f&l&n");
        keep_codes(&mut codes, "&#ff0000z&o");
        assert_eq!(codes, "&#ff0000&o");
    }
}
