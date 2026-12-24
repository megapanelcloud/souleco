//! The messages of a module from its `lang.yml`.

use std::path::Path;
use std::sync::{Arc, RwLock};

use soulshale_plugin::{Invocation, Text, Uuid};

use crate::core::i18n::{self, Language};
use crate::core::util::{read, write};
use crate::core::yaml::Node;
use crate::core::{files, text};

/// The texts of a `lang.yml`: `messages.*` are chat messages with `messages.prefix` in front,
/// everything else is a plain text by its path. Missing ones come from the built-in default, so
/// an update that adds a message needs no edit of an admin's file.
#[derive(Default)]
pub struct Lang(RwLock<Arc<(Node, Node)>>);

impl Lang {
    /// Reads `<module>/lang.yml`.
    pub fn reload(&self, dir: &Path, module: &str, notes: &mut Vec<String>) {
        let name = format!("{module}/lang.yml");
        let own = files::load(dir, &name, notes);
        let default = Node::parse(files::default_text(&name)).unwrap_or_default();
        *write(&self.0) = Arc::new((own, default));
    }

    /// A text by its path with `%name%` placeholders filled, colors not yet applied.
    #[must_use]
    pub fn raw(&self, path: &str, values: &[(&str, &str)]) -> String {
        let nodes = Arc::clone(&read(&self.0));
        let found = nodes.0.get(path).text().or_else(|| nodes.1.get(path).text());
        text::fill_with(&found.unwrap_or_else(|| path.to_owned()), values)
    }

    /// The lines of a list by its path.
    #[must_use]
    pub fn lines(&self, path: &str) -> Vec<String> {
        let nodes = Arc::clone(&read(&self.0));
        let own = nodes.0.get(path).strings();
        if own.is_empty() { nodes.1.get(path).strings() } else { own }
    }

    /// [`raw`](Self::raw) as readers of a language see it.
    #[must_use]
    pub fn word(&self, language: Language, path: &str, values: &[(&str, &str)]) -> String {
        let nodes = Arc::clone(&read(&self.0));
        let found = nodes.0.get(path).text().or_else(|| nodes.1.get(path).text());
        text::fill_with(&language.tr(&found.unwrap_or_else(|| path.to_owned())), values)
    }

    /// A chat message by its name below `messages`, with the prefix.
    #[must_use]
    pub fn message(&self, language: Language, name: &str, values: &[(&str, &str)]) -> Text {
        let line = self.word(language, &format!("messages.{name}"), values);
        text::colored(&format!("{}{line}", self.word(language, "messages.prefix", &[])))
    }

    /// Answers a command with a message. An empty message says nothing.
    pub fn reply(&self, inv: &Invocation<'_>, name: &str, values: &[(&str, &str)]) {
        if !self.raw(&format!("messages.{name}"), &[]).is_empty() {
            let language = i18n::of_reader(inv.player().ok().map(|p| p.uuid()));
            let _ = inv.reply(&self.message(language, name, values));
        }
    }

    /// Sends a player a message. An empty message says nothing.
    pub fn send(&self, player: Uuid, name: &str, values: &[(&str, &str)]) {
        if !self.raw(&format!("messages.{name}"), &[]).is_empty() {
            let message = self.message(i18n::of(player), name, values);
            let _ = soulshale_plugin::Player::new(player).send(message);
        }
    }
}
