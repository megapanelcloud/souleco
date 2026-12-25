//! `/ecoenchants` and `/enchantinfo`.

use crate::core::i18n;
use std::sync::Arc;

use soulshale_plugin::prelude::*;
use soulshale_plugin::{Concurrent, Invocation, Load, Sender};

use crate::core::inv;
use crate::core::text;
use crate::core::util::random_index;
use crate::enchants::defs::{Enchant, MAX_LEVEL};
use crate::enchants::menus::give;
use crate::enchants::{Enchants, Live, item};
use crate::engine::trigger::Slot;
use crate::plugin::SoulEco;

type Node = Command<SoulEco, Concurrent>;

/// A reason to stop a command: the name of the message.
pub(super) type Stop = &'static str;

/// Those of `all` that start with what was typed.
fn starting<'a>(typed: &str, all: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let typed = typed.to_lowercase();
    all.into_iter().filter(|s| s.to_lowercase().starts_with(&typed)).map(str::to_owned).collect()
}

/// An optional whole number.
fn number(name: &str, min: i32) -> Node {
    #[allow(clippy::cast_possible_wrap, reason = "255")]
    let max = MAX_LEVEL as i32;
    Command::argument(name, ArgType::Integer { min: Some(min), max: Some(max) })
}

fn level_of(inv: &Invocation<'_>, name: &str) -> Option<u32> {
    inv.int(name).and_then(|l| u32::try_from(l).ok())
}

/// Registers the commands and their permissions.
pub fn register(load: &mut Load<SoulEco, Concurrent>, enchants: &Arc<Enchants>) -> Result<()> {
    for (node, default) in [
        ("ecoenchants.command.ecoenchants", PermissionDefault::True),
        ("ecoenchants.command.enchantinfo", PermissionDefault::True),
        ("ecoenchants.command.gui", PermissionDefault::True),
        ("ecoenchants.command.reload", PermissionDefault::Op),
        ("ecoenchants.command.givebook", PermissionDefault::Op),
        ("ecoenchants.command.giverandombook", PermissionDefault::Op),
        ("ecoenchants.command.enchant", PermissionDefault::Op),
        ("ecoenchants.anvil.color", PermissionDefault::Op),
        ("ecoenchants.seehidden", PermissionDefault::Op),
    ] {
        load.permission(node, default)?;
    }
    let sub = |name: &str| Command::literal(name).requires(&format!("ecoenchants.command.{name}"));
    let e = Arc::clone(enchants);
    let reload = sub("reload").executes(move |_: &SoulEco, _, inv| {
        e.lang.reply(inv, "use-reload", &[]);
        Ok(1)
    });
    let e = Arc::clone(enchants);
    let gui = sub("gui").executes(move |_: &SoulEco, ctx, inv| {
        if let Sender::Player(player) = inv.sender() {
            e.open_gui(ctx, player)?;
            return Ok(1);
        }
        e.lang.reply(inv, "not-player", &[]);
        Ok(0)
    });
    let e = Arc::clone(enchants);
    load.command(
        Command::literal("ecoenchants")
            .requires("ecoenchants.command.ecoenchants")
            .then(reload)
            .then(gui)
            .then(sub("givebook").then(givebook(enchants)))
            .then(sub("giverandombook").then(giverandombook(enchants)))
            .then(sub("enchant").then(enchant(enchants)))
            .executes(move |_: &SoulEco, _, inv| {
                let count = e.live().book.own().count().to_string();
                e.lang.reply(inv, "usage", &[("count", &count)]);
                Ok(1)
            }),
    )?;
    load.command(info(enchants))
}

/// `<player> <enchant[:level],...> [amount]`.
fn givebook(enchants: &Arc<Enchants>) -> Node {
    let (e, known) = (Arc::clone(enchants), Arc::clone(enchants));
    Command::argument("player", ArgType::Player).then(
        Command::argument("enchants", ArgType::GreedyString)
            .suggests(move |_: &SoulEco, _, req| Ok(suggest_list(&known.live(), req.remaining())))
            .executes(move |_: &SoulEco, _, inv| {
                let live = e.live();
                let Some(player) = inv.players("player").first().copied() else {
                    e.lang.reply(inv, "invalid-player", &[]);
                    return Ok(0);
                };
                let (list, amount) = match parse_list(&live, inv.string("enchants").unwrap_or_default()) {
                    Ok(parsed) => parsed,
                    Err(name) => {
                        e.lang.reply(inv, name, &[]);
                        return Ok(0);
                    }
                };
                let list: Vec<_> = list.iter().map(|(e, l)| (&**e, *l)).collect();
                give(player, e.book_of(&live, &list, amount)?)?;
                let language = i18n::of_reader(inv.player().ok().map(|p| p.uuid()));
                let names: Vec<_> = list.iter().map(|(e, l)| e.title_in(language, *l)).collect();
                let name = Player::new(player).name()?;
                let amount = amount.to_string();
                let values =
                    [("player", name.as_str()), ("amount", &amount), ("enchantments", &names.join("&f, "))];
                e.lang.reply(inv, "gave-book", &values);
                Ok(1)
            }),
    )
}

/// Enchantments with their levels.
pub(super) type Listed = Vec<(Arc<Enchant>, u32)>;

/// Reads `thor:2,sharpness 4`: the enchantments and how many books.
pub(super) fn parse_list(live: &Live, text: &str) -> std::result::Result<(Listed, u32), Stop> {
    let mut words = text.split_whitespace();
    let mut list = Listed::new();
    for entry in words.next().unwrap_or_default().split(',').filter(|e| !e.is_empty()) {
        let (e, level) = match entry.rsplit_once(':') {
            // `souleco:thor` is an id and no level.
            Some((id, level)) if live.book.find(entry).is_none() => (live.book.find(id), level),
            _ => (live.book.find(entry), "1"),
        };
        let e = e.ok_or("invalid-enchantment")?;
        let level = level.parse().ok().filter(|l| (1..=MAX_LEVEL).contains(l)).ok_or("invalid-level")?;
        if !live.knows(e) {
            return Err("needs-restart");
        }
        list.retain(|(other, _)| other.key != e.key);
        list.push((Arc::clone(e), level));
    }
    if list.is_empty() {
        return Err("missing-enchant");
    }
    let amount = words.next().map_or(Ok(1), str::parse).ok().filter(|n| (1..=64).contains(n));
    Ok((list, amount.ok_or("invalid-amount")?))
}

fn suggest_list(live: &Live, typed: &str) -> Vec<String> {
    if let Some((list, amount)) = typed.split_once(' ') {
        let amounts = ["1", "2", "4", "8", "16", "32", "64"];
        return starting(amount, amounts).iter().map(|a| format!("{list} {a}")).collect();
    }
    let (before, current) =
        typed.rsplit_once(',').map_or((String::new(), typed), |(b, c)| (format!("{b},"), c));
    let found: Vec<String> = match current.split_once(':') {
        Some((id, level)) => {
            let max = live.book.find(id).map_or(5, |e| live.max_level(e));
            let levels = (1..=max.min(20)).map(|l| l.to_string()).filter(|l| l.starts_with(level));
            levels.map(|l| format!("{id}:{l}")).collect()
        }
        None => starting(current, live.book.all.iter().map(|e| e.id.as_str())),
    };
    found.iter().map(|f| format!("{before}{f}")).collect()
}

/// `<player> [all|rarity|type] [min] [max] [vanilla]`.
fn giverandombook(enchants: &Arc<Enchants>) -> Node {
    // Every part of the line may be the last one.
    let run = |e: &Arc<Enchants>| {
        let e = Arc::clone(e);
        move |_: &SoulEco, _: &Ctx<'_>, inv: &Invocation<'_>| e.random_book(inv)
    };
    let known = Arc::clone(enchants);
    let filter = Command::argument("filter", ArgType::Word)
        .suggests(move |_: &SoulEco, _, req| {
            let live = known.live();
            let ids = live.book.rarities.iter().map(|r| r.id.as_str());
            let ids = ids.chain(live.book.kinds.iter().map(|k| k.id.as_str()));
            Ok(starting(req.remaining(), std::iter::once("all").chain(ids)))
        })
        .then(
            number("min", 1)
                .then(
                    number("max", 1)
                        .then(Command::argument("vanilla", ArgType::Bool).executes(run(enchants)))
                        .executes(run(enchants)),
                )
                .executes(run(enchants)),
        )
        .executes(run(enchants));
    Command::argument("player", ArgType::Player).then(filter).executes(run(enchants))
}

/// `<enchant> [level] [player]`: past every rule, on the held item.
fn enchant(enchants: &Arc<Enchants>) -> Node {
    let run = |e: &Arc<Enchants>| {
        let e = Arc::clone(e);
        move |_: &SoulEco, _: &Ctx<'_>, inv: &Invocation<'_>| e.enchant_held(inv)
    };
    let (ids, levels) = (Arc::clone(enchants), Arc::clone(enchants));
    Command::argument("enchant", ArgType::Word)
        .suggests(move |_: &SoulEco, _, req| {
            Ok(starting(req.remaining(), ids.live().book.all.iter().map(|e| e.id.as_str())))
        })
        .then(
            number("level", 0)
                .suggests(move |_: &SoulEco, _, req| {
                    let live = levels.live();
                    let e = req.string("enchant").and_then(|id| live.book.find(id));
                    let levels = 0..=e.map_or(5, |e| live.max_level(e)).min(20);
                    let typed = req.remaining();
                    Ok(levels.map(|l| l.to_string()).filter(|l| l.starts_with(typed)).collect())
                })
                .then(Command::argument("player", ArgType::Player).executes(run(enchants)))
                .executes(run(enchants)),
        )
        .executes(run(enchants))
}

/// `/enchantinfo <name> [level]`.
fn info(enchants: &Arc<Enchants>) -> Node {
    let (e, missing, known) = (Arc::clone(enchants), Arc::clone(enchants), Arc::clone(enchants));
    Command::literal("enchantinfo")
        .requires("ecoenchants.command.enchantinfo")
        .then(
            Command::argument("enchant", ArgType::GreedyString)
                .suggests(move |_: &SoulEco, _, req| {
                    let live = known.live();
                    let hidden = !matches!(req.sender(), Sender::Player(p) if !Enchants::sees_hidden(p));
                    let typed = req.remaining();
                    if let Some((name, level)) = typed.rsplit_once(' ')
                        && let Some(e) = live.book.find(name).filter(|e| hidden || !e.hidden)
                    {
                        let levels = (1..=live.max_level(e).min(20)).map(|l| l.to_string());
                        return Ok(levels
                            .filter(|l| l.starts_with(level))
                            .map(|l| format!("{name} {l}"))
                            .collect());
                    }
                    let names =
                        live.book.all.iter().filter(|e| hidden || !e.hidden).map(|e| text::plain(&e.name));
                    let names: Vec<_> = names.collect();
                    Ok(starting(typed, names.iter().map(String::as_str)))
                })
                .executes(move |_: &SoulEco, ctx, inv| {
                    let asked = inv.string("enchant").unwrap_or_default().trim();
                    let live = e.live();
                    let with_level = asked
                        .rsplit_once(' ')
                        .and_then(|(name, level)| Some((name, level.parse::<u32>().ok()?)));
                    let (name, level) = with_level.map_or((asked, None), |(name, level)| (name, Some(level)));
                    let hidden = !matches!(inv.sender(), Sender::Player(p) if !Enchants::sees_hidden(p));
                    let Some(found) = live.book.find(name).filter(|e| hidden || !e.hidden) else {
                        e.lang.reply(inv, "not-found", &[("name", &text::literal(name))]);
                        return Ok(0);
                    };
                    if let Sender::Player(player) = inv.sender() {
                        e.open_info(ctx, player, found, level)?;
                        return Ok(1);
                    }
                    let level = level.unwrap_or(1).clamp(1, live.max_level(found).max(1));
                    for line in e.told(&live, found, level) {
                        inv.reply(&text::colored(&line))?;
                    }
                    Ok(1)
                }),
        )
        .executes(move |_: &SoulEco, _, inv| {
            missing.lang.reply(inv, "missing-enchant", &[]);
            Ok(0)
        })
}

/// Sets one enchantment on the item in the hand of a player; 0 takes it away. The level it had,
/// or `None` for an empty hand. Runs on their owner.
pub(super) fn apply_held(ctx: &Ctx<'_>, player: Uuid, key: &str, level: u32) -> Result<Option<u32>> {
    let stack = inv::get(ctx, player, Slot::MainHand)?;
    if stack.is_empty() {
        return Ok(None);
    }
    let mut list = item::read(&stack);
    let before = list.iter().find(|(k, _)| k == key).map_or(0, |(_, level)| *level);
    item::set(&mut list, key, level);
    item::write(&stack, &list)?;
    inv::set(ctx, player, Slot::MainHand, &stack)?;
    Ok(Some(before))
}

impl Enchants {
    fn random_book(&self, inv: &Invocation<'_>) -> Result<i32> {
        let live = self.live();
        let Some(player) = inv.players("player").first().copied() else {
            self.lang.reply(inv, "invalid-player", &[]);
            return Ok(0);
        };
        let filter = inv.string("filter").map(str::to_ascii_lowercase).filter(|f| f != "all");
        let min = level_of(inv, "min").unwrap_or(1);
        let max = level_of(inv, "max").unwrap_or(MAX_LEVEL);
        let vanilla = inv.bool("vanilla").unwrap_or(false);
        if min > max {
            self.lang.reply(inv, "invalid-levels", &[]);
            return Ok(0);
        }
        let fits = |e: &&Arc<Enchant>| {
            (e.own || vanilla)
                && live.knows(e)
                && filter.as_ref().is_none_or(|f| e.kind.id == *f || e.rarity.id == *f)
                && live.max_level(e) >= min
        };
        let pool: Vec<_> = live.book.all.iter().filter(fits).collect();
        let Some(e) = pool.get(random_index(pool.len())) else {
            self.lang.reply(inv, "no-enchantments-found", &[]);
            return Ok(0);
        };
        let span = max.min(live.max_level(e)) - min + 1;
        let level = min + u32::try_from(random_index(span as usize)).unwrap_or(0);
        give(player, self.book_of(&live, &[(e, level)], 1)?)?;
        let name = Player::new(player).name()?;
        let language = i18n::of_reader(inv.player().ok().map(|p| p.uuid()));
        self.lang.reply(
            inv,
            "gave-random-book",
            &[("player", &name), ("enchantment", &e.title_in(language, level))],
        );
        Ok(1)
    }

    fn enchant_held(self: &Arc<Self>, inv: &Invocation<'_>) -> Result<i32> {
        let live = self.live();
        let sender = inv.sender();
        let own = if let Sender::Player(p) = sender { Some(p) } else { None };
        let Some(player) = inv.players("player").first().copied().or(own) else {
            self.lang.reply(inv, "requires-player", &[]);
            return Ok(0);
        };
        let Some(e) = live.book.find(inv.string("enchant").unwrap_or_default()) else {
            self.lang.reply(inv, "invalid-enchantment", &[]);
            return Ok(0);
        };
        if !live.knows(e) {
            self.lang.reply(inv, "needs-restart", &[]);
            return Ok(0);
        }
        let level = level_of(inv, "level").unwrap_or(1);
        let (module, e) = (Arc::clone(self), Arc::clone(e));
        // The console and command blocks run elsewhere than the player's world.
        scheduler::run_on(Owner::of_entity(player), 0, move |ctx| {
            let done = match apply_held(ctx, player, &e.key, level)? {
                None => "no-item",
                Some(_) if level > 0 => "added-enchant",
                Some(_) => "removed-enchant",
            };
            let name = Player::new(player).name()?;
            let language = i18n::of_reader(if let Sender::Player(p) = sender { Some(p) } else { None });
            let values = [("enchant", e.title_in(language, level)), ("player", name)];
            let values: Vec<_> = values.iter().map(|(k, v)| (*k, v.as_str())).collect();
            if let Sender::Player(sender) = sender {
                module.lang.send(sender, done, &values);
            } else {
                let said = module.lang.raw(&format!("messages.{done}"), &values);
                soulshale_plugin::info!("{}", text::plain(&said));
            }
            Ok(())
        })?;
        Ok(1)
    }
}
