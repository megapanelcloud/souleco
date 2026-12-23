//! Dialogs: the game's own screens with a text and buttons that run commands.

use std::fmt::Write as _;
use std::sync::Arc;

use soulshale_plugin::prelude::*;
use soulshale_plugin::{Sender, event, raw};

use crate::core::files::Definition;
use crate::core::snbt;
use crate::core::text;
use crate::core::util::{FastMap, id, lock};
use crate::core::yaml::Node;
use crate::items::Items;

/// The id of the clicks on their buttons.
const CLICK: &str = "souleco:dialog";

/// A loaded dialog.
pub struct Dialog {
    /// As the server takes it.
    snbt: String,
    buttons: Vec<Button>,
}

struct Button {
    player: Vec<String>,
    console: Vec<String>,
}

/// The dialogs by id.
pub type Dialogs = FastMap<String, Arc<Dialog>>;

/// Builds the dialogs.
#[must_use]
pub fn load(definitions: Vec<Definition>) -> Dialogs {
    definitions.into_iter().map(|d| (d.id, Arc::new(Dialog::new(&d.node)))).collect()
}

impl Dialog {
    fn new(node: &Node) -> Dialog {
        let line = |text: &str| text::json(text);
        let buttons = node.get("buttons").list();
        let kind = if buttons.is_empty() { "notice" } else { "multi_action" };
        let mut snbt = format!(
            "{{type:\"minecraft:{kind}\",title:{},can_close_with_escape:{},body:[",
            line(&node.str_or("title", "")),
            node.bool_or("can-close-with-escape", true)
        );
        for (i, text) in node.get("body").strings().iter().enumerate() {
            let comma = if i > 0 { "," } else { "" };
            let _ = write!(snbt, "{comma}{{type:\"minecraft:plain_message\",contents:{}}}", line(text));
        }
        snbt.push(']');
        if !buttons.is_empty() {
            snbt.push_str(",actions:[");
            for (i, button) in buttons.iter().enumerate() {
                let comma = if i > 0 { "," } else { "" };
                let _ = write!(snbt, "{comma}{{label:{}", line(&button.str_or("label", "")));
                if let Some(tooltip) = button.get("tooltip").text() {
                    let _ = write!(snbt, ",tooltip:{}", line(&tooltip));
                }
                let _ =
                    write!(snbt, ",action:{{type:\"minecraft:custom\",id:\"{CLICK}\",payload:\"{i}\"}}}}");
            }
            snbt.push(']');
        }
        snbt.push('}');
        let buttons = buttons
            .iter()
            .map(|b| Button {
                player: b.get("commands").strings(),
                console: b.get("console-commands").strings(),
            })
            .collect();
        Dialog { snbt, buttons }
    }
}

impl Items {
    /// Shows a player a dialog.
    pub(super) fn show_dialog(&self, ctx: &Ctx<'_>, player: Uuid, dialog: &Arc<Dialog>) -> Result<()> {
        raw::players::show_dialog(ctx, player, &dialog.snbt)?;
        lock(&self.dialogs).insert(id(player), Arc::clone(dialog));
        Ok(())
    }

    /// A button was clicked. A client can send this at any time, so only a button of the dialog
    /// the player was shown last counts, and only once.
    pub(super) fn dialog_click(&self, ctx: &Ctx<'_>, e: &event::CustomClickEvent<'_>) -> Result<()> {
        if e.id() != CLICK {
            return Ok(());
        }
        let player = e.player();
        let Some(dialog) = lock(&self.dialogs).remove(&id(player)) else {
            return Ok(());
        };
        let index = snbt::parse(e.payload()).and_then(|n| n.text()).and_then(|t| t.parse::<usize>().ok());
        let Some(button) = index.and_then(|i| dialog.buttons.get(i)) else {
            return Ok(());
        };
        let name = Player::new(player).name()?;
        let world = ctx.entity(player).location()?.world;
        let lines = button.player.iter().map(|l| (Sender::Player(player), l));
        for (sender, line) in lines.chain(button.console.iter().map(|l| (Sender::Console, l))) {
            let line = line.trim_start_matches('/').replace("%player%", &name);
            // One that fails must not keep the others from running.
            if let Err(e) = ctx.world(world).run_command(sender, &line) {
                soulshale_plugin::warn!("the dialog command `{line}` failed: {e}");
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_readable_snbt() {
        let node = Node::parse(
            "title: '&6Say \"hi\"'\nbody: ['&fOne', Two]\nbuttons:\n  - label: Go\n    tooltip: Now\n\
             \x20   commands: [spawn]\n    console-commands: ['give %player% bow']\n  - label: Stay\n",
        )
        .unwrap();
        let dialog = Dialog::new(&node);
        let read = snbt::parse(&dialog.snbt).expect(&dialog.snbt);
        assert_eq!(read.str_or("type", ""), "minecraft:multi_action");
        assert_eq!((read.get("body").list().len(), read.get("actions").list().len()), (2, 2));
        assert_eq!(read.get("actions").list()[1].str_or("action.payload", ""), "1");
        assert_eq!(dialog.buttons[0].console, ["give %player% bow"]);
        let notice = Dialog::new(&Node::parse("title: x\nbody: []").unwrap());
        assert_eq!(snbt::parse(&notice.snbt).unwrap().str_or("type", ""), "minecraft:notice");
    }
}
