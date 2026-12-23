//! The arguments of an effect or condition.

use super::*;

/// The arguments of an effect or condition. Reading one marks it as known; the rest are noted as
/// unused.
pub struct Args<'c, 'e> {
    /// The compiler, for nested effects and notes.
    pub compiler: &'c mut Compiler<'e>,
    /// The `args` section.
    pub node: &'c Node,
    /// The place, for notes.
    pub at: &'c str,
    pub(super) used: Vec<&'static str>,
}

impl<'c> Args<'c, '_> {
    /// Notes a problem.
    pub fn note(&mut self, problem: impl std::fmt::Display) {
        self.compiler.note(self.at, problem);
    }

    /// The raw value.
    pub fn node(&mut self, key: &'static str) -> &'c Node {
        self.used.push(key);
        self.node.get(key)
    }

    /// Whether it is given.
    pub fn has(&mut self, key: &'static str) -> bool {
        self.node(key) != &Node::Null
    }

    /// A number or expression, with a default.
    pub fn num(&mut self, key: &'static str, default: f64) -> Num {
        let node = self.node(key);
        self.compiler.num(self.at, node, default)
    }

    /// A number or expression that must be given.
    pub fn need_num(&mut self, key: &'static str) -> Option<Num> {
        if !self.has(key) {
            self.note(format_args!("the argument `{key}` is missing"));
            return None;
        }
        Some(self.num(key, 0.0))
    }

    /// A text, with a default.
    pub fn text(&mut self, key: &'static str, default: &str) -> String {
        self.node(key).text().unwrap_or_else(|| default.to_owned())
    }

    /// A text that must be given.
    pub fn need_text(&mut self, key: &'static str) -> Option<String> {
        let text = self.node(key).text();
        if text.is_none() {
            self.note(format_args!("the argument `{key}` is missing"));
        }
        text
    }

    /// A boolean, with a default.
    pub fn bool(&mut self, key: &'static str, default: bool) -> bool {
        self.node(key).as_bool().unwrap_or(default)
    }

    /// A list of names of a registry, tags included.
    pub fn keys(&mut self, key: &'static str, registry: &str) -> FastSet<Key> {
        let node = self.node(key);
        self.compiler.keys(self.at, registry, node)
    }

    /// The effects of an `effects` argument.
    pub fn chain(&mut self, key: &'static str) -> Box<[Block]> {
        let node = self.node(key);
        self.compiler.chain(self.at, node).into()
    }

    /// A holder made of the arguments `effects` and `conditions`.
    pub fn holder(&mut self) -> Option<Arc<Holder>> {
        let (effects, conditions) = (self.node("effects"), self.node("conditions"));
        if self.compiler.depth >= MAX_DEPTH {
            self.note("the effects are nested too deeply");
            return None;
        }
        self.compiler.depth += 1;
        let holder = self.compiler.holder_of(self.at, self.at, effects, conditions);
        self.compiler.depth -= 1;
        if holder.is_empty() {
            self.note("the argument `effects` has no working effect");
            return None;
        }
        Some(holder)
    }

    /// An effect that runs on triggers.
    #[must_use]
    pub fn run(effect: impl Effect + 'static) -> Option<Built> {
        Some(Built::Run(Box::new(effect)))
    }

    /// A check.
    #[must_use]
    pub fn check(check: impl Check + 'static) -> Option<Box<dyn Check>> {
        Some(Box::new(check))
    }
}
