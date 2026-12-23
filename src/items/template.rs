//! `template:` in an item file: settings taken from files whose name starts with `_`.

use std::path::Path;

use crate::core::files::read_text;
use crate::core::util::FastMap;
use crate::core::yaml::{Node, same_key};

/// The templates by name, without the `_` of their files.
pub type Templates = FastMap<String, Node>;

/// Reads every `_name.yml` below a folder.
pub fn load(folder: &Path, notes: &mut Vec<String>) -> Templates {
    let mut out = Templates::default();
    walk(folder, 0, &mut out, notes);
    out
}

fn walk(folder: &Path, depth: usize, out: &mut Templates, notes: &mut Vec<String>) {
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for path in entries.flatten().map(|e| e.path()) {
        if path.is_dir() {
            if depth < 8 {
                walk(&path, depth + 1, out, notes);
            }
            continue;
        }
        let name = path.file_stem().and_then(|s| s.to_str()).and_then(|s| s.strip_prefix('_'));
        let (Some(name), true) = (name, path.extension().is_some_and(|e| e == "yml")) else {
            continue;
        };
        match read_text(&path).and_then(|text| Node::parse(&text)) {
            Ok(node) => {
                out.insert(name.to_ascii_lowercase(), node);
            }
            Err(e) => notes.push(format!("the template {}: {e}", path.display())),
        }
    }
}

/// The definition with everything its templates give and it does not set itself. Later templates
/// win over earlier ones.
pub fn resolve(node: &Node, templates: &Templates, note: &mut impl FnMut(String)) -> Node {
    let mut out = Node::Null;
    for name in node.get("template").strings() {
        let parent = one(&name, templates, &mut Vec::new(), note);
        out = merge(out, &parent);
    }
    without_template(merge(out, node))
}

fn one(name: &str, all: &Templates, seen: &mut Vec<String>, note: &mut impl FnMut(String)) -> Node {
    let name = name.trim().trim_start_matches('_').to_ascii_lowercase();
    let Some(node) = all.get(&name) else {
        note(format!("there is no template `{name}` (a file `_{name}.yml`)"));
        return Node::Null;
    };
    if seen.contains(&name) {
        note(format!("the template `{name}` contains itself"));
        return Node::Null;
    }
    seen.push(name);
    let mut out = Node::Null;
    for parent in node.get("template").strings() {
        let parent = one(&parent, all, seen, note);
        out = merge(out, &parent);
    }
    seen.pop();
    without_template(merge(out, node))
}

fn without_template(node: Node) -> Node {
    match node {
        Node::Map(mut entries) => {
            entries.retain(|(k, _)| &**k != "template");
            Node::Map(entries)
        }
        other => other,
    }
}

/// `over` on top of `base`: maps are joined, everything else is replaced.
fn merge(base: Node, over: &Node) -> Node {
    match (base, over) {
        (Node::Map(mut entries), Node::Map(new)) => {
            for (key, value) in new {
                match entries.iter_mut().find(|(k, _)| same_key(k, key)) {
                    Some((_, old)) => *old = merge(std::mem::take(old), value),
                    None => entries.push((key.clone(), value.clone())),
                }
            }
            Node::Map(entries)
        }
        (base, Node::Null) => base,
        (_, over) => over.clone(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn templates(texts: &[(&str, &str)]) -> Templates {
        texts.iter().map(|(n, t)| ((*n).to_owned(), Node::parse(t).unwrap())).collect()
    }

    #[test]
    fn merges_in_order() {
        let all = templates(&[
            ("sword", "item:\n  item: iron_sword\n  lore: [a]\nslot: mainhand"),
            ("rare", "template: sword\nrarity: rare\nitem:\n  components:\n    max_damage: 5"),
        ]);
        let node =
            Node::parse("template: [sword, rare]\nitem:\n  lore: [b]\n  components:\n    damage: 1").unwrap();
        let mut notes = Vec::new();
        let out = resolve(&node, &all, &mut |n| notes.push(n));
        assert!(notes.is_empty(), "{notes:?}");
        assert_eq!(out.str_or("item.item", ""), "iron_sword");
        assert_eq!(out.get("item.lore").strings(), ["b"]);
        assert_eq!(out.i64_or("item.components.max_damage", 0), 5);
        assert_eq!(out.i64_or("item.components.damage", 0), 1);
        assert_eq!((out.str_or("rarity", ""), out.has("template")), ("rare".into(), false));
    }

    #[test]
    fn notes_missing_and_circular() {
        let all = templates(&[("a", "template: b\nx: 1"), ("b", "template: a\ny: 2")]);
        let mut notes = Vec::new();
        let out = resolve(&Node::parse("template: [a, c]").unwrap(), &all, &mut |n| notes.push(n));
        assert_eq!((out.i64_or("x", 0), out.i64_or("y", 0)), (1, 2));
        assert_eq!(notes.len(), 2, "{notes:?}");
    }
}
