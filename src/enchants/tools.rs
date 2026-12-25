//! The functions for enchantments and enchanted books.

use std::sync::Arc;

use soulshale_plugin::calls::Data;
use soulshale_plugin::data;
use soulshale_plugin::prelude::*;

use crate::core::i18n::Language;
use crate::core::text;
use crate::core::util::uuid_text;
use crate::enchants::commands::{Listed, apply_held, parse_list};
use crate::enchants::defs::Enchant;
use crate::enchants::{Enchants, Live};
use crate::items::tools::{hand_out, holds_items, online};
use crate::tools::table::{Id, cut};
use crate::tools::{Done, Job, No, Pending, Request, Start, count, wrong};

/// The enchantment the request names.
fn named<'l>(live: &'l Live, request: &Request<'_>) -> std::result::Result<&'l Arc<Enchant>, No> {
    let typed = request.text("enchantment")?;
    let found = live.book.find(&typed);
    found.ok_or_else(|| No::not_found("enchantment"))
}

fn listed(live: &Live, e: &Enchant) -> Data {
    let name = text::plain(&Language::English.tr(&e.name));
    data!({
        "id": e.id.as_str(),
        "name": cut(&name, 64),
        "max_level": live.max_level(e),
        "type": e.kind.id.as_str(),
        "rarity": e.rarity.id.as_str(),
        "from_souleco": e.own,
        "hidden": e.hidden,
    })
}

fn list(live: &Live, request: &Request<'_>) -> Done {
    let all = &live.book.all;
    let shown = all.get(request.page(all.len())?).unwrap_or_default();
    Ok(data!({
        "enchantments": shown.iter().map(|e| listed(live, e)).collect::<Vec<Data>>(),
        "total": count(all.len()),
    }))
}

fn info(enchants: &Enchants, live: &Live, request: &Request<'_>) -> Done {
    let found = named(live, request)?;
    let level = request.whole("level")?.unwrap_or(1);
    let level = level.clamp(1, live.max_level(found).max(1));
    let told = enchants.told(live, found, level);
    let lines: Vec<String> = told.iter().map(|l| cut(&text::plain(l), 500)).take(32).collect();
    Ok(data!({
        "id": found.id.as_str(),
        "level": level,
        "max_level": live.max_level(found),
        "told": lines,
    }))
}

pub(crate) fn now(enchants: Option<&Arc<Enchants>>, request: &Request<'_>) -> Done {
    let enchants = enchants.ok_or_else(|| No::not_found("module"))?;
    let live = enchants.live();
    match request.tool.id {
        Id::Enchantments => list(&live, request),
        Id::EnchantmentInfo => info(enchants, &live, request),
        _ => Err(No::not_found("function")),
    }
}

pub(crate) fn later(enchants: Option<&Arc<Enchants>>, request: &Request<'_>) -> Start {
    let enchants = enchants.ok_or_else(|| No::not_found("module"))?;
    let live = enchants.live();
    match request.tool.id {
        Id::BookGive => book_give(enchants, &live, request),
        Id::EnchantmentApply => apply(&live, request),
        _ => Err(No::not_found("function")),
    }
}

fn refusal(stop: &'static str) -> No {
    let text = match stop {
        "invalid-enchantment" => "One of the enchantments does not exist.",
        "invalid-level" => "A level is from 1 to 255.",
        "needs-restart" => "One of the enchantments is there only after a restart of the server.",
        "missing-enchant" => "No enchantment is named.",
        _ => "1 to 64 books can be given.",
    };
    No::refused(stop, text)
}

/// What `/ecoenchants givebook` would read of `list` and `amount`.
fn books(live: &Live, list: &str, amount: u32) -> std::result::Result<(Listed, u32), No> {
    if list.contains(char::is_whitespace) {
        return Err(wrong("enchantments", "may not have spaces").into());
    }
    parse_list(live, &format!("{list} {amount}")).map_err(refusal)
}

fn book_give(enchants: &Arc<Enchants>, live: &Live, request: &Request<'_>) -> Start {
    let typed = request.text("enchantments")?;
    let (list, amount) = books(live, &typed, request.whole("amount")?.unwrap_or(1))?;
    let (player, name) = online(request)?;
    let parts: Vec<_> = list.iter().map(|(e, level)| (&**e, *level)).collect();
    let stack = enchants.book_of(live, &parts, 1)?;
    let given: Vec<String> = list.iter().map(|(e, l)| format!("{}:{l}", e.id)).collect();
    Ok(Box::new(move |pending: Pending| {
        let _ = scheduler::run_on(Owner::of_entity(player), 0, move |ctx| {
            match hand_out(ctx, player, &stack, amount, 1) {
                Ok(dropped) => pending.changed(
                    data!({
                        "player": name,
                        "uuid": uuid_text(player),
                        "enchantments": given,
                        "given": amount,
                        "dropped": dropped,
                    }),
                    None,
                ),
                Err(no) => pending.finish(Err(no)),
            }
            Ok(())
        });
    }))
}

fn apply(live: &Live, request: &Request<'_>) -> Start {
    let e = Arc::clone(named(live, request)?);
    if !live.knows(&e) {
        return Err(refusal("needs-restart"));
    }
    let level = request.whole("level")?.unwrap_or(0);
    let (player, name) = online(request)?;
    let job: Job = Box::new(move |pending: Pending| {
        let _ = scheduler::run_on(Owner::of_entity(player), 0, move |ctx| {
            let done = holds_items(ctx, player).and_then(|()| {
                let before = apply_held(ctx, player, &e.key, level)?;
                before.ok_or_else(|| No::refused("no-item", "Their main hand is empty."))
            });
            match done {
                Ok(before) => pending.changed(
                    data!({
                        "player": name,
                        "uuid": uuid_text(player),
                        "enchantment": e.id.as_str(),
                        "level": level,
                    }),
                    Some((player, format!("{} level {before}", e.id))),
                ),
                Err(no) => pending.finish(Err(no)),
            }
            Ok(())
        });
    });
    Ok(job)
}
