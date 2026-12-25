//! `/talismans` and its aliases.

use std::sync::Arc;

use soulshale_plugin::nbt::{Compound, Nbt};
use soulshale_plugin::prelude::*;
use soulshale_plugin::{Concurrent, ErrorCode, Invocation, OfflinePlayer, Sender};

use crate::core::text;
use crate::items::crafting::give as hand;
use crate::items::definition::stack_size;
use crate::plugin::SoulEco;
use crate::talismans::{Talismans, bag, report};

/// The command and what else it is called.
const NAMES: [&str; 5] = ["talismans", "talisman", "talis", "talismen", "tal"];
/// The most items of one `/talismans give`.
const MOST: i32 = 2304;
/// Where the server saves the persistent data of a player.
const SAVED_DATA: &str = "BukkitValues";

/// The permission to open the own bag.
const BAG: &str = "talismans.command.bag";

type Node = Command<SoulEco, Concurrent>;

/// What `/talismans bagslots` does with the number.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Change {
    Add,
    Set,
    Remove,
}

impl Change {
    pub(super) const ALL: [(&str, Change); 3] =
        [("add", Change::Add), ("set", Change::Set), ("remove", Change::Remove)];

    fn apply(self, now: u32, amount: u32) -> u32 {
        match self {
            Change::Add => now.saturating_add(amount),
            Change::Set => amount,
            Change::Remove => now.saturating_sub(amount),
        }
        .min(i32::MAX.unsigned_abs())
    }
}

/// Registers the permissions and commands.
pub fn register(load: &mut Load<SoulEco, Concurrent>, me: &Arc<Talismans>) -> Result<()> {
    for (node, default) in [
        ("talismans.command.talismans", PermissionDefault::True),
        (BAG, PermissionDefault::True),
        ("talismans.command.give", PermissionDefault::Op),
        ("talismans.command.bagslots", PermissionDefault::Op),
        ("talismans.command.reload", PermissionDefault::Op),
    ] {
        load.permission(node, default)?;
    }
    for name in NAMES {
        load.command(tree(name, me))?;
    }
    Ok(())
}

/// A node that only says what is missing or wrong.
fn says(node: Node, me: &Arc<Talismans>, message: &'static str) -> Node {
    let me = Arc::clone(me);
    node.executes(move |_, _, inv| {
        me.lang.reply(inv, message, &[]);
        Ok(0)
    })
}

fn tree(name: &str, me: &Arc<Talismans>) -> Node {
    let root = Command::literal(name)
        .requires("talismans.command.talismans")
        .then(give(me))
        .then(open(me))
        .then(slots(me))
        .then(Command::literal("reload").requires("talismans.command.reload").executes(
            |plugin: &SoulEco, _, inv| {
                plugin.reload(inv.sender())?;
                Ok(1)
            },
        ));
    bare(root, me)
}

/// The command without anything after it opens the bag, or says what there is.
fn bare(node: Node, me: &Arc<Talismans>) -> Node {
    let me = Arc::clone(me);
    node.executes(move |_, _, inv| {
        let Sender::Player(player) = inv.sender() else {
            me.lang.reply(inv, "help", &[]);
            return Ok(1);
        };
        if !Player::new(player).has_permission(BAG)? {
            me.lang.reply(inv, "no-bag", &[]);
            return Ok(0);
        }
        me.open_bag(player)?;
        Ok(1)
    })
}

fn give(me: &Arc<Talismans>) -> Node {
    let (one, many, ids) = (Arc::clone(me), Arc::clone(me), Arc::clone(me));
    let amount = Command::argument("amount", ArgType::Integer { min: Some(1), max: Some(MOST) })
        .suggests(|_, _, _| Ok(["1", "2", "3", "4", "5", "10", "32", "64"].map(str::to_owned).into()))
        .executes(move |_, _, inv| many.give(inv, inv.int("amount").unwrap_or(1)));
    let talisman = Command::argument("talisman", ArgType::Word)
        .suggests(move |_, _, _| Ok(ids.state().book.all().iter().map(|t| t.id.to_string()).collect()))
        .executes(move |_, _, inv| one.give(inv, 1))
        .then(amount);
    let player = says(Command::argument("player", ArgType::Players), me, "needs-talisman").then(talisman);
    says(Command::literal("give"), me, "needs-player").requires("talismans.command.give").then(player)
}

fn open(me: &Arc<Talismans>) -> Node {
    let me = Arc::clone(me);
    Command::literal("bag").requires(BAG).executes(move |_, _, inv| {
        let Sender::Player(player) = inv.sender() else {
            me.lang.reply(inv, "not-player", &[]);
            return Ok(0);
        };
        me.open_bag(player)?;
        Ok(1)
    })
}

fn slots(me: &Arc<Talismans>) -> Node {
    let mut root =
        says(Command::literal("bagslots"), me, "needs-action").requires("talismans.command.bagslots");
    for (name, change) in Change::ALL {
        let run = Arc::clone(me);
        let amount = Command::argument("amount", ArgType::Integer { min: Some(0), max: None })
            .suggests(|_, _, _| Ok(["1", "2", "5", "10"].map(str::to_owned).into()))
            .executes(move |_, _, inv| {
                let amount = inv.int("amount").and_then(|a| u32::try_from(a).ok()).unwrap_or(0);
                run.command_slots(
                    inv.sender(),
                    inv.string("player").unwrap_or_default().to_owned(),
                    change,
                    amount,
                )?;
                Ok(1)
            });
        let player = Command::argument("player", ArgType::Word)
            .suggests(|_, _, _| Ok(Player::online()?.iter().filter_map(|p| p.name().ok()).collect()));
        let player = says(player, me, "invalid-amount").then(amount);
        root = root.then(says(Command::literal(name), me, "needs-player").then(player));
    }
    root
}

impl Talismans {
    /// Answers after the command is over.
    fn tell(&self, to: Sender, name: &str, values: &[(&str, &str)]) {
        match to {
            Sender::Player(player) => self.lang.send(player, name, values),
            _ => soulshale_plugin::info!(
                "{}",
                text::plain(&self.lang.raw(&format!("messages.{name}"), values))
            ),
        }
    }

    fn give(self: &Arc<Self>, inv: &Invocation<'_>, amount: i64) -> Result<i32> {
        let state = self.state();
        let id = inv.string("talisman").unwrap_or_default().to_ascii_lowercase();
        let Some(talisman) = state.book.find(&id) else {
            self.lang.reply(inv, "invalid-talisman", &[]);
            return Ok(0);
        };
        let players = inv.players("player");
        if players.is_empty() {
            self.lang.reply(inv, "invalid-player", &[]);
            return Ok(0);
        }
        let amount = u32::try_from(amount).unwrap_or(1);
        for player in &players {
            let (stack, player) = (talisman.item.try_clone()?, *player);
            scheduler::run_on(Owner::of_entity(player), 0, move |ctx| {
                hand(ctx, player, &stack, amount, stack_size(&stack))
            })?;
            let name = Player::new(player).name()?;
            self.lang.reply(inv, "give-success", &[("talisman", &talisman.name), ("recipient", &name)]);
        }
        Ok(i32::try_from(players.len()).unwrap_or(i32::MAX))
    }

    /// `/talismans bagslots`, for players who are offline, too.
    fn command_slots(
        self: &Arc<Self>,
        sender: Sender,
        name: String,
        change: Change,
        amount: u32,
    ) -> Result<()> {
        let me = Arc::clone(self);
        let who = Who::Name(name);
        self.change_slots(who, change, amount, move |done| match done {
            Ok(Slots { name, after, .. }) => {
                me.tell(sender, "bagslots-success", &[("player", &name), ("slots", &after.to_string())]);
            }
            Err(Unchanged::NoPlayer) => me.tell(sender, "invalid-player", &[]),
            Err(Unchanged::Failed(e)) => soulshale_plugin::error!("could not save the bag slots: {e}"),
        })
    }

    /// Changes the bought slots of a player, online or not, and then calls `then`.
    pub(super) fn change_slots(
        self: &Arc<Self>,
        who: Who,
        change: Change,
        amount: u32,
        then: impl FnOnce(Changed) + Send + 'static,
    ) -> Result<()> {
        let online = match &who {
            Who::Name(name) => Player::find(name).ok().map(|p| p.uuid()),
            Who::Id(id) => Player::new(*id).name().is_ok().then_some(*id),
        };
        if let Some(player) = online {
            return self.change_online(player, change, amount, then);
        }
        // Reads and writes the player's file.
        let me = Arc::clone(self);
        scheduler::run_async(move || {
            let found = match &who {
                Who::Name(name) => OfflinePlayer::find(name).ok(),
                Who::Id(id) => {
                    let player = OfflinePlayer::of(*id);
                    player.name().ok().flatten().map(|name| (player, name))
                }
            };
            let Some((player, name)) = found.filter(|(p, _)| p.has_played().unwrap_or(false)) else {
                then(Err(Unchanged::NoPlayer));
                return;
            };
            match save_offline(player, change, amount) {
                Ok((before, after)) => {
                    let player = player.uuid;
                    then(Ok(Slots { player, name, before, after }));
                }
                // Joined in this moment.
                Err(e) if e.code() == ErrorCode::WrongPhase => {
                    report("the bag slots", me.change_online(player.uuid, change, amount, then));
                }
                Err(e) => then(Err(Unchanged::Failed(format!("{name}: {e}")))),
            }
        })
        .map(|_| ())
    }

    fn change_online(
        self: &Arc<Self>,
        player: Uuid,
        change: Change,
        amount: u32,
        then: impl FnOnce(Changed) + Send + 'static,
    ) -> Result<()> {
        let me = Arc::clone(self);
        scheduler::run_on(Owner::of_entity(player), 0, move |ctx| {
            let before = bag::bought(ctx, player);
            let after = change.apply(before, amount);
            me.set_slots(ctx, player, after)?;
            let name = Player::new(player).name()?;
            then(Ok(Slots { player, name, before, after }));
            Ok(())
        })
        .map(|_| ())
    }
}

/// Who `change_slots` is for.
pub(super) enum Who {
    Name(String),
    Id(Uuid),
}

/// The bought slots of a player, changed.
pub(super) struct Slots {
    pub player: Uuid,
    pub name: String,
    pub before: u32,
    pub after: u32,
}

/// Why nothing was changed.
pub(super) enum Unchanged {
    NoPlayer,
    Failed(String),
}

pub(super) type Changed = std::result::Result<Slots, Unchanged>;

/// Changes the bought slots in the file of a player who is offline.
fn save_offline(player: OfflinePlayer, change: Change, amount: u32) -> Result<(u32, u32)> {
    let saved = player.saved_data()?.ok_or_else(|| Error::new(ErrorCode::NotFound, "no saved data"))?;
    let (data, before, after) = changed_data(&Compound::from_bytes(&saved)?, change, amount);
    player.save_data(&Compound::new().with(SAVED_DATA, Nbt::Compound(data)).to_bytes())?;
    Ok((before, after))
}

/// The persistent data of a saved player with the bought slots changed; everything else stays.
fn changed_data(saved: &Compound, change: Change, amount: u32) -> (Compound, u32, u32) {
    let mut data = saved.get(SAVED_DATA).and_then(Nbt::as_compound).cloned().unwrap_or_default();
    let now = data.get(bag::SLOTS).and_then(Nbt::as_i64).and_then(|n| u32::try_from(n).ok()).unwrap_or(0);
    let slots = change.apply(now, amount);
    data.insert(bag::SLOTS, Nbt::Int(i32::try_from(slots).unwrap_or(i32::MAX)));
    (data, now, slots)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slot_changes() {
        assert_eq!(Change::Add.apply(3, 2), 5);
        assert_eq!(Change::Set.apply(3, 2), 2);
        assert_eq!(Change::Remove.apply(3, 5), 0);
        assert_eq!(Change::Add.apply(u32::MAX, 5), i32::MAX.unsigned_abs());
    }

    #[test]
    fn offline_changes_keep_other_data() {
        let own = Compound::new().with("other:key", Nbt::String("x".into())).with(bag::SLOTS, Nbt::Int(4));
        let saved = Compound::new().with("Health", Nbt::Float(20.0)).with(SAVED_DATA, Nbt::Compound(own));
        let (data, before, slots) = changed_data(&saved, Change::Add, 3);
        assert_eq!((before, slots), (4, 7));
        assert_eq!(data.get(bag::SLOTS), Some(&Nbt::Int(7)));
        assert_eq!(data.get("other:key").and_then(Nbt::as_str), Some("x"));
        let (data, _, slots) = changed_data(&Compound::new(), Change::Set, 2);
        assert_eq!((data.len(), slots), (1, 2));
    }
}
