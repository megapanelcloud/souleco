//! Reading the definitions of the items.

use super::*;

/// Reads the recipe of an item: `item.recipes`, or the options right below `item` that older
/// configurations have. The name of the workstation and its settings.
pub(super) fn recipe_of(node: &Node) -> Option<(String, Node)> {
    let section = node.get("item");
    if !section.bool_or("craftable", true) {
        return None;
    }
    let recipes = section.get("recipes");
    if !recipes.map().is_empty() {
        let station = recipes.str_or("type", CRAFTING).trim().to_ascii_lowercase();
        return Some((station, recipes.clone()));
    }
    if section.get("recipe").strings().iter().all(|s| s.trim().is_empty()) {
        return None;
    }
    let rename = [
        ("recipe", "recipe"),
        ("crafting-permission", "permission"),
        ("shapeless", "shapeless"),
        ("recipe-give-amount", "give-amount"),
    ];
    let entries = rename.iter().filter(|(from, _)| section.has(from));
    let node = Node::Map(entries.map(|(from, to)| ((*to).into(), section.get(from).clone())).collect());
    Some((CRAFTING.to_owned(), node))
}

/// Reads a crafting recipe.
pub(super) fn crafting_recipe(
    r: &mut Reload<'_, '_>,
    at: &str,
    key: String,
    node: &Node,
    result: ItemStack,
) -> Option<Recipe> {
    let mut parts: Vec<Option<Part>> = Vec::new();
    for text in node.get("recipe").strings() {
        match Part::parse(&text, &r.compiler.engine.items) {
            Ok(part) => parts.push(part),
            Err(e) => {
                r.compiler.note(at, format_args!("recipe: {e}; the recipe is skipped"));
                return None;
            }
        }
    }
    if parts.len() > 9 || parts.iter().all(Option::is_none) {
        // A section without ingredients is how a recipe is left out.
        if parts.len() > 9 {
            r.compiler.note(at, "a recipe has nine slots; it is skipped");
        }
        return None;
    }
    parts.resize_with(9, || None);
    Some(Recipe {
        key,
        parts,
        shapeless: node.bool_or("shapeless", false),
        result,
        permission: permission(node),
    })
}

pub(super) fn uses(stock: &Stock, stations: &[StationRecipe]) -> Uses {
    let at = |list: &[Station]| stations.iter().any(|s| list.contains(&s.station));
    let any = |f: fn(&Item) -> bool| stock.values().any(|i| f(i));
    let arrow =
        |i: &Item| i.kind.name().is_ok_and(|k| k.ends_with("arrow") || k == "minecraft:firework_rocket");
    Uses {
        cooks: at(&[Station::Furnace, Station::BlastFurnace, Station::Smoker, Station::Campfire]),
        fuels: stations.iter().any(|s| s.fuel.is_some()),
        burns: any(|i| i.fuel.is_some()),
        cuts: at(&[Station::Stonecutter, Station::SmithingTable]),
        anvils: at(&[Station::Anvil]) || any(|i| !i.repair.is_empty()),
        brews: at(&[Station::BrewingStand]),
        gated: stations.iter().any(|s| {
            s.permission.is_some() && (s.station.is_furnace() || s.station == Station::BrewingStand)
        }),
        places: any(|i| i.places),
        shoots: any(arrow),
        keeps: any(|i| i.keep),
    }
}

/// The definitions with their templates.
pub(super) fn definitions(dir: &Path, notes: &mut Vec<String>) -> Vec<Definition> {
    let templates = template::load(&dir.join("items/items"), notes);
    let mut defs = files::definitions(dir, "items/items", notes);
    for def in defs.iter_mut().filter(|d| d.node.has("template")) {
        let mut problems = Vec::new();
        def.node = template::resolve(&def.node, &templates, &mut |n| problems.push(n));
        notes.extend(problems.into_iter().map(|p| format!("{}: {p}", def.path)));
    }
    defs
}

impl Items {
    pub(super) fn recipes(
        &self,
        r: &mut Reload<'_, '_>,
        defs: &[Definition],
        stock: &Stock,
    ) -> (Recipes, Vec<StationRecipe>) {
        let (mut crafting, mut stations) = (Vec::new(), Vec::new());
        for def in defs {
            let Some(item) = stock.get(def.id.as_str()) else {
                continue;
            };
            let Some((kind, node)) = recipe_of(&def.node) else {
                continue;
            };
            if kind == CRAFTING {
                let count =
                    u32::try_from(node.i64_or("give-amount", 1)).unwrap_or(1).clamp(1, item.stack_size());
                let Ok(result) = item.stack(count) else {
                    continue;
                };
                let key = format!("{}{}", crafting::KEYS, item.id);
                crafting.extend(crafting_recipe(r, &def.path, key, &node, result));
            } else {
                let Some(station) = Station::named(&kind) else {
                    r.compiler.note(&def.path, format_args!("recipes: there is no workstation `{kind}`"));
                    continue;
                };
                let engine = r.compiler.engine;
                let mut note = |n: String| r.compiler.note(&format!("{}, recipes", def.path), n);
                stations.extend(StationRecipe::parse(station, &node, item, &engine.items, &mut note));
            }
        }
        // Recipes for any other item.
        for def in files::definitions(r.dir, "items/recipes", &mut r.compiler.notes) {
            let text = def.node.str_or("result", "");
            let result = ItemSpec::parse(&text).ok().and_then(|s| s.build(&r.compiler.engine.items));
            let Some(result) = result.filter(|s| !s.is_empty()) else {
                r.compiler.note(&def.path, format_args!("the result `{text}` does not exist; skipped"));
                continue;
            };
            let count = u32::try_from(def.node.i64_or("recipe-give-amount", 0)).unwrap_or(0);
            if count > 0 {
                let _ = result.set_count(count.min(definition::stack_size(&result)));
            }
            let key = format!("{}recipe/{}", crafting::KEYS, def.id);
            crafting.extend(crafting_recipe(r, &def.path, key, &def.node, result));
        }
        let gates = crafting.iter().filter_map(|c| c.permission.as_deref());
        for node in gates.chain(stations.iter().filter_map(|s| s.permission.as_deref())) {
            // Who may craft is for the admin to say, as with the original. A name of another
            // plugin keeps the default that plugin gave it.
            if !(node.starts_with("ecoitems.") || node.starts_with("souleco.")) {
                soulshale_plugin::info!("the permission {node} of a recipe is not registered by SoulEco");
            } else if let Err(e) = raw::commands::register_permission(node, permission_default::OP) {
                r.compiler.note("items", format_args!("the permission {node}: {e}"));
            }
        }
        (Recipes::new(crafting), stations)
    }
}
