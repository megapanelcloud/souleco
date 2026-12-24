//! German next to English. A text is looked up by its wording as the files have it, so what an
//! admin changed stays as written, and `translations.yml` can add to the tables.
//!
//! What a player reads for themselves (chat, menus, action bar) follows the language of their
//! game. What is stored on items is the same for everybody and follows `item-language` in
//! `config.yml`.

use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, RwLock};

use soulshale_plugin::Uuid;

use crate::core::files;
use crate::core::util::{FastMap, Id, id, read, write};
use crate::core::yaml::Node;

/// A language SoulEco has texts in.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Language {
    #[default]
    English,
    German,
}

type Table = FastMap<Box<str>, Box<str>>;

/// The tables of English and German.
type Tables = [Table; 2];

static TABLES: LazyLock<RwLock<Arc<Tables>>> = LazyLock::new(|| RwLock::new(Arc::new(built_in())));
static READERS: LazyLock<RwLock<FastMap<Id, Language>>> = LazyLock::new(RwLock::default);
static GERMAN_ITEMS: AtomicBool = AtomicBool::new(false);

fn add(table: &mut Table, node: &Node) {
    for (from, to) in node.map() {
        if let Some(to) = to.text() {
            table.insert(from.clone(), to.into());
        }
    }
}

fn built_in() -> Tables {
    ["translations/en.yml", "translations/de.yml"].map(|name| {
        let mut table = Table::default();
        add(&mut table, &Node::parse(files::default_text(name)).unwrap_or_default());
        table
    })
}

impl Language {
    /// The language of a client's locale, such as `de_at`; English for all others.
    #[must_use]
    pub fn of_locale(locale: &str) -> Language {
        let code = locale.split(['_', '-']).next().unwrap_or_default();
        if code.eq_ignore_ascii_case("de") { Language::German } else { Language::English }
    }

    /// A text as readers of this language see it.
    #[must_use]
    pub fn tr(self, text: &str) -> String {
        let tables = Arc::clone(&read(&TABLES));
        let [english, german] = &*tables;
        let table = if self == Language::German { german } else { english };
        table.get(text).map_or_else(|| text.to_owned(), |found| found.to_string())
    }

    /// Lines as readers of this language see them.
    #[must_use]
    pub fn lines(self, lines: &[String]) -> Vec<String> {
        lines.iter().map(|line| self.tr(line)).collect()
    }

    /// A text of a file: a whole wording, or an item description with a wording as its name.
    fn value(self, text: &str) -> String {
        if let Some((head, rest)) = text.split_once("name:\"")
            && let Some((name, tail)) = rest.split_once('"')
        {
            return format!("{head}name:\"{}\"{tail}", self.tr(name));
        }
        self.tr(text)
    }

    /// A part of a file with every text in this language.
    #[must_use]
    pub fn node(self, node: &Node) -> Node {
        match node {
            Node::Str(text) => Node::Str(self.value(text).into()),
            Node::List(list) => Node::List(list.iter().map(|n| self.node(n)).collect()),
            Node::Map(map) => Node::Map(map.iter().map(|(k, n)| (k.clone(), self.node(n))).collect()),
            other => other.clone(),
        }
    }
}

/// Reads `item-language` and the admin's own translations.
pub fn reload(dir: &Path, config: &Node, notes: &mut Vec<String>) {
    let items = config.str_or("item-language", "en");
    if !["en", "de"].contains(&items.as_str()) {
        notes.push(format!("config.yml: item-language is `en` or `de`, not `{items}`"));
    }
    GERMAN_ITEMS.store(items == "de", Ordering::Relaxed);
    let mut tables = built_in();
    if dir.join("translations.yml").exists() {
        let own = files::load(dir, "translations.yml", notes);
        for (table, code) in tables.iter_mut().zip(["en", "de"]) {
            add(table, own.get(code));
        }
    }
    *write(&TABLES) = Arc::new(tables);
}

/// The language of what is stored on items.
#[must_use]
pub fn items() -> Language {
    if GERMAN_ITEMS.load(Ordering::Relaxed) { Language::German } else { Language::English }
}

/// The language a player reads; English until their client has told it.
#[must_use]
pub fn of(player: Uuid) -> Language {
    read(&READERS).get(&id(player)).copied().unwrap_or_default()
}

/// The language of a reader who may be the console.
#[must_use]
pub fn of_reader(player: Option<Uuid>) -> Language {
    player.map(of).unwrap_or_default()
}

/// Remembers the locale a client told.
pub fn set_locale(player: Uuid, locale: &str) {
    write(&READERS).insert(id(player), Language::of_locale(locale));
}

/// Forgets a player who left.
pub fn forget(player: Uuid) {
    write(&READERS).remove(&id(player));
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::BTreeSet;

    /// The `%name%` placeholders of a text.
    fn names(text: &str) -> BTreeSet<&str> {
        text.split('%')
            .skip(1)
            .step_by(2)
            .filter(|n| {
                !n.is_empty() && n.bytes().all(|b| b.is_ascii_lowercase() || b == b'_' || b.is_ascii_digit())
            })
            .collect()
    }

    #[test]
    fn translations_keep_their_placeholders() {
        let [english, german] = built_in();
        assert!(german.len() > 500, "{}", german.len());
        for (from, to) in english.iter().chain(&german) {
            assert_eq!(names(from), names(to), "{from} -> {to}");
        }
    }

    #[test]
    fn only_known_wordings_change() {
        assert_eq!(Language::German.tr("&cClose"), "&cSchließen");
        assert_eq!(Language::German.tr("&cMy own close"), "&cMy own close");
        assert_eq!(Language::English.tr("&cClose"), "&cClose");
        assert_eq!(Language::English.tr("&6&lTalismans&r &8» &r"), "&#8fd3ff&lSoulEco &8» &r");
        assert_eq!(Language::of_locale("de_CH"), Language::German);
        assert_eq!(Language::of_locale("en_us"), Language::English);
        let node = Node::parse("a: {name: '&cClose', lore: ['&eGo Back']}").unwrap();
        assert_eq!(Language::German.node(&node).str_or("a.name", ""), "&cSchließen");
    }

    #[test]
    fn every_shipped_name_and_description_has_german() {
        let [_, german] = built_in();
        let missing: Vec<String> = files::DEFAULTS
            .iter()
            .filter(|(file, _)| !file.contains("_example") && !file.starts_with("translations/"))
            .flat_map(|(file, text)| {
                let node = Node::parse(text).unwrap_or_default();
                ["name", "display-name", "description", "title"].map(|key| (file, node.get(key).text()))
            })
            .filter_map(|(file, text)| Some((file, text?)))
            .filter(|(_, text)| !german.contains_key(text.as_str()))
            .map(|(file, text)| format!("{file}: {text}"))
            .collect();
        assert!(missing.is_empty(), "{missing:#?}");
    }

    #[test]
    fn names_inside_item_descriptions_are_translated() {
        let item = "barrier name:\"&cClose\" amount:2";
        assert_eq!(Language::German.value(item), "barrier name:\"&cSchließen\" amount:2");
        assert_eq!(Language::German.value("barrier name:\"\""), "barrier name:\"\"");
    }
}
