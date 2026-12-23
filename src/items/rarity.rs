//! Rarities: a few lines at the end of an item's lore.

use crate::core::files::Definition;
use crate::core::util::FastMap;
use crate::core::yaml::Node;

/// The rarity that shows nothing.
const NONE: &str = "none";

/// The loaded rarities with their settings.
#[derive(Default)]
pub struct Rarities {
    lore: FastMap<String, Vec<String>>,
    /// The rarity of items that name none.
    default: Option<String>,
    /// Whether items show their rarity.
    enabled: bool,
    /// Whether an empty line goes in front.
    blank_line: bool,
}

impl Rarities {
    /// Reads the settings (`rarity:` of `config.yml`) and the files.
    pub fn load(config: &Node, definitions: Vec<Definition>, notes: &mut Vec<String>) -> Rarities {
        let mut out = Rarities {
            enabled: config.bool_or("enabled", false),
            blank_line: config.bool_or("blank-lore-line", true),
            ..Rarities::default()
        };
        for def in definitions {
            if out.enabled && !def.node.get("items").list().is_empty() {
                let path = &def.path;
                notes.push(format!("{path}: `items` has no effect, only custom items show a rarity"));
            }
            out.lore.insert(def.id, def.node.get("lore").strings());
        }
        if config.bool_or("display-default", true) {
            let default = config.str_or("default", "common");
            if out.lore.contains_key(&default) {
                out.default = Some(default);
            } else if out.enabled {
                notes.push(format!("items/config.yml: there is no rarity `{default}`"));
            }
        }
        out
    }

    /// How many there are.
    #[must_use]
    pub fn count(&self) -> usize {
        self.lore.len()
    }

    /// The rarity of an item: the one it names or the default.
    pub fn of(&self, name: Option<&str>, problem: &mut impl FnMut(&str)) -> Option<String> {
        match name.map(|n| n.trim().to_ascii_lowercase()) {
            Some(name) if self.lore.contains_key(&name) => Some(name),
            Some(name) => {
                problem(&format!("there is no rarity `{name}`"));
                None
            }
            None => self.default.clone(),
        }
    }

    /// The lines a rarity adds to the lore.
    #[must_use]
    pub fn lore(&self, name: Option<&str>) -> Vec<String> {
        let lines = name.filter(|n| self.enabled && *n != NONE).and_then(|n| self.lore.get(n));
        match lines {
            Some(lines) if !lines.is_empty() => {
                let blank = self.blank_line.then(String::new);
                blank.into_iter().chain(lines.iter().cloned()).collect()
            }
            _ => Vec::new(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn load(config: &str) -> Rarities {
        let def = |id: &str, text: &str| Definition {
            id: id.to_owned(),
            path: format!("{id}.yml"),
            node: Node::parse(text).unwrap(),
        };
        let defs = vec![def("common", "lore: ['&aCOMMON']"), def("none", "weight: 100")];
        Rarities::load(&Node::parse(config).unwrap(), defs, &mut Vec::new())
    }

    #[test]
    fn adds_lines() {
        let r = load("enabled: true\ndefault: common");
        let mut problems = Vec::new();
        let mut problem = |p: &str| problems.push(p.to_owned());
        assert_eq!(r.of(None, &mut problem).as_deref(), Some("common"));
        assert_eq!(r.lore(Some("common")), ["", "&aCOMMON"]);
        assert!(r.lore(Some("none")).is_empty() && r.lore(None).is_empty());
        assert_eq!(r.of(Some("epic"), &mut problem), None);
        assert_eq!(problems.len(), 1);
    }

    #[test]
    fn off_shows_nothing() {
        assert!(load("enabled: false").lore(Some("common")).is_empty());
        assert_eq!(load("enabled: true\ndisplay-default: false").of(None, &mut |_| ()), None);
        assert_eq!(load("enabled: true\nblank-lore-line: false").lore(Some("common")), ["&aCOMMON"]);
    }
}
