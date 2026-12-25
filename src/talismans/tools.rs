//! The functions for talismans and their bag.

use std::sync::Arc;

use soulshale_plugin::calls::Data;
use soulshale_plugin::data;
use soulshale_plugin::prelude::*;

use crate::core::i18n::Language;
use crate::core::text;
use crate::core::util::uuid_text;
use crate::items::definition::stack_size;
use crate::items::tools::{hand_out, most, online};
use crate::talismans::Talismans;
use crate::talismans::book::Talisman;
use crate::talismans::commands::{Change, Slots, Unchanged, Who};
use crate::tools::table::{Id, cut};
use crate::tools::{Done, Job, No, Pending, Request, Start, as_uuid, count, wrong};

fn listed(talisman: &Talisman) -> Data {
    let name = text::plain(&Language::English.tr(&talisman.name));
    let kind = talisman.item.kind().and_then(Key::name);
    data!({
        "id": &*talisman.id,
        "name": cut(&name, 64),
        "item": kind.map(|n| n.to_string()).unwrap_or_default(),
        "level": talisman.level,
    })
}

pub(crate) fn now(talismans: Option<&Arc<Talismans>>, request: &Request<'_>) -> Done {
    let talismans = talismans.ok_or_else(|| No::not_found("module"))?;
    let state = talismans.state();
    let all = state.book.all();
    let shown = all.get(request.page(all.len())?).unwrap_or_default();
    Ok(data!({
        "talismans": shown.iter().map(listed).collect::<Vec<Data>>(),
        "total": count(all.len()),
    }))
}

pub(crate) fn later(talismans: Option<&Arc<Talismans>>, request: &Request<'_>) -> Start {
    let talismans = talismans.ok_or_else(|| No::not_found("module"))?;
    match request.tool.id {
        Id::TalismanGive => give(talismans, request),
        Id::BagSlots => bag_slots(talismans, request),
        _ => Err(No::not_found("function")),
    }
}

fn give(talismans: &Arc<Talismans>, request: &Request<'_>) -> Start {
    let id = request.text("talisman")?.to_ascii_lowercase();
    let state = talismans.state();
    let talisman = state.book.find(&id).ok_or_else(|| No::not_found("talisman"))?;
    let stack = talisman.item.try_clone()?;
    let (size, amount) = (stack_size(&stack), request.whole("amount")?.unwrap_or(1));
    most(amount, size)?;
    let (player, name) = online(request)?;
    let job: Job = Box::new(move |pending: Pending| {
        let _ = scheduler::run_on(Owner::of_entity(player), 0, move |ctx| {
            match hand_out(ctx, player, &stack, amount, size) {
                Ok(dropped) => pending.changed(
                    data!({
                        "player": name,
                        "uuid": uuid_text(player),
                        "talisman": id,
                        "given": amount,
                        "dropped": dropped,
                    }),
                    None,
                ),
                Err(no) => pending.finish(Err(no)),
            }
            Ok(())
        });
    });
    Ok(job)
}

/// What `action` and `slots` ask for.
fn asked(action: &str, slots: u32) -> std::result::Result<Change, No> {
    let change = Change::ALL.iter().find(|(name, _)| *name == action);
    let Some((_, change)) = change else {
        return Err(wrong("action", "is add, set or remove").into());
    };
    if slots == 0 && *change != Change::Set {
        return Err(wrong("slots", "is at least 1 to add or remove").into());
    }
    Ok(*change)
}

fn bag_slots(talismans: &Arc<Talismans>, request: &Request<'_>) -> Start {
    let action = request.text("action")?;
    let slots = request.whole("slots")?.unwrap_or(0);
    let change = asked(&action, slots)?;
    let typed = request.text("player")?;
    let who = match as_uuid(&typed) {
        Some(player) => Who::Id(player),
        None => Who::Name(typed),
    };
    let me = Arc::clone(talismans);
    let job: Job = Box::new(move |pending: Pending| {
        let then = move |done| match done {
            Ok(Slots { player, name, before, after }) => pending.changed(
                data!({ "player": name, "uuid": uuid_text(player), "slots": after }),
                Some((player, format!("{before} bought slots"))),
            ),
            Err(Unchanged::NoPlayer) => pending.finish(Err(No::not_found("player"))),
            Err(Unchanged::Failed(e)) => {
                soulshale_plugin::error!("could not save the bag slots: {e}");
                pending.finish(Err(No::refused("failed", "It could not be saved.")));
            }
        };
        // Without a task the answer is dropped, and the caller learns that it is unclear.
        let _ = me.change_slots(who, change, slots, then);
    });
    Ok(job)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slot_requests() {
        assert!(matches!(asked("add", 1), Ok(Change::Add)));
        assert!(matches!(asked("set", 0), Ok(Change::Set)));
        assert!(asked("remove", 0).is_err());
        assert!(asked("drop", 1).is_err());
    }
}
