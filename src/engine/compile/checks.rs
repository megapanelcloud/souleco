//! Conditions, filters and values.

use crate::core::expr::doubtful_variables;

use super::*;

impl<'e> Compiler<'e> {
    /// Compiles a list of conditions.
    pub fn conditions(&mut self, at: &str, node: &Node) -> Box<[Test]> {
        let mut out = Vec::new();
        for c in node.list() {
            let id = c.str_or("id", "").to_ascii_lowercase().replace('-', "_");
            let at = format!("{at}, condition `{id}`");
            let inverse = c.bool_or("args.inverse", false) || c.bool_or("inverse", false);
            let (name, negated) = match id.strip_prefix("not_") {
                Some(rest) => (rest, true),
                None => (id.as_str(), false),
            };
            let added = self.engine.condition(name);
            let mut args = Args { compiler: self, node: c.get("args"), at: &at, used: Vec::new() };
            let built = match added {
                Some(build) => build(&mut args),
                None => conditions::build(name, &mut args),
            };
            let used = std::mem::take(&mut args.used);
            if built.is_some() {
                self.unused(&at, c.get("args"), &[&["inverse"], used.as_slice()].concat());
            }
            match built {
                Some(check) => out.push(Test { check, inverse: inverse != negated }),
                None => {
                    if !self.engine.is_switched_off(name) {
                        self.note(
                            &at,
                            "there is no such condition, or its arguments are wrong; it never holds",
                        );
                    }
                    out.push(Test { check: Box::new(Never), inverse: false });
                }
            }
        }
        out.sort_by_key(|t| t.check.cost());
        out.into()
    }

    /// Compiles a `filters` map.
    pub fn filters(&mut self, at: &str, node: &Node) -> Box<[Test]> {
        let mut out: Vec<Test> = Vec::new();
        for (key, value) in node.map() {
            let id = key.to_ascii_lowercase().replace('-', "_");
            let at = format!("{at}, filter `{id}`");
            let (name, inverse) = match id.strip_prefix("not_") {
                Some(rest) => (rest, true),
                None => (id.as_str(), false),
            };
            match filters::build(name, value, &at, self) {
                Some(check) => out.push(Test { check, inverse }),
                None => {
                    self.note(&at, "there is no such filter, or its value is wrong; nothing passes it");
                    out.push(Test { check: Box::new(Never), inverse: false });
                }
            }
        }
        out.sort_by_key(|t| t.check.cost());
        out.into()
    }

    /// Compiles a number or expression.
    pub fn num(&mut self, at: &str, node: &Node, default: f64) -> Num {
        let text = match node {
            Node::Null => return Num::Const(default),
            other => match other.text() {
                Some(text) => text,
                None => {
                    self.note(at, "a number is expected");
                    return Num::Const(default);
                }
            },
        };
        for name in doubtful_variables(&text) {
            let problem = "is no variable of SoulEco; it counts as 0 unless another plugin answers it";
            self.note(at, format_args!("`%{name}%` {problem}"));
        }
        match Num::parse(&text) {
            Ok(num) => num,
            Err(e) => {
                self.note(at, format_args!("`{text}`: {e}"));
                Num::Const(default)
            }
        }
    }

    /// Compiles a list of item strings.
    pub fn items(&mut self, at: &str, node: &Node) -> ItemTest {
        let mut notes = Vec::new();
        let test = ItemTest::compile(&node.strings(), &mut notes);
        for n in notes {
            self.note(at, n);
        }
        test
    }

    /// Compiles a list of names of a registry (`minecraft:block`), tags (`#logs`) included.
    pub fn keys(&mut self, at: &str, registry: &str, node: &Node) -> FastSet<Key> {
        let mut out = FastSet::default();
        for name in node.strings() {
            let name = name.trim().trim_start_matches('*').to_ascii_lowercase();
            if let Some(tag) = name.strip_prefix('#') {
                let tag = tag.strip_prefix("blocks_").or(tag.strip_prefix("items_")).unwrap_or(tag);
                match crate::core::lookup::tag_keys(registry, tag) {
                    Ok(keys) => out.extend(keys),
                    Err(e) => self.note(at, e),
                }
            } else {
                match Key::of(&namespaced(&name)) {
                    Ok(key) => {
                        out.insert(key);
                    }
                    Err(e) => self.note(at, format_args!("`{name}`: {e}")),
                }
            }
        }
        out
    }
}
