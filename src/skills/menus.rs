//! The menus: skills, the levels of a skill, stats. A menu is built when it opens and costs
//! nothing afterwards.

use crate::core::i18n;
use std::sync::Arc;

use soulshale_plugin::prelude::*;
use soulshale_plugin::{Profile, Sender};

use crate::core::expr::Num;
use crate::core::gui::{Click, Page};
use crate::core::lookup::ItemSpec;
use crate::core::text;
use crate::core::util::nice;
use crate::core::yaml::Node;
use crate::skills::Skills;
use crate::skills::config::{Config, Skill, places};
use crate::skills::data::Progress;
use crate::skills::store::PlayerData;

mod viewer;

use viewer::Viewer;
use viewer::progression;
use viewer::wrap;

/// The order of the slots in `progression-slots.pattern`.
const ORDER: &str = "123456789abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ";

impl Skills {
    fn viewer(self: &Arc<Self>, player: Uuid) -> Option<Viewer<'_>> {
        let data = self.store.get(player).filter(|d| d.values(|_| ()).is_some());
        let Some(data) = data else {
            self.lang.send(player, "still-loading", &[]);
            return None;
        };
        let name = Player::new(player).name().unwrap_or_default();
        let language = i18n::of(player);
        Some(Viewer { skills: self, config: self.config(), data, player, name, language })
    }

    /// Opens the menu of all skills.
    pub fn open_skills(self: &Arc<Self>, ctx: &Ctx<'_>, player: Uuid) -> Result<()> {
        let Some(v) = self.viewer(player) else {
            return Ok(());
        };
        let gui = &v.language.node(v.config.node.get("gui"));
        let title = self.lang.word(v.language, "menu.title", &[]);
        let mut page = Page::new(gui.i64_or("rows", 6), &v.line(&title));
        page.mask(gui.get("mask"), &self.engine.items);
        let info = gui.get("player-info");
        for slot in places(info, "location") {
            if let Some(head) = v.head(true) {
                let skills = Arc::clone(self);
                page.button(slot, head, move |ctx, player, _| skills.open_stats(ctx, player));
            }
        }
        let icon = gui.get("skill-icon");
        for skill in v.config.skills().filter(|s| !s.place.slots.is_empty()) {
            let level = v.progress(skill).level;
            for slot in &skill.place.slots {
                if skill.is_known(level) {
                    let name = v.skill_line(skill, level, &icon.str_or("name", "%skill%"));
                    let lore = v.about(skill, level, &icon.get("lore").strings());
                    let Some(stack) = v.stack(&skill.place.icon, Some(&name), &lore) else { continue };
                    let (skills, id) = (Arc::clone(self), skill.slot);
                    page.button(*slot, stack, move |ctx, player, _| {
                        skills.open_levels(ctx, player, id, None)
                    });
                } else {
                    let unknown = gui.get("unknown-skill-icon");
                    let name = unknown.str_or("name", "?");
                    let lore = unknown.get("lore").strings();
                    if let Some(stack) = v.stack(&unknown.str_or("icon", "barrier"), Some(&name), &lore) {
                        page.set(*slot, stack);
                    }
                }
            }
        }
        v.close(&mut page, gui.get("close"));
        v.custom(&mut page, gui.get("custom-slots"));
        self.engine.menus.open(ctx, player, page)
    }

    /// Opens the menu of stats.
    pub fn open_stats(self: &Arc<Self>, ctx: &Ctx<'_>, player: Uuid) -> Result<()> {
        let Some(v) = self.viewer(player) else {
            return Ok(());
        };
        let gui = &v.language.node(v.config.node.get("stats-gui"));
        let title = self.lang.word(v.language, "stats-gui.title", &[]);
        let mut page = Page::new(gui.i64_or("rows", 6), &v.line(&title));
        page.mask(gui.get("mask"), &self.engine.items);
        for slot in places(gui.get("player-info"), "location") {
            if let Some(head) = v.head(false) {
                page.set(slot, head);
            }
        }
        let icon = gui.get("stat-icon");
        let width = usize::try_from(icon.i64_or("line-wrap", 24)).unwrap_or(24).max(8);
        for stat in v.config.levels().filter(|l| l.stat) {
            let level = v.data.values(|d| d.total(stat.slot)).unwrap_or(0);
            let fill = |line: &str| {
                text::fill(line, |name| match name {
                    "stat" => Some(v.language.tr(&stat.name)),
                    "level" => Some(level.to_string()),
                    "level_numeral" => Some(crate::core::util::roman(i64::from(level))),
                    "description" => Some(stat.description.at(v.language, f64::from(level))),
                    _ => stat.description.value(name, f64::from(level)),
                })
            };
            let mut lore = Vec::new();
            for line in icon.get("lore").strings() {
                wrap(&v.line(&fill(&line)), width, &mut lore);
            }
            for slot in &stat.place.slots {
                if let Some(stack) =
                    v.stack(&stat.place.icon, Some(&fill(&icon.str_or("name", "%stat%"))), &lore)
                {
                    page.set(*slot, stack);
                }
            }
        }
        let skills = Arc::clone(self);
        v.button(&mut page, gui.get("back"), "arrow", move |ctx, player, _| skills.open_skills(ctx, player));
        v.close(&mut page, gui.get("close"));
        v.custom(&mut page, gui.get("custom-slots"));
        self.engine.menus.open(ctx, player, page)
    }

    /// Opens a page of the levels of a skill; without a number the one with the next level.
    pub fn open_levels(
        self: &Arc<Self>,
        ctx: &Ctx<'_>,
        player: Uuid,
        slot: usize,
        page: Option<usize>,
    ) -> Result<()> {
        let Some(v) = self.viewer(player) else {
            return Ok(());
        };
        let Some(skill) = v.config.skill(slot) else {
            return Ok(());
        };
        let gui = &v.language.node(v.config.node.get("level-gui"));
        let progression_node = gui.get("progression-slots");
        let slots = progression(&progression_node.get("pattern").strings());
        let now = v.progress(skill);
        let most = skill.curve.most() as usize;
        let per_page = slots.len().max(1);
        let pages = most.div_ceil(per_page).max(1);
        let shown = page.unwrap_or_else(|| (now.level as usize).div_ceil(per_page)).clamp(1, pages);
        let own = skill.level_title.as_deref().map(|t| v.language.tr(t));
        let title = own.unwrap_or_else(|| gui.str_or("title", "%skill%"));
        let title = text::fill(&title, |name| match name {
            "page" => Some(shown.to_string()),
            "max_page" => Some(pages.to_string()),
            _ => None,
        });
        let mut menu = Page::new(gui.i64_or("rows", 6), &v.line(&v.skill_line(skill, now.level, &title)));
        menu.mask(gui.get("mask"), &self.engine.items);
        let amount = progression_node.str_or("item-amount", "1");
        let amount = Num::parse(&amount).unwrap_or(Num::Const(1.0));
        let states = ["unlocked", "in-progress", "locked"].map(|key| progression_node.get(key));
        for (offset, place) in slots.iter().enumerate() {
            let level = (shown - 1) * per_page + offset + 1;
            if level > most {
                break;
            }
            let Ok(level) = u32::try_from(level) else { break };
            let [unlocked, next, locked] = states;
            let node = if level <= now.level {
                unlocked
            } else if level == now.level + 1 {
                next
            } else {
                locked
            };
            let name = v.skill_line(skill, level, &node.str_or("name", "%level%"));
            let lore = v.about(skill, level, &node.get("lore").strings());
            if let Some(stack) = v.stack(&node.str_or("item", "paper"), Some(&name), &lore) {
                #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "clamped")]
                let count = amount.at_level(f64::from(level)).clamp(1.0, 64.0) as u32;
                let _ = stack.set_count(count);
                menu.set(*place, stack);
            }
        }
        let turn = |to: usize| {
            let skills = Arc::clone(self);
            move |ctx: &Ctx<'_>, player: Uuid, _: Click| {
                if let Some(sound) = &skills.config().page_sound {
                    sound.play(Player::new(player));
                }
                skills.open_levels(ctx, player, slot, Some(to))
            }
        };
        let back = progression_node.get("prev-page");
        if shown > 1 {
            v.button(&mut menu, back, "arrow", turn(shown - 1));
        } else {
            let skills = Arc::clone(self);
            v.button(&mut menu, back, "arrow", move |ctx, player, _| skills.open_skills(ctx, player));
        }
        let forth = progression_node.get("next-page");
        if shown < pages {
            v.button(&mut menu, forth, "arrow", turn(shown + 1));
        } else if let Some(inactive) = forth.get("item-inactive").text() {
            for slot in places(forth, "location") {
                if let Some(stack) = v.stack(&inactive, None, &[]) {
                    menu.set(slot, stack);
                }
            }
        }
        v.close(&mut menu, progression_node.get("close"));
        v.custom(&mut menu, gui.get("custom-slots"));
        self.engine.menus.open(ctx, player, menu)
    }
}

#[cfg(test)]
mod tests {
    use super::viewer::code_len;
    use super::*;

    fn wrapped(line: &str, width: usize) -> Vec<String> {
        let mut out = Vec::new();
        wrap(line, width, &mut out);
        out
    }

    #[test]
    fn progression_follows_the_order() {
        let pattern: Vec<String> = ["109ab0jkl", "2080c0i0m"].map(String::from).to_vec();
        // 1 2 8 9 a b c i j k l m
        assert_eq!(progression(&pattern), [0, 9, 11, 2, 3, 4, 13, 15, 6, 7, 8, 17]);
        assert!(progression(&["000".to_owned()]).is_empty());
    }

    #[test]
    fn wraps_with_colors_and_indent() {
        assert_eq!(wrapped("short", 10), ["short"]);
        assert_eq!(wrapped("&8one two three four", 6), ["&8one two", "&8three four"]);
        assert_eq!(wrapped("  &8a &lbb cc dd", 5), ["  &8a &lbb", "  &8&lcc dd"]);
        assert_eq!(wrapped("&8a &a50%&8 chance to win", 6), ["&8a &a50%&8 chance", "&8to win"]);
        assert_eq!(wrapped("<bold>one two three", 6), ["<bold>one two", "<bold>three"]);
        assert_eq!(wrapped("&#ff00aeone & two three", 8), ["&#ff00aeone & two", "&#ff00aethree"]);
        assert_eq!(wrapped("", 5), [""]);
        // Multi-byte characters are never cut.
        assert_eq!(wrapped("❤❤❤ ✎✎✎", 2), ["❤❤❤", "✎✎✎"]);
        assert_eq!((code_len("&#12"), code_len("&"), code_len("§a"), code_len("a < b")), (0, 0, 3, 0));
    }
}
