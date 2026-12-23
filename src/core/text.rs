//! Texts of the configuration: legacy codes (`&a`, `&l`, `&#rrggbb`), `<#rrggbb>` and
//! `MiniMessage` tags in one string, and `%name%` placeholders.

use std::fmt::Write as _;

use soulshale_plugin::{Text, Uuid, services};

const NAMES: [&str; 16] = [
    "black",
    "dark_blue",
    "dark_green",
    "dark_aqua",
    "dark_red",
    "dark_purple",
    "gold",
    "gray",
    "dark_gray",
    "blue",
    "green",
    "aqua",
    "red",
    "light_purple",
    "yellow",
    "white",
];

/// Turns legacy codes into `MiniMessage` tags. A colour ends every format before it, as in the
/// game; `keep` is repeated after each reset (used to keep item texts upright).
fn to_mini(text: &str, keep: &str) -> String {
    let mut out = String::with_capacity(text.len() + 32);
    out.push_str(keep);
    let mut chars = text.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        if c != '&' && c != '§' {
            out.push(c);
            continue;
        }
        let rest = &text[at + c.len_utf8()..];
        if let Some(hex) = rest.strip_prefix('#').and_then(|h| h.get(..6))
            && hex.bytes().all(|b| b.is_ascii_hexdigit())
        {
            let _ = write!(out, "<reset>{keep}<#{hex}>");
            for _ in 0..7 {
                chars.next();
            }
            continue;
        }
        let tag = match rest.chars().next().map(|c| c.to_ascii_lowercase()) {
            Some(d @ ('0'..='9' | 'a'..='f')) => {
                let name = NAMES[d.to_digit(16).unwrap_or(15) as usize];
                format!("<reset>{keep}<{name}>")
            }
            Some('k') => "<obfuscated>".to_owned(),
            Some('l') => "<bold>".to_owned(),
            Some('m') => "<strikethrough>".to_owned(),
            Some('n') => "<underlined>".to_owned(),
            Some('o') => "<italic>".to_owned(),
            Some('r') => format!("<reset>{keep}"),
            _ => {
                out.push(c);
                continue;
            }
        };
        out.push_str(&tag);
        chars.next();
    }
    gradients(&out)
}

/// Turns the split form of a gradient, `<g:#a>text</g:#b>` (or `gradient`), into the
/// `MiniMessage` form `<gradient:#a:#b>text</gradient>`.
fn gradients(text: &str) -> String {
    const FORMS: [(&str, &str); 2] = [("<g:", "</g:"), ("<gradient:", "</gradient:")];
    let mut out = text.to_owned();
    for (open, close) in FORMS {
        let mut from = 0;
        while let Some(start) = out[from..].find(open).map(|i| i + from) {
            let body = start + open.len();
            let Some(open_end) = out[body..].find('>').map(|i| i + body) else {
                break;
            };
            let Some(close_at) = out[open_end..].find(close).map(|i| i + open_end) else {
                break;
            };
            let to = close_at + close.len();
            let Some(close_end) = out[to..].find('>').map(|i| i + to) else {
                break;
            };
            let replaced = format!(
                "<gradient:{}:{}>{}</gradient>",
                &out[body..open_end],
                &out[to..close_end],
                &out[open_end + 1..close_at]
            );
            out.replace_range(start..=close_end, &replaced);
            from = start + replaced.len();
        }
    }
    out
}

/// A text for chat, menus titles and the action bar.
#[must_use]
pub fn colored(text: &str) -> Text {
    Text::mini(&to_mini(text, ""))
}

/// A text for item names and lore: not italic unless it says so.
#[must_use]
pub fn item(text: &str) -> Text {
    Text::mini(&to_mini(text, "<!italic>"))
}

/// The text as a JSON component, for data pack files.
#[must_use]
pub fn json(text: &str) -> String {
    let text = colored(text);
    if text.is_json() {
        text.as_str().to_owned()
    } else {
        let mut out = String::from("{\"text\":");
        push_json(&mut out, text.as_str());
        out.push('}');
        out
    }
}

/// Appends a JSON string with its quotes.
pub fn push_json(out: &mut String, text: &str) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            c if u32::from(c) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

/// The words without colour codes and tags, for the console, ids and searches.
#[must_use]
pub fn plain(text: &str) -> String {
    let mini = to_mini(text, "");
    let mut out = String::with_capacity(mini.len());
    let mut rest = mini.as_str();
    while let Some(start) = rest.find('<') {
        out.push_str(&rest[..start]);
        let tail = &rest[start..];
        match tail.find('>') {
            // Only things that look like a tag go; `a < b` stays.
            Some(end)
                if end > 1
                    && tail[1..].starts_with(|c: char| c.is_ascii_alphabetic() || "/#!".contains(c)) =>
            {
                rest = &tail[end + 1..];
            }
            _ => {
                out.push('<');
                rest = &tail[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

/// A text a player chose (an item or mob name) without what would act as a tag, colour code or
/// placeholder once it is part of a message.
#[must_use]
pub fn literal(text: &str) -> String {
    text.chars().filter(|c| !matches!(c, '<' | '>' | '&' | '§' | '%') && !c.is_control()).collect()
}

/// Replaces `%name%` with what `f` answers; names it does not know stay as they are.
pub fn fill(text: &str, mut f: impl FnMut(&str) -> Option<String>) -> String {
    let mut out = String::with_capacity(text.len() + 16);
    let mut rest = text;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let tail = &rest[start + 1..];
        match tail.find('%') {
            Some(end) if !tail[..end].contains(char::is_whitespace) && end > 0 => {
                match f(&tail[..end]) {
                    Some(value) => {
                        out.push_str(&value);
                        rest = &tail[end + 1..];
                    }
                    // The closing sign may open the next name.
                    None => {
                        out.push('%');
                        out.push_str(&tail[..end]);
                        rest = &tail[end..];
                    }
                }
            }
            _ => {
                out.push('%');
                rest = tail;
            }
        }
    }
    out.push_str(rest);
    out
}

/// [`fill`] with a list of names and values.
#[must_use]
pub fn fill_with(text: &str, values: &[(&str, &str)]) -> String {
    fill(text, |name| values.iter().find(|(n, _)| *n == name).map(|(_, v)| (*v).to_owned()))
}

/// Resolves the placeholders other plugins provide (through the server's placeholder service,
/// which soulshale-placeholders fills). Costs nothing for a text without `%`.
#[must_use]
pub fn external(player: Option<Uuid>, text: &str) -> String {
    if !text.contains('%') {
        return text.to_owned();
    }
    services::resolve_placeholders(player, text).unwrap_or_else(|_| text.to_owned())
}

/// Like [`external`], but every answer goes through `clean`; `None` when it refuses one.
#[must_use]
pub fn external_cleaned(
    player: Option<Uuid>,
    text: &str,
    clean: impl Fn(&str) -> Option<String>,
) -> Option<String> {
    cleaned(text, |token| external(player, token), clean)
}

fn cleaned(
    text: &str,
    mut resolve: impl FnMut(&str) -> String,
    clean: impl Fn(&str) -> Option<String>,
) -> Option<String> {
    let mut refused = false;
    let out = fill(text, |name| {
        let token = format!("%{name}%");
        let answer = resolve(&token);
        if answer == token {
            return None;
        }
        let answer = clean(&answer);
        refused |= answer.is_none();
        Some(answer.unwrap_or_default())
    });
    (!refused).then_some(out)
}

/// An answer that may be part of a command: one word, so that it cannot shift its arguments.
#[must_use]
pub fn one_word(answer: &str) -> Option<String> {
    let fits = !answer.is_empty() && !answer.contains(|c: char| c.is_whitespace() || c.is_control());
    fits.then(|| answer.to_owned())
}

/// An answer that may be part of a message: colour codes stay, what would be a tag goes.
#[must_use]
pub fn no_tags(answer: &str) -> Option<String> {
    Some(answer.chars().filter(|c| !matches!(c, '<' | '>') && !c.is_control()).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn answers_of_other_plugins_are_cleaned() {
        let resolve = |token: &str| match token {
            "%nick%" => "a b".to_owned(),
            "%rank%" => "<click:run_command:/op>&6VIP".to_owned(),
            other => other.to_owned(),
        };
        assert_eq!(cleaned("say %nick%", resolve, one_word), None);
        assert_eq!(cleaned("%rank% %x% hi", resolve, no_tags).unwrap(), "click:run_command:/op&6VIP %x% hi");
        assert_eq!(cleaned("give %x% 1", resolve, one_word).unwrap(), "give %x% 1");
    }

    #[test]
    fn legacy_and_mini_mix() {
        assert_eq!(to_mini("&aHi &lyou", ""), "<reset><green>Hi <bold>you");
        assert_eq!(to_mini("&#ff8800x<bold>y", ""), "<reset><#ff8800>x<bold>y");
        assert_eq!(to_mini("a & b &", ""), "a & b &");
        assert_eq!(to_mini("&7x", "<!italic>"), "<!italic><reset><!italic><gray>x");
        assert_eq!(
            to_mini("a <g:#ffffff>x</g:#000000> b <g:#111111>y</g:#222222>", ""),
            "a <gradient:#ffffff:#000000>x</gradient> b <gradient:#111111:#222222>y</gradient>"
        );
        assert_eq!(to_mini("<g:#ffffff>x", ""), "<g:#ffffff>x");
        assert_eq!(plain("&#f5aa42🍖 &lSaturation<gray> 1 < 2"), "🍖 Saturation 1 < 2");
    }

    #[test]
    fn json_components() {
        assert_eq!(json("plain \"x\""), "{\"text\":\"plain \\\"x\\\"\"}");
        assert!(json("&aRazor").contains("\"green\""));
    }

    #[test]
    fn chosen_names_are_harmless() {
        assert_eq!(literal("<click:run_command:/op x>Hi</click>"), "click:run_command:/op xHi/click");
        assert_eq!(literal("%player_ip%\n&4Bob"), "player_ip4Bob");
    }

    #[test]
    fn fills_placeholders() {
        assert_eq!(fill_with("a %x% b %y% c", &[("x", "1")]), "a 1 b %y% c");
        assert_eq!(fill_with("50%%x%", &[("x", "1")]), "50%1");
        assert_eq!(fill_with("100% sure %x%", &[("x", "1")]), "100% sure 1");
        assert_eq!(fill_with("%", &[]), "%");
        assert_eq!(fill_with("%unknown%x%", &[("x", "1")]), "%unknown1");
    }
}
