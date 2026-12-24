//! What a menu shows of a player.

use super::*;
use crate::core::i18n::Language;

/// The menu slots of a page of levels, the first level first.
pub(super) fn progression(pattern: &[String]) -> Vec<u32> {
    let mut found: Vec<(usize, u32)> = Vec::new();
    for (row, line) in (0u32..6).zip(pattern) {
        for (column, c) in (0u32..9).zip(line.chars()) {
            if let Some(place) = ORDER.find(c) {
                found.push((place, row * 9 + column));
            }
        }
    }
    found.sort_unstable();
    found.into_iter().map(|(_, slot)| slot).collect()
}

/// The length of the colour code or tag a text begins with, 0 for ordinary text.
pub(super) fn code_len(text: &str) -> usize {
    let mut chars = text.chars();
    match chars.next() {
        Some('&' | '§') => {
            let start = text.len() - chars.as_str().len();
            match chars.next() {
                Some('#') => {
                    let hex = text.get(start + 1..start + 7);
                    if hex.is_some_and(|h| h.bytes().all(|b| b.is_ascii_hexdigit())) { start + 7 } else { 0 }
                }
                Some(c) if "0123456789abcdefklmnorABCDEFKLMNOR".contains(c) => start + 1,
                _ => 0,
            }
        }
        Some('<') => match text.find('>') {
            Some(end)
                if end > 1
                    && text[1..].starts_with(|c: char| c.is_ascii_alphabetic() || "/#!".contains(c)) =>
            {
                end + 1
            }
            _ => 0,
        },
        _ => 0,
    }
}

/// Breaks a line at the first space after `width` visible characters. Colours, formats and the
/// indent go on in the next line.
pub(super) fn wrap(line: &str, width: usize, out: &mut Vec<String>) {
    let indent = line.len() - line.trim_start_matches(' ').len();
    let mut current = String::with_capacity(line.len());
    let (mut visible, mut active) = (0usize, String::new());
    let mut rest = line;
    while let Some(c) = rest.chars().next() {
        let code = code_len(rest);
        if code > 0 {
            let (code, after) = rest.split_at(code);
            // A colour ends the formats before it; formats and tags add up.
            let format = matches!(code.chars().nth(1), Some('k'..='o' | 'K'..='O'));
            if !code.starts_with('<') && !format || code == "<reset>" {
                active.clear();
            }
            active.push_str(code);
            current.push_str(code);
            rest = after;
            continue;
        }
        rest = &rest[c.len_utf8()..];
        if visible > width && c.is_whitespace() {
            out.push(std::mem::take(&mut current));
            current.extend(std::iter::repeat_n(' ', indent));
            current.push_str(&active);
            visible = indent;
        } else {
            current.push(c);
            visible += 1;
        }
    }
    out.push(current);
}

/// What a menu needs of the player who opens it.
pub(super) struct Viewer<'a> {
    pub(super) skills: &'a Arc<Skills>,
    pub(super) config: Arc<Config>,
    pub(super) data: Arc<PlayerData>,
    pub(super) player: Uuid,
    pub(super) name: String,
    /// The language of the player.
    pub(super) language: Language,
}

impl Viewer<'_> {
    /// A text with the placeholders of this module and of others filled in.
    pub(super) fn line(&self, line: &str) -> String {
        let filled = text::fill(line, |name| match name {
            "player" => Some(text::literal(&self.name)),
            _ => self.skills.answer(Some(self.player), name.strip_prefix("ecoskills_")?),
        });
        text::external(Some(self.player), &filled)
    }

    pub(super) fn stack(&self, item: &str, name: Option<&str>, lore: &[String]) -> Option<ItemStack> {
        let stack = ItemSpec::parse(item).ok()?.build(&self.skills.engine.items)?;
        self.dress(stack, name, lore)
    }

    pub(super) fn dress(&self, stack: ItemStack, name: Option<&str>, lore: &[String]) -> Option<ItemStack> {
        let mut meta = ItemMeta::new();
        if let Some(name) = name {
            meta = meta.name(text::item(&self.line(name)));
        }
        if !lore.is_empty() {
            meta = meta.lore(lore.iter().map(|l| text::item(&self.line(l))));
        }
        stack.with(&meta).ok()
    }

    /// The lines of a skill at a level: the long placeholders, then the short ones, wrapped.
    pub(super) fn about(&self, skill: &Skill, level: u32, lines: &[String]) -> Vec<String> {
        let width = usize::try_from(self.config.node.i64_or("gui.skill-icon.line-wrap", 32)).unwrap_or(32);
        let mut out = Vec::new();
        for line in Config::unfold(self.language, skill, level, lines) {
            wrap(&self.line(&self.skill_line(skill, level, &line)), width.max(8), &mut out);
        }
        out
    }

    /// One line of a skill. Experience is always that of the player.
    pub(super) fn skill_line(&self, skill: &Skill, level: u32, line: &str) -> String {
        let now = self.progress(skill);
        let line = text::fill(line, |name| {
            Some(match name {
                "current_xp" => nice(now.xp),
                "required_xp" => self.skills.required(skill, now.level),
                "percentage_progress" => nice(skill.curve.progress(now.level, now.xp) * 100.0),
                "rank" => self.skills.answer(Some(self.player), &format!("{}_leaderboard_rank", skill.id))?,
                _ => return None,
            })
        });
        self.config.about(self.language, &self.skills.slots, skill, level, &line)
    }

    pub(super) fn progress(&self, skill: &Skill) -> Progress {
        self.data.values(|v| v.skill(skill.slot)).unwrap_or_default()
    }

    /// The head of the player with their stats.
    pub(super) fn head(&self, more: bool) -> Option<ItemStack> {
        let node = &self.language.node(self.config.node.get("gui.player-info"));
        if !node.bool_or("enabled", true) {
            return None;
        }
        let mut lore = node.get("lore").strings();
        if more {
            lore.extend(node.get("view-more").strings());
        }
        let head = ItemStack::new(Key::of("minecraft:player_head").ok()?, 1).ok()?;
        let head =
            head.with(&ItemMeta::new().profile(&Profile::id(self.player).with_name(&self.name))).ok()?;
        self.dress(head, Some(&node.str_or("name", "%player%")), &lore)
    }

    /// Closes the menu.
    pub(super) fn close(&self, page: &mut Page, node: &Node) {
        self.button(page, node, "barrier", |ctx, player, _| ctx.player(player).close_menu());
    }

    /// A button from `item`, `name`, `lore` and its places.
    pub(super) fn button(
        &self,
        page: &mut Page,
        node: &Node,
        default: &str,
        action: impl Fn(&Ctx<'_>, Uuid, Click) -> Result<()> + Clone + Send + Sync + 'static,
    ) {
        if !node.bool_or("enabled", true) {
            return;
        }
        let item = node.get("item").text().or_else(|| node.get("material").text());
        let name = node.get("name").text();
        let lore = node.get("lore").strings();
        for slot in places(node, "location") {
            if let Some(stack) = self.stack(item.as_deref().unwrap_or(default), name.as_deref(), &lore) {
                page.button(slot, stack, action.clone());
            }
        }
    }

    /// `custom-slots`: items that run commands.
    pub(super) fn custom(&self, page: &mut Page, node: &Node) {
        for entry in node.list() {
            let commands = |key: &str| -> Arc<[String]> { entry.get(key).strings().into() };
            let all = [
                commands("left-click"),
                commands("right-click"),
                commands("shift-left-click"),
                commands("shift-right-click"),
            ];
            self.button(page, entry, "stone", move |_, player, click| {
                let [left, right, shift_left, shift_right] = &all;
                let commands = match click {
                    Click::Left => left,
                    Click::Right => right,
                    Click::ShiftLeft => shift_left,
                    Click::ShiftRight => shift_right,
                };
                if commands.is_empty() {
                    return Ok(());
                }
                let commands = Arc::clone(commands);
                // Once the click is over: a command may open another menu.
                scheduler::run_on(Owner::of_entity(player), 0, move |ctx| run(ctx, player, &commands))
                    .map(|_| ())
            });
        }
    }
}

/// Runs the commands of a custom slot, as the player or with `console:` in front as the console.
pub(super) fn run(ctx: &Ctx<'_>, player: Uuid, commands: &[String]) -> Result<()> {
    let name = Player::new(player).name()?;
    let world = ctx.entity(player).location()?.world;
    for command in commands {
        let (sender, line) = match command.strip_prefix("console:") {
            Some(line) => (Sender::Console, line),
            None => (Sender::Player(player), command.as_str()),
        };
        let line = text::fill_with(line.trim(), &[("player", &name)]);
        ctx.world(world).run_command(sender, line.trim_start_matches('/'))?;
    }
    Ok(())
}
