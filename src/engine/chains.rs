//! Named chains that would run themselves. No server calls.

use crate::core::util::{FastMap, FastSet};
use crate::core::yaml::Node;

/// The deepest chains may call chains.
pub const MAX_DEPTH: u32 = 16;

/// The chains a list of effects runs at once.
#[must_use]
pub fn references(effects: &Node) -> Vec<String> {
    effects
        .list()
        .iter()
        .filter(|e| e.str_or("id", "").to_ascii_lowercase().replace('-', "_") == "run_chain")
        .filter_map(|e| e.get("args.chain").text())
        .collect()
}

/// The chains that reach themselves through what they run.
#[must_use]
pub fn cyclic(runs: &FastMap<String, Vec<String>>) -> FastSet<String> {
    let reaches_itself = |start: &str| {
        let mut seen = FastSet::default();
        let mut open: Vec<&str> = runs.get(start).into_iter().flatten().map(String::as_str).collect();
        while let Some(id) = open.pop() {
            if id == start {
                return true;
            }
            if seen.insert(id) {
                open.extend(runs.get(id).into_iter().flatten().map(String::as_str));
            }
        }
        false
    };
    runs.keys().filter(|id| reaches_itself(id)).cloned().collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_chains_that_run_themselves() {
        let yaml = "- id: run-chain\n  args:\n    chain: b\n- id: add_damage\n";
        assert_eq!(references(&Node::parse(yaml).unwrap()), ["b"]);
        let chain = |runs: &[&str]| runs.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        let graph: FastMap<String, Vec<String>> = [
            ("a", chain(&["a"])),
            ("b", chain(&["c"])),
            ("c", chain(&["b", "d"])),
            ("d", chain(&[])),
            ("e", chain(&["a"])),
        ]
        .into_iter()
        .map(|(id, runs)| (id.to_owned(), runs))
        .collect();
        let mut found: Vec<_> = cyclic(&graph).into_iter().collect();
        found.sort_unstable();
        assert_eq!(found, ["a", "b", "c"]);
    }
}
