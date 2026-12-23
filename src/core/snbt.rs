//! SNBT: configuration values as component data, and the few plain maps read back.

use std::fmt::Write as _;

use crate::core::text::push_json;
use crate::core::yaml::Node;

/// A configuration value as SNBT. Nothing (`unbreakable:`) is an empty compound, as components
/// without a value are written.
#[must_use]
pub fn from_node(node: &Node) -> String {
    let mut out = String::new();
    write(node, &mut out);
    out
}

fn write(node: &Node, out: &mut String) {
    match node {
        Node::Null => out.push_str("{}"),
        Node::Bool(v) => {
            let _ = write!(out, "{v}");
        }
        Node::Int(v) => {
            let _ = write!(out, "{v}");
            if i32::try_from(*v).is_err() {
                out.push('L');
            }
        }
        Node::Float(v) => {
            let _ = write!(out, "{v:?}d");
        }
        Node::Str(v) => push_json(out, v),
        Node::List(entries) => {
            out.push('[');
            for (i, entry) in entries.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                write(entry, out);
            }
            out.push(']');
        }
        Node::Map(entries) => {
            out.push('{');
            for (i, (key, value)) in entries.iter().enumerate() {
                if i > 0 {
                    out.push(',');
                }
                push_json(out, key);
                out.push(':');
                write(value, out);
            }
            out.push('}');
        }
    }
}

/// Reads SNBT as the server writes components; `None` when it is something else.
#[must_use]
pub fn parse(text: &str) -> Option<Node> {
    let mut reader = Reader { rest: text, depth: 0 };
    let node = reader.value()?;
    reader.skip();
    reader.rest.is_empty().then_some(node)
}

struct Reader<'t> {
    rest: &'t str,
    depth: u32,
}

impl Reader<'_> {
    fn skip(&mut self) {
        self.rest = self.rest.trim_start();
    }

    fn eat(&mut self, c: char) -> bool {
        self.skip();
        let rest = self.rest.strip_prefix(c);
        self.rest = rest.unwrap_or(self.rest);
        rest.is_some()
    }

    fn value(&mut self) -> Option<Node> {
        self.depth += 1;
        if self.depth > 64 {
            return None;
        }
        let node = if self.eat('{') {
            let mut entries = Vec::new();
            while !self.eat('}') {
                self.skip();
                let key = match self.rest.chars().next()? {
                    '"' | '\'' => self.quoted()?,
                    _ => self.word(),
                };
                if !self.eat(':') {
                    return None;
                }
                entries.push((key.into(), self.value()?));
                if !self.eat(',') && !self.rest.starts_with('}') {
                    return None;
                }
            }
            Node::Map(entries)
        } else if self.eat('[') {
            // `[I;1,2]` is an array of integers.
            if self.rest.as_bytes().get(1) == Some(&b';') {
                self.rest = self.rest.get(2..)?;
            }
            let mut entries = Vec::new();
            while !self.eat(']') {
                entries.push(self.value()?);
                if !self.eat(',') && !self.rest.starts_with(']') {
                    return None;
                }
            }
            Node::List(entries)
        } else if self.rest.starts_with(['"', '\'']) {
            Node::Str(self.quoted()?.into())
        } else {
            plain(&self.word())?
        };
        self.depth -= 1;
        Some(node)
    }

    fn quoted(&mut self) -> Option<String> {
        let mut out = String::new();
        let mut chars = self.rest.char_indices();
        let (_, quote) = chars.next()?;
        while let Some((at, c)) = chars.next() {
            match c {
                c if c == quote => {
                    self.rest = self.rest.get(at + c.len_utf8()..)?;
                    return Some(out);
                }
                '\\' => match chars.next()?.1 {
                    'n' => out.push('\n'),
                    'u' => {
                        let code: String = chars.by_ref().take(4).map(|(_, c)| c).collect();
                        out.push(char::from_u32(u32::from_str_radix(&code, 16).ok()?).unwrap_or('\u{fffd}'));
                    }
                    other => out.push(other),
                },
                c => out.push(c),
            }
        }
        None
    }

    fn word(&mut self) -> String {
        self.skip();
        let end = self.rest.find([',', ':', '}', ']', ' ']).unwrap_or(self.rest.len());
        let (word, rest) = self.rest.split_at(end);
        self.rest = rest;
        word.to_owned()
    }
}

fn plain(word: &str) -> Option<Node> {
    match word {
        "" => return None,
        "true" => return Some(Node::Bool(true)),
        "false" => return Some(Node::Bool(false)),
        _ => {}
    }
    let whole = word.trim_end_matches(['b', 'B', 's', 'S', 'l', 'L']);
    if let Ok(v) = whole.parse() {
        return Some(Node::Int(v));
    }
    match word.trim_end_matches(['d', 'D', 'f', 'F']).parse() {
        Ok(v) if word.starts_with(|c: char| c.is_ascii_digit() || "-+.".contains(c)) => Some(Node::Float(v)),
        _ => Some(Node::Str(word.into())),
    }
}

/// The entries of a compound of names and whole numbers (`{"minecraft:sharpness":5}`), as
/// enchantments are stored. Anything else in it is skipped.
#[must_use]
pub fn numbers(text: &str) -> Vec<(String, i64)> {
    let node = parse(text).unwrap_or_default();
    node.map().iter().filter_map(|(k, v)| Some((k.to_string(), v.as_i64()?))).collect()
}

/// The words a text component shows, without its colours.
#[must_use]
pub fn words(component: &str) -> String {
    fn add(node: &Node, out: &mut String) {
        match node {
            Node::Str(text) => out.push_str(text),
            Node::List(entries) => entries.iter().for_each(|e| add(e, out)),
            Node::Map(_) => {
                add(node.get("text"), out);
                add(node.get("extra"), out);
            }
            _ => {}
        }
    }
    let mut out = String::new();
    add(&parse(component).unwrap_or_default(), &mut out);
    out
}

/// A 64-bit FNV-1a hash: the same text has the same hash on every start and every machine.
#[must_use]
pub fn hash(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_components() {
        let node = Node::parse(
            "food:\n  nutrition: 12\n  saturation: 2.5\n  can_always_eat: false\nunbreakable:\n\
             rules:\n  - blocks: \"#minecraft:mineable/pickaxe\"\n    note: 'say \"hi\"'\n",
        )
        .unwrap();
        assert_eq!(
            from_node(&node),
            "{\"food\":{\"nutrition\":12,\"saturation\":2.5d,\"can_always_eat\":false},\
             \"unbreakable\":{},\"rules\":[{\"blocks\":\"#minecraft:mineable/pickaxe\",\
             \"note\":\"say \\\"hi\\\"\"}]}"
        );
        assert_eq!(from_node(&Node::Int(5_000_000_000)), "5000000000L");
        assert_eq!(from_node(&Node::Float(2.0)), "2.0d");
    }

    #[test]
    fn reads_enchantments() {
        assert_eq!(numbers("{}"), []);
        assert_eq!(
            numbers("{\"minecraft:sharpness\":5, 'souleco:razor': 3b,unbreaking:1}"),
            [("minecraft:sharpness".into(), 5), ("souleco:razor".into(), 3), ("unbreaking".into(), 1)]
        );
        assert_eq!(numbers("nonsense"), []);
    }

    #[test]
    fn reads_what_it_writes() {
        let text = r#"{"a":[1,-2.5d,"x\"y"],"b":{"c":true},"d":{}}"#;
        assert_eq!(from_node(&parse(text).unwrap()), text);
        assert_eq!(parse("[I;1,2]"), Some(Node::List(vec![Node::Int(1), Node::Int(2)])));
        for broken in ["{a:1", "[1", "\"x", "{a 1}", "", "1 2"] {
            assert_eq!(parse(broken), None, "{broken}");
        }
        assert_eq!(parse(&"[".repeat(5000)), None);
    }

    #[test]
    fn reads_the_words_of_a_name() {
        assert_eq!(words("\"Blade\""), "Blade");
        let styled = r#"{"extra":[{"color":"red","text":"M"},"ithril"],"italic":0b,"text":""}"#;
        assert_eq!(words(styled), "Mithril");
        assert_eq!(words(""), "");
    }

    #[test]
    fn hashes_are_stable() {
        assert_eq!(hash(""), 0xcbf2_9ce4_8422_2325);
        assert_eq!(hash("a"), 0xaf63_dc4c_8601_ec8c);
    }
}
