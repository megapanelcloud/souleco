//! The menu with all items: folders first, then their items, page by page.

use crate::core::i18n::{self, Language};
use std::sync::Arc;

use soulshale_plugin::abi::players::sound_source;
use soulshale_plugin::prelude::*;

use crate::core::gui::{Click, Page, icon, slot_at};
use crate::core::lookup::{ITEM_KEY, ItemSpec};
use crate::core::text::fill_with;
use crate::core::yaml::Node;
use crate::items::definition::Item;
use crate::items::update::REV_KEY;
use crate::items::{Items, Loaded};

/// Who may take items out of the menu.
pub const GIVE: &str = "ecoitems.command.give";

/// The settings of the menu and what it shows.
#[derive(Default)]
pub struct Browser {
    config: Node,
    /// The folders by name with their items by id.
    folders: Vec<Folder>,
}

struct Folder {
    name: String,
    items: Vec<Box<str>>,
}

impl Browser {
    /// Sorts the items into folders.
    pub fn new(config: &Node, items: &[Arc<Item>], notes: &mut Vec<String>) -> Browser {
        if !config.get("custom-slots").list().is_empty() {
            notes.push(
                "items/config.yml: `items-gui.custom-slots` is not supported and has no effect".to_owned(),
            );
        }
        let mut folders: Vec<Folder> = Vec::new();
        for item in items.iter().filter(|i| i.in_gui) {
            let name = match folder_name(&item.folder) {
                name if name.is_empty() => config.str_or("root-category-name", "Other"),
                name => name,
            };
            match folders.iter_mut().find(|f| f.name == name) {
                Some(folder) => folder.items.push(item.id.clone()),
                None => folders.push(Folder { name, items: vec![item.id.clone()] }),
            }
        }
        folders.sort_by(|a, b| a.name.cmp(&b.name));
        for folder in &mut folders {
            folder.items.sort();
        }
        Browser { config: config.clone(), folders }
    }
}

/// `tools/enchanted_items` becomes `Enchanted Items`.
fn folder_name(folder: &str) -> String {
    let last = folder.rsplit(['/', '\\']).next().unwrap_or("");
    let words = last.split(['_', '-', ' ']).filter(|w| !w.is_empty()).map(|word| {
        let mut chars = word.chars();
        chars.next().map_or_else(String::new, |c| c.to_uppercase().chain(chars).collect())
    });
    words.collect::<Vec<String>>().join(" ")
}

/// What an open page shows.
#[derive(Clone, Copy)]
struct View {
    /// The folder, `None` for the list of folders.
    folder: Option<usize>,
    page: usize,
}

impl Items {
    /// Opens the menu for a player.
    pub(super) fn browse(self: &Arc<Self>, ctx: &Ctx<'_>, player: Uuid) -> Result<()> {
        let one = self.loaded().browser.folders.len() <= 1;
        self.show(ctx, player, View { folder: one.then_some(0), page: 0 })
    }

    fn show(self: &Arc<Self>, ctx: &Ctx<'_>, player: Uuid, view: View) -> Result<()> {
        // A reload may have changed everything since the last page.
        let loaded = self.loaded();
        let browser = &loaded.browser;
        let language = i18n::of(player);
        let config = &language.node(&browser.config);
        let folder = view.folder.and_then(|f| browser.folders.get(f));
        let category = folder.map(|f| language.tr(&f.name)).unwrap_or_default();
        let count = folder
            .map_or_else(|| if view.folder.is_none() { browser.folders.len() } else { 0 }, |f| f.items.len());
        let area = area(config);
        let pages = count.div_ceil(area.len().max(1)).max(1);
        let index = view.page.min(pages - 1);
        let (shown, all) = ((index + 1).to_string(), pages.to_string());
        let mut values = vec![("page", shown.as_str()), ("max_page", all.as_str())];
        let flat = browser.folders.len() <= 1;
        let title = match folder {
            Some(_) if !flat => {
                values.push(("category", &category));
                config.str_or("category-title", "")
            }
            _ => config.str_or("title", ""),
        };
        let mut page = Page::new(config.i64_or("rows", 6), &fill_with(&title, &values));
        let known = &self.engine.items;
        page.mask(config.get("mask"), known);
        let empty = ItemSpec::parse(&config.str_or("empty-item", "air")).ok().and_then(|s| s.build(known));
        for (at, slot) in (index * area.len()..).zip(&area) {
            let done = match (folder, view.folder) {
                (Some(folder), _) => {
                    self.item_button(&mut page, *slot, &loaded, folder.items.get(at).map(|id| &**id))
                }
                (None, None) => self.folder_button(&mut page, *slot, &loaded, at, language),
                _ => false,
            };
            if !done && let Some(empty) = empty.as_ref().filter(|e| !e.is_empty()) {
                page.set(*slot, empty.try_clone()?);
            }
        }
        if !flat && folder.is_some() {
            self.button(&mut page, config.get("back-button"), config, Some(View { folder: None, page: 0 }));
        }
        if index > 0 {
            let to = View { page: index - 1, ..view };
            self.button(&mut page, config.get("page-change.backwards"), config, Some(to));
        }
        if index + 1 < pages {
            let to = View { page: index + 1, ..view };
            self.button(&mut page, config.get("page-change.forwards"), config, Some(to));
        }
        self.button(&mut page, config.get("close-button"), config, None);
        self.engine.menus.open(ctx, player, page)
    }

    /// An item. A click gives one to those who may give items, as in creative mode.
    fn item_button(self: &Arc<Self>, page: &mut Page, slot: u32, loaded: &Loaded, id: Option<&str>) -> bool {
        let Some(item) = id.and_then(|id| loaded.stock.get(id)) else {
            return false;
        };
        let (items, id) = (Arc::clone(self), item.id.clone());
        let Ok(stack) = item.stack.try_clone() else {
            return false;
        };
        page.button(slot, bare(stack), move |ctx, player, click| {
            if click != Click::Left || !Player::new(player).has_permission(GIVE)? {
                return Ok(());
            }
            match items.loaded().stock.get(&id) {
                Some(item) => ctx.player(player).give(&item.stack),
                None => Ok(()),
            }
        });
        true
    }

    fn folder_button(
        self: &Arc<Self>,
        page: &mut Page,
        slot: u32,
        loaded: &Loaded,
        at: usize,
        language: Language,
    ) -> bool {
        let browser = &loaded.browser;
        let Some(folder) = browser.folders.get(at) else {
            return false;
        };
        let first = folder.items.first().and_then(|id| loaded.stock.get(id));
        let Some(stack) = first.and_then(|i| i.stack.try_clone().ok()) else {
            return false;
        };
        let count = folder.items.len().to_string();
        let category = language.tr(&folder.name);
        let values = [("category", category.as_str()), ("count", count.as_str())];
        let node = language.node(browser.config.get("category-item"));
        let mut lore = node.get("lore").strings();
        lore.extend([String::new(), language.tr("&eClick to open")]);
        let meta = ItemMeta::new()
            .name(crate::core::text::item(&fill_with(&node.str_or("name", "%category%"), &values)))
            .lore(lore.iter().map(|l| crate::core::text::item(&fill_with(l, &values))));
        let Ok(stack) = bare(stack).with(&meta) else {
            return false;
        };
        let (items, sound) = (Arc::clone(self), Sound::of(&browser.config));
        page.button(slot, stack, move |ctx, player, _| {
            sound.play(ctx, player);
            items.show(ctx, player, View { folder: Some(at), page: 0 })
        });
        true
    }

    /// A configured button that shows another page or closes the menu.
    fn button(self: &Arc<Self>, page: &mut Page, node: &Node, config: &Node, to: Option<View>) {
        if !node.bool_or("enabled", true) {
            return;
        }
        let Some(stack) = icon(node, &self.engine.items, |_| None) else {
            return;
        };
        let places = node.get("locations").list();
        let places = if places.is_empty() { std::slice::from_ref(node) } else { places };
        for place in places {
            let Some(slot) = slot_at(place.i64_or("row", 0), place.i64_or("column", 0)) else {
                continue;
            };
            let Ok(stack) = stack.try_clone() else {
                continue;
            };
            let (items, sound) = (Arc::clone(self), Sound::of(config));
            page.button(slot, stack, move |ctx, player, _| match to {
                Some(view) => {
                    sound.play(ctx, player);
                    items.show(ctx, player, view)
                }
                None => ctx.player(player).menu().close(),
            });
        }
    }
}

/// An icon is not the item: should one ever get out of the menu, it is an ordinary stack.
fn bare(stack: ItemStack) -> ItemStack {
    let _ = stack.remove_data(ITEM_KEY);
    let _ = stack.remove_data(REV_KEY);
    stack
}

/// The slots items are shown in.
fn area(config: &Node) -> Vec<u32> {
    let get = |name: &str, default: i64| config.i64_or(&format!("item-area.{name}"), default).clamp(1, 9);
    let (width, height, row, column) = (get("width", 7), get("height", 4), get("row", 2), get("column", 2));
    let rows = config.i64_or("rows", 6).clamp(1, 6);
    (row..row + height)
        .filter(|r| *r <= rows)
        .flat_map(|r| (column..column + width).filter_map(move |c| slot_at(r, c)))
        .collect()
}

/// The sound of turning a page.
#[derive(Clone)]
struct Sound(Option<(String, f32, f32)>);

impl Sound {
    #[allow(clippy::cast_possible_truncation, reason = "a small number")]
    fn of(config: &Node) -> Sound {
        let node = config.get("page-change.sound");
        Sound(node.bool_or("enabled", true).then(|| {
            let number = |name: &str| node.f64_or(name, 1.0).clamp(0.0, 10.0) as f32;
            (node.str_or("sound", "ui.button.click"), number("volume"), number("pitch"))
        }))
    }

    fn play(&self, ctx: &Ctx<'_>, player: Uuid) {
        if let Some((sound, volume, pitch)) = &self.0
            && let Ok(at) = ctx.entity(player).location()
        {
            let _ = Player::new(player).sound(sound, sound_source::MASTER, at.pos, *volume, *pitch);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_folders() {
        assert_eq!(folder_name("tools/enchanted_items"), "Enchanted Items");
        assert_eq!(folder_name("my-swords"), "My Swords");
        assert_eq!(folder_name(""), "");
    }

    #[test]
    fn lays_out_the_items() {
        let slots = area(&Node::Null);
        assert_eq!((slots.len(), slots[0], slots[27]), (28, 10, 43));
        let node = Node::parse("rows: 3\nitem-area: {width: 9, height: 4, row: 2, column: 2}").unwrap();
        // Two rows are left, and the last column is over the edge.
        assert_eq!(area(&node).len(), 16);
    }
}
