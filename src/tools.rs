//! Offers the functions of [`table`] to AI agents as `souleco:tools`, which SoulMCP reads. Without
//! a reader nothing happens. Each module answers its own functions in its `tools.rs`, with the
//! code its commands use.
//!
//! A function answers with fields, or with `refused` and `text` when nothing has changed. An
//! error means that the call itself was wrong.

pub mod gate;
pub mod kept;
pub mod table;

use std::collections::BTreeMap;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use soulshale_plugin::calls::{Answer, Call, Data};
use soulshale_plugin::{Concurrent, Ctx, Error, ErrorCode, Load, Result, Uuid, data, scheduler};

use crate::core::util::{parse_uuid, uuid_text};
use crate::enchants::Enchants;
use crate::items::Items;
use crate::plugin::SoulEco;
use crate::skills::Skills;
use crate::talismans::Talismans;
use crate::tools::gate::Gate;
use crate::tools::kept::Kept;
use crate::tools::table::{Class, GUIDE, Input, Kind, Part, TOOLS, Tool};

/// The version of the agreement followed.
const VERSION: (u32, u32) = (1, 2);

/// The modules that are switched on; each puts itself here when it starts.
#[derive(Clone, Default)]
pub struct Modules {
    pub enchants: Option<Arc<Enchants>>,
    pub items: Option<Arc<Items>>,
    pub talismans: Option<Arc<Talismans>>,
    pub skills: Option<Arc<Skills>>,
}

impl Modules {
    fn has(&self, part: Part) -> bool {
        match part {
            Part::Enchants => self.enchants.is_some(),
            Part::Items => self.items.is_some(),
            Part::Talismans => self.talismans.is_some(),
            Part::Skills => self.skills.is_some(),
        }
    }
}

/// Why a function gives no answer.
pub enum No {
    /// Nothing has changed; a reason and a sentence for the agent.
    Refused(&'static str, String),
    /// The call was wrong.
    Broken(Error),
}

impl No {
    pub fn refused(reason: &'static str, text: impl Into<String>) -> No {
        No::Refused(reason, text.into())
    }

    pub fn not_found(what: &str) -> No {
        No::refused("not-found", format!("There is no such {what}."))
    }
}

impl From<Error> for No {
    fn from(error: Error) -> Self {
        No::Broken(error)
    }
}

pub type Done = std::result::Result<Data, No>;

/// What a function that answers later does once its request is read.
pub type Job = Box<dyn FnOnce(Pending)>;
pub type Start = std::result::Result<Job, No>;

pub fn wrong(field: &str, why: &str) -> Error {
    Error::new(ErrorCode::InvalidArgument, format!("the field {field} {why}"))
}

/// A request, read by what the function's description says of its fields.
pub struct Request<'a> {
    pub tool: &'static Tool,
    data: &'a Data,
}

impl Request<'_> {
    fn input(&self, name: &str) -> Result<Input> {
        let found = self.tool.input.iter().find(|input| input.name == name);
        found.copied().ok_or_else(|| wrong(name, "is not described"))
    }

    /// A text; `None` for one that may be missing and is.
    pub fn optional_text(&self, name: &str) -> Result<Option<String>> {
        let input = self.input(name)?;
        let Some(text) = self.data.get::<Option<String>>(name)? else {
            return match input.required {
                true => Err(wrong(name, "is missing")),
                false => Ok(None),
            };
        };
        match input.kind {
            Kind::Text(most) if text.chars().count() > most => Err(wrong(name, "is too long")),
            _ => Ok(Some(text)),
        }
    }

    pub fn text(&self, name: &str) -> Result<String> {
        Ok(self.optional_text(name)?.unwrap_or_default())
    }

    /// A number in its range; `None` for one that may be missing and is.
    pub fn number(&self, name: &str) -> Result<Option<f64>> {
        let input = self.input(name)?;
        match self.data.get::<Option<f64>>(name)? {
            Some(value) if table::fits(input, value) => Ok(Some(value)),
            Some(_) => Err(wrong(name, "is out of range")),
            None if input.required => Err(wrong(name, "is missing")),
            None => Ok(None),
        }
    }

    /// A whole number in its range.
    #[allow(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "checked")]
    pub fn whole(&self, name: &str) -> Result<Option<u32>> {
        match self.number(name)? {
            Some(value) if value.fract() != 0.0 => Err(wrong(name, "is not a whole number")),
            value => Ok(value.map(|v| v as u32)),
        }
    }

    /// Which entries of a list of `total` are asked for.
    pub fn page(&self, total: usize) -> Result<std::ops::Range<usize>> {
        Ok(table::page(total, self.whole("from")?, self.whole("limit")?))
    }
}

/// The UUID a text is, if it is one and not a name.
pub fn as_uuid(typed: &str) -> Option<Uuid> {
    // Names have at most 16 letters.
    (typed.len() > 16).then(|| parse_uuid(typed)).flatten()
}

pub fn count(n: usize) -> i64 {
    i64::try_from(n).unwrap_or(i64::MAX)
}

/// `_by` can limit what a call may do: to say it beforehand only, or to one player, an area or a
/// number of blocks. No function here can keep to that, so none does anything then.
fn unheeded(request: &Data) -> Option<No> {
    let by = request.field("_by")?;
    let asks = |name| !matches!(by.field(name), None | Some(Data::Null));
    if !matches!(by.field("preview"), None | Some(Data::Null | Data::Bool(false))) {
        return Some(No::refused("no-preview", "There is no preview."));
    }
    ["player", "area", "blocks"].into_iter().any(asks).then(|| {
        let why = "This function cannot keep to _by.player, _by.area or _by.blocks.";
        No::refused("not-heeded", why)
    })
}

/// What goes back to the caller.
fn reply(done: Done) -> Result<Data> {
    match done {
        Ok(answer) => Ok(answer),
        Err(No::Refused(reason, text)) => Ok(data!({ "refused": reason, "text": text })),
        Err(No::Broken(error)) => Err(error),
    }
}

/// What the logs say about a change.
struct Note {
    tool: &'static Tool,
    /// The plugin the server vouches for, and the agent it names.
    who: String,
    /// The fields for the server log, and all of them.
    shown: String,
    full: String,
}

impl Note {
    fn of(tool: &'static Tool, call: &Call<'_>) -> Note {
        let by = call.data().field("_by");
        let agent = by.and_then(|by| by.get::<String>("agent").ok());
        let who = match agent {
            Some(agent) => format!("{} (agent {})", call.caller(), table::spoken(&agent)),
            None => call.caller().to_owned(),
        };
        let given = |keep: &dyn Fn(&str) -> bool| {
            let with: Vec<String> = tool
                .input
                .iter()
                .filter(|input| keep(input.name))
                .filter_map(|input| {
                    let value = match call.data().field(input.name)? {
                        Data::Text(value) => table::one_line(value),
                        Data::Int(value) => value.to_string(),
                        Data::Float(value) => value.to_string(),
                        _ => return None,
                    };
                    Some(format!("{}={value}", input.name))
                })
                .collect();
            with.join(" ")
        };
        let shown = given(&|name| table::in_log(tool.id, name));
        let full = given(&|_| true);
        Note { tool, who, shown, full }
    }
}

/// The answer a function still owes, with what it needs to note a change.
pub struct Pending {
    answer: Answer,
    note: Note,
    kept: Arc<Kept>,
}

impl Pending {
    /// Answers without a change, or with what was refused or went wrong.
    pub fn finish(self, done: Done) {
        // The caller may be gone; there is nothing to do then.
        let _ = self.answer.send(reply(done));
    }

    /// A change is made: notes it and answers. `before` is what was replaced in the data of a
    /// player; it goes into [`kept::FILE`] only.
    pub fn changed(self, answer: Data, before: Option<(Uuid, String)>) {
        let Note { tool, who, shown, full } = &self.note;
        soulshale_plugin::info!("{who} used {}: {shown}", tool.name);
        if let Some((player, before)) = before {
            let now = SystemTime::now().duration_since(UNIX_EPOCH);
            // One line, whatever the fields hold: nobody can write a line of their own.
            let line = table::one_line(&format!(
                "{} {who} {} {full} uuid={} (before: {before})",
                now.map_or(0, |d| d.as_secs()),
                tool.name,
                uuid_text(player),
            ));
            let kept = Arc::clone(&self.kept);
            // The change is made: this must not turn its answer into an error.
            let started = scheduler::run_async(move || {
                if let Err(e) = kept.add(&line) {
                    soulshale_plugin::warn!("{} cannot be written: {e}", kept::FILE);
                }
            });
            if let Err(e) = started {
                soulshale_plugin::warn!("{} cannot be written: {e}", kept::FILE);
            }
        }
        self.finish(Ok(answer));
    }
}

/// A function that answers at once.
fn now(modules: &Modules, request: &Request<'_>) -> Done {
    match request.tool.part {
        Part::Enchants => crate::enchants::tools::now(modules.enchants.as_ref(), request),
        Part::Items => crate::items::tools::now(modules.items.as_ref(), request),
        Part::Talismans => crate::talismans::tools::now(modules.talismans.as_ref(), request),
        Part::Skills => crate::skills::tools::now(modules.skills.as_ref(), request),
    }
}

/// A function that answers later.
fn later(modules: &Modules, gate: &Arc<Gate>, request: &Request<'_>) -> Start {
    match request.tool.part {
        Part::Enchants => crate::enchants::tools::later(modules.enchants.as_ref(), request),
        Part::Items => crate::items::tools::later(modules.items.as_ref(), request),
        Part::Talismans => crate::talismans::tools::later(modules.talismans.as_ref(), request),
        Part::Skills => crate::skills::tools::later(modules.skills.as_ref(), gate, request),
    }
}

/// The JSON Schema of one input.
fn schema(input: Input) -> Data {
    let text = input.text;
    match input.kind {
        Kind::Text(most) => data!({
            "type": "string", "maxLength": count(most), "description": text,
        }),
        Kind::Number(least, most) => data!({
            "type": "number", "minimum": least, "maximum": most, "description": text,
        }),
        Kind::Whole(least, most) => data!({
            "type": "integer", "minimum": least, "maximum": most, "description": text,
        }),
    }
}

/// A function as `describe` lists it.
fn listed(tool: &Tool) -> Data {
    let properties: BTreeMap<String, Data> =
        tool.input.iter().map(|input| (input.name.to_owned(), schema(*input))).collect();
    let required: Vec<&str> =
        tool.input.iter().filter(|input| input.required).map(|input| input.name).collect();
    data!({
        "name": tool.name,
        "text": tool.text,
        "class": tool.class.word(),
        "private": tool.private,
        "foreign": tool.foreign,
        "input": data!({
            "type": "object",
            "properties": Data::Fields(properties),
            "required": required,
            "additionalProperties": false,
        }),
    })
}

fn describe(on: impl Fn(Part) -> bool) -> Data {
    let listed: Vec<Data> = TOOLS.iter().filter(|t| on(t.part)).map(listed).collect();
    data!({ "guide": GUIDE, "tools": listed })
}

/// Offers the interface; the server withdraws it when the plugin stops or is reloaded.
pub fn register(
    load: &mut Load<SoulEco, Concurrent>,
    modules: &Modules,
    gate: &Arc<Gate>,
    kept: Kept,
) -> Result<()> {
    let kept = Arc::new(kept);
    let mut offer = load.offer("souleco:tools", VERSION);
    // None is open: a plugin in a sandbox needs the owner's approval for all of them.
    for tool in TOOLS.iter().filter(|t| modules.has(t.part)) {
        let (m, gate, kept) = (modules.clone(), Arc::clone(gate), Arc::clone(&kept));
        offer = if tool.later {
            offer.restricted_later(tool.name, move |_: &SoulEco, _: &Ctx<'_>, call, answer| {
                let request = Request { tool, data: call.data() };
                let pending = Pending { answer, note: Note::of(tool, call), kept: Arc::clone(&kept) };
                let start = match unheeded(call.data()) {
                    Some(no) => Err(no),
                    None => later(&m, &gate, &request),
                };
                match start {
                    Ok(job) => job(pending),
                    Err(no) => pending.finish(Err(no)),
                }
                Ok(())
            })
        } else {
            debug_assert!(tool.class == Class::Read);
            offer.restricted(tool.name, move |_: &SoulEco, _: &Ctx<'_>, call| {
                let request = Request { tool, data: call.data() };
                reply(match unheeded(call.data()) {
                    Some(no) => Err(no),
                    None => now(&m, &request),
                })
            })
        };
    }
    let on = modules.clone();
    offer.open("describe", move |_: &SoulEco, _, _| Ok(describe(|part| on.has(part)))).register()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::table::Id;

    fn tool(id: Id) -> &'static Tool {
        TOOLS.iter().find(|tool| tool.id == id).unwrap()
    }

    #[test]
    fn requests_are_read_as_described() {
        let data = data!({ "item": "a".repeat(65), "amount": 5, "player": "Ann" });
        let request = Request { tool: tool(Id::ItemGive), data: &data };
        assert!(request.text("item").is_err());
        assert_eq!(request.text("player"), Ok("Ann".to_owned()));
        assert_eq!(request.whole("amount"), Ok(Some(5)));
        let data = data!({ "amount": 2.5 });
        let request = Request { tool: tool(Id::ItemGive), data: &data };
        assert!(request.whole("amount").is_err());
        assert!(request.text("player").is_err());
    }

    #[test]
    fn what_no_function_can_keep_to_is_refused() {
        let refused = |by: Data| {
            let request = data!({ "player": "Ann", "_by": by });
            match unheeded(&request) {
                Some(No::Refused(reason, _)) => Some(reason),
                _ => None,
            }
        };
        assert_eq!(refused(data!({ "agent": "a", "confirmed": true })), None);
        assert_eq!(refused(data!({ "preview": true })), Some("no-preview"));
        assert_eq!(refused(data!({ "player": "Ann" })), Some("not-heeded"));
        assert_eq!(refused(data!({ "blocks": 5 })), Some("not-heeded"));
    }

    #[test]
    fn the_description_lists_the_functions_of_the_modules_that_are_on() {
        let all = describe(|_| true);
        let listed: Vec<Data> = all.get("tools").unwrap();
        assert_eq!(listed.len(), TOOLS.len());
        // The reader takes at most 64 kB.
        assert!(all.encode().unwrap().len() < 64 * 1024);
        let some = describe(|part| part == Part::Items);
        let listed: Vec<Data> = some.get("tools").unwrap();
        let names: Vec<String> = listed.iter().map(|t| t.get("name").unwrap()).collect();
        assert_eq!(names, ["items", "item.give", "item.take"]);
    }

    #[test]
    fn a_uuid_is_told_from_a_name() {
        assert!(as_uuid("Steve").is_none());
        assert!(as_uuid("069a79f4-44e9-4726-a5be-fca90e38aaf5").is_some());
    }
}
