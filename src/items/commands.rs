//! `/ecoitems` and its aliases.

use std::sync::Arc;

use soulshale_plugin::prelude::*;
use soulshale_plugin::view::{Animation, Equipment, EquipmentSlot};
use soulshale_plugin::{Concurrent, Invocation, Sender, SuggestRequest};

use crate::core::inv;
use crate::core::text;
use crate::engine::trigger::Slot;
use crate::items::Items;
use crate::items::crafting::{drop_at, give};
use crate::items::definition::{Item, number};
use crate::items::update::id_of;
use crate::module::Setup;
use crate::plugin::SoulEco;

mod run;

pub(in crate::items) use run::take;

/// The command and its aliases.
const NAMES: [&str; 5] = ["ecoitems", "ei", "e", "ecoi", "items"];
/// The subcommands with their defaults.
const NODES: [(&str, PermissionDefault); 11] = [
    ("ecoitems", PermissionDefault::Op),
    ("reload", PermissionDefault::Op),
    ("give", PermissionDefault::Op),
    ("gui", PermissionDefault::Op),
    ("totem", PermissionDefault::Op),
    ("drop", PermissionDefault::Op),
    ("take", PermissionDefault::Op),
    ("rename", PermissionDefault::Op),
    ("repair", PermissionDefault::Op),
    ("durability", PermissionDefault::Op),
    ("dialog", PermissionDefault::Op),
];
/// The most items one command gives.
const MOST: i32 = 6400;
/// The event of a client that shows a totem.
const TOTEM: u8 = 35;

type Cmd = Command<SoulEco, Concurrent>;

fn word(name: &str) -> Cmd {
    Command::literal(name)
}

fn arg(name: &str, ty: ArgType) -> Cmd {
    Command::argument(name, ty)
}

fn node(name: &str) -> String {
    format!("ecoitems.command.{name}")
}

/// Registers the permissions and commands.
pub fn register(setup: &mut Setup<'_>, items: &Arc<Items>) -> Result<()> {
    for (name, default) in NODES {
        setup.load.permission(&node(name), default)?;
    }
    for name in NAMES {
        // A short name may belong to another plugin.
        if let Err(e) = setup.load.command(tree(name, items)) {
            setup.notes.push(format!("the command /{name}: {e}"));
        }
    }
    Ok(())
}

/// A subcommand that runs `f` with the module.
fn sub(
    items: &Arc<Items>,
    f: impl Fn(&Arc<Items>, &Ctx<'_>, &Invocation<'_>) -> Result<i32> + Send + Sync + 'static,
) -> impl Fn(&SoulEco, &Ctx<'_>, &Invocation<'_>) -> Result<i32> + Send + Sync + 'static {
    let items = Arc::clone(items);
    move |_, ctx, inv| f(&items, ctx, inv)
}

fn amount(max: i32) -> Cmd {
    let typical = |_: &SoulEco, _: &Ctx<'_>, _: &SuggestRequest<'_>| {
        Ok(["1", "2", "3", "4", "5", "10", "32", "64"].map(str::to_owned).to_vec())
    };
    arg("amount", ArgType::Integer { min: Some(1), max: Some(max) }).suggests(typical)
}

fn item_arg(items: &Arc<Items>) -> Cmd {
    let items = Arc::clone(items);
    arg("item", ArgType::Word).suggests(move |_, _, _| {
        let loaded = items.loaded();
        let mut ids: Vec<String> =
            loaded.stock.values().filter(|i| i.in_commands).map(|i| i.id.to_string()).collect();
        ids.sort_unstable();
        Ok(ids)
    })
}

fn tree(name: &str, items: &Arc<Items>) -> Cmd {
    let lit = |name: &str| word(name).requires(&node(name));
    let players = || arg("player", ArgType::Players);
    let tree = word(name)
        .requires(&node("ecoitems"))
        .executes(sub(items, |items, _, inv| {
            items.lang.reply(inv, "help", &[]);
            Ok(1)
        }))
        .then(lit("reload").executes(sub(items, |items, _, inv| {
            items.lang.reply(inv, "reload-hint", &[]);
            Ok(1)
        })))
        .then(
            lit("give").then(
                players().then(
                    item_arg(items)
                        .executes(sub(items, |items, _, inv| Items::command_give(items, inv)))
                        .then(
                            amount(MOST)
                                .executes(sub(items, |items, _, inv| Items::command_give(items, inv))),
                        ),
                ),
            ),
        )
        .then(lit("gui").executes(sub(items, |items, ctx, inv| {
            let Some(player) = items.needs_player(inv) else {
                return Ok(0);
            };
            items.browse(ctx, player)?;
            Ok(1)
        })))
        .then(
            lit("take").then(
                players().then(
                    item_arg(items)
                        .executes(sub(items, |items, _, inv| Items::command_take(items, inv)))
                        .then(
                            amount(MOST)
                                .executes(sub(items, |items, _, inv| Items::command_take(items, inv))),
                        ),
                ),
            ),
        )
        .then(
            lit("drop").then(
                item_arg(items)
                    .then(
                        arg("player", ArgType::Player)
                            .executes(sub(items, |items, _, inv| Items::command_drop(items, inv)))
                            .then(
                                amount(99)
                                    .executes(sub(items, |items, _, inv| Items::command_drop(items, inv))),
                            ),
                    )
                    .then(
                        arg("position", ArgType::Vec3)
                            .executes(sub(items, |items, _, inv| Items::command_drop(items, inv)))
                            .then(
                                arg("world", ArgType::World)
                                    .executes(sub(items, |items, _, inv| Items::command_drop(items, inv)))
                                    .then(amount(99).executes(sub(items, |items, _, inv| {
                                        Items::command_drop(items, inv)
                                    }))),
                            ),
                    ),
            ),
        );
    held(items, tree)
}

/// The commands on totems, dialogs and the held item.
fn held(items: &Arc<Items>, tree: Cmd) -> Cmd {
    let lit = |name: &str| word(name).requires(&node(name));
    let players = || arg("player", ArgType::Players);
    let dialog = {
        let items = Arc::clone(items);
        arg("dialog", ArgType::Word).suggests(move |_, _, _| {
            let mut ids: Vec<String> = items.loaded().dialogs.keys().cloned().collect();
            ids.sort_unstable();
            Ok(ids)
        })
    };
    tree.then(
        lit("totem").then(
            item_arg(items)
                .executes(sub(items, |items, _, inv| Items::command_totem(items, inv)))
                .then(players().executes(sub(items, |items, _, inv| Items::command_totem(items, inv)))),
        ),
    )
    .then(
        lit("dialog").then(
            dialog
                .executes(sub(items, |items, _, inv| Items::command_dialog(items, inv)))
                .then(players().executes(sub(items, |items, _, inv| Items::command_dialog(items, inv)))),
        ),
    )
    .then(
        lit("rename")
            .executes(sub(items, |items, _, inv| {
                items.lang.reply(inv, "rename-usage", &[]);
                Ok(0)
            }))
            .then(
                arg("name", ArgType::GreedyString)
                    .executes(sub(items, |items, ctx, inv| items.command_rename(ctx, inv))),
            ),
    )
    .then(lit("repair").executes(sub(items, |items, ctx, inv| items.command_wear(ctx, inv, None))))
    .then(
        lit("durability")
            .executes(sub(items, |items, _, inv| {
                items.lang.reply(inv, "durability-usage", &[]);
                Ok(0)
            }))
            .then(arg("remaining", ArgType::Integer { min: Some(0), max: None }).executes(sub(
                items,
                |items, ctx, inv| {
                    let left = inv.int("remaining").and_then(|n| i32::try_from(n).ok());
                    items.command_wear(ctx, inv, Some(left.unwrap_or(0)))
                },
            ))),
    )
}

fn count(inv: &Invocation<'_>) -> Option<u32> {
    inv.int("amount").and_then(|n| u32::try_from(n).ok())
}

/// The names of the players a command is for.
fn names(players: &[Uuid]) -> String {
    match players {
        [one] => text::literal(&Player::new(*one).name().unwrap_or_default()),
        many => many.len().to_string(),
    }
}

impl Items {}
