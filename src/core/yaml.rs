//! [`Node`]: a parsed YAML document with lenient typed access.
//!
//! Keys match with `-` and `_` treated alike, because the configuration format uses both, and
//! `yes`/`no`/`on`/`off` read as booleans. A missing path is [`Node::Null`], so reading never
//! fails: callers give the default.

use yaml_rust2::{Yaml, YamlLoader};

/// A YAML value.
#[derive(Clone, Debug, Default, PartialEq)]
pub enum Node {
    /// Nothing (also every missing path).
    #[default]
    Null,
    /// `true` or `false`.
    Bool(bool),
    /// A whole number.
    Int(i64),
    /// A decimal number.
    Float(f64),
    /// A text.
    Str(Box<str>),
    /// A list.
    List(Vec<Node>),
    /// A map in file order.
    Map(Vec<(Box<str>, Node)>),
}

static NULL: Node = Node::Null;

/// Whether two keys are the same with `-` and `_` treated alike.
#[must_use]
pub fn same_key(a: &str, b: &str) -> bool {
    let fold = |c: u8| if c == b'-' { b'_' } else { c };
    a.len() == b.len() && a.bytes().zip(b.bytes()).all(|(x, y)| fold(x) == fold(y))
}

impl Node {
    /// Parses the first document of `text`; an empty file is [`Node::Null`].
    pub fn parse(text: &str) -> Result<Node, String> {
        let text = text.strip_prefix('\u{feff}').unwrap_or(text);
        let mut docs = YamlLoader::load_from_str(text).map_err(|e| e.to_string())?;
        Ok(if docs.is_empty() { Node::Null } else { Node::from_yaml(docs.swap_remove(0)) })
    }

    fn from_yaml(yaml: Yaml) -> Node {
        match yaml {
            Yaml::Real(text) => text.parse().map_or_else(|_| Node::Str(text.into()), Node::Float),
            Yaml::Integer(v) => Node::Int(v),
            Yaml::String(v) => Node::Str(v.into()),
            Yaml::Boolean(v) => Node::Bool(v),
            Yaml::Array(v) => Node::List(v.into_iter().map(Node::from_yaml).collect()),
            Yaml::Hash(v) => Node::Map(
                v.into_iter()
                    .filter_map(|(k, v)| {
                        let key = Node::from_yaml(k).text()?;
                        Some((key.into(), Node::from_yaml(v)))
                    })
                    .collect(),
            ),
            Yaml::Alias(_) | Yaml::Null | Yaml::BadValue => Node::Null,
        }
    }

    /// The value at a dotted path (`villager.enabled`), [`Node::Null`] when it is missing.
    #[must_use]
    pub fn get(&self, path: &str) -> &Node {
        let mut node = self;
        for part in path.split('.') {
            let Node::Map(entries) = node else {
                return &NULL;
            };
            match entries.iter().find(|(k, _)| same_key(k, part)) {
                Some((_, v)) => node = v,
                None => return &NULL,
            }
        }
        node
    }

    /// Whether the path exists and is not null.
    #[must_use]
    pub fn has(&self, path: &str) -> bool {
        *self.get(path) != Node::Null
    }

    /// A scalar as text; `None` for null, lists and maps.
    #[must_use]
    pub fn text(&self) -> Option<String> {
        match self {
            Node::Bool(v) => Some(v.to_string()),
            Node::Int(v) => Some(v.to_string()),
            Node::Float(v) => Some(v.to_string()),
            Node::Str(v) => Some(v.to_string()),
            Node::Null | Node::List(_) | Node::Map(_) => None,
        }
    }

    /// The text of a string value.
    #[must_use]
    pub fn as_str(&self) -> Option<&str> {
        match self {
            Node::Str(v) => Some(v),
            _ => None,
        }
    }

    /// A number (a numeric string too).
    #[must_use]
    #[allow(clippy::cast_precision_loss, reason = "configuration numbers are small")]
    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Node::Int(v) => Some(*v as f64),
            Node::Float(v) => Some(*v),
            Node::Str(v) => v.trim().parse().ok(),
            _ => None,
        }
        .filter(|v: &f64| v.is_finite())
    }

    /// A whole number (a decimal is cut off).
    #[must_use]
    #[allow(clippy::cast_possible_truncation, reason = "saturates, which is what we want")]
    pub fn as_i64(&self) -> Option<i64> {
        match self {
            Node::Int(v) => Some(*v),
            _ => self.as_f64().map(|v| v as i64),
        }
    }

    /// A boolean; `yes`, `no`, `on` and `off` too.
    #[must_use]
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            Node::Bool(v) => Some(*v),
            Node::Str(v) => match v.trim().to_ascii_lowercase().as_str() {
                "true" | "yes" | "on" => Some(true),
                "false" | "no" | "off" => Some(false),
                _ => None,
            },
            _ => None,
        }
    }

    /// The text at a path, or a default.
    #[must_use]
    pub fn str_or(&self, path: &str, default: &str) -> String {
        self.get(path).text().unwrap_or_else(|| default.to_owned())
    }

    /// The number at a path, or a default.
    #[must_use]
    pub fn f64_or(&self, path: &str, default: f64) -> f64 {
        self.get(path).as_f64().unwrap_or(default)
    }

    /// The whole number at a path, or a default.
    #[must_use]
    pub fn i64_or(&self, path: &str, default: i64) -> i64 {
        self.get(path).as_i64().unwrap_or(default)
    }

    /// The boolean at a path, or a default.
    #[must_use]
    pub fn bool_or(&self, path: &str, default: bool) -> bool {
        self.get(path).as_bool().unwrap_or(default)
    }

    /// The entries of a list; empty for anything else.
    #[must_use]
    pub fn list(&self) -> &[Node] {
        match self {
            Node::List(v) => v,
            _ => &[],
        }
    }

    /// The entries of a map in file order; empty for anything else.
    #[must_use]
    pub fn map(&self) -> &[(Box<str>, Node)] {
        match self {
            Node::Map(v) => v,
            _ => &[],
        }
    }

    /// The texts of a list, or the one text of a scalar.
    #[must_use]
    pub fn strings(&self) -> Vec<String> {
        match self {
            Node::List(v) => v.iter().filter_map(Node::text).collect(),
            other => other.text().into_iter().collect(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_values_leniently() {
        let n = Node::parse("a-b: 1\nc:\n  d_e: 'yes'\n  f: 2.5\n  g: [x, 2]\nh: \"7\"\n").unwrap();
        assert_eq!(n.i64_or("a_b", 0), 1);
        assert!(n.bool_or("c.d-e", false));
        assert!((n.f64_or("c.f", 0.0) - 2.5).abs() < 1e-9);
        assert_eq!(n.get("c.g").strings(), ["x", "2"]);
        assert_eq!(n.get("h").strings(), ["7"]);
        assert_eq!(n.i64_or("h", 0), 7);
        assert_eq!(n.get("c.missing.deeper"), &Node::Null);
        assert!(!n.has("nope"));
    }

    #[test]
    fn broken_and_empty_documents() {
        assert!(Node::parse("a: [1").is_err());
        assert_eq!(Node::parse("").unwrap(), Node::Null);
        assert_eq!(Node::parse("\u{feff}a: 1").unwrap().i64_or("a", 0), 1);
        assert_eq!(Node::parse("a: .inf").unwrap().get("a").as_f64(), None);
    }
}
