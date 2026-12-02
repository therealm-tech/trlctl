use std::collections::{BTreeMap, BTreeSet};

use serde_yaml_ng::{Mapping, Value};

use super::Findings;
use super::config::{ConfigLevel, effective};

/// An instance of an env on a cluster, by its app and instance names.
pub(crate) type Instance = (String, String);

/// An entry of the effective `dependencies` (layout specification §8.5).
pub(crate) struct Entry {
    app: String,
    instance: Option<String>,
}

/// An instance and the entries of its effective configuration.
pub(super) struct Declared {
    pub instance: Instance,
    pub file: String,
    pub entries: Vec<Entry>,
}

/// The entries set in an effective configuration. Entries of the wrong type
/// are left out: their level already reported them.
pub(crate) fn entries(effective: &Mapping) -> Vec<Entry> {
    let Some(Value::Mapping(dependencies)) = effective.get("dependencies") else {
        return Vec::new();
    };
    dependencies
        .iter()
        .filter_map(|(key, value)| {
            let app = key.as_str()?.to_owned();
            let Value::Mapping(entry) = value else {
                return None;
            };
            let instance = entry
                .get("instance")
                .and_then(Value::as_str)
                .map(ToOwned::to_owned);
            Some(Entry { app, instance })
        })
        .collect()
}

/// Warns about an entry set to null at a level where no less specific level
/// sets it: it removes nothing, and is most likely `<dep>:` written for
/// `<dep>: {}`.
pub(super) fn check_null_entries(levels: &[(String, &ConfigLevel)], out: &mut Findings) {
    for (index, (file, level)) in levels.iter().enumerate() {
        let ConfigLevel::Override(app) = level else {
            continue;
        };
        let Some(Value::Mapping(dependencies)) = app.get("dependencies") else {
            continue;
        };
        let below = effective(levels[..index].iter().map(|(_, level)| *level));
        let set_below = match below.get("dependencies") {
            Some(Value::Mapping(set)) => set.clone(),
            _ => Mapping::new(),
        };
        for (key, value) in dependencies {
            if let (Some(name), Value::Null) = (key.as_str(), value)
                && !set_below.contains_key(key)
            {
                out.warn(
                    file,
                    Some("§8.5"),
                    format!(
                        "`dependencies.{name}` is null, which removes an entry no less specific level sets; \
                         write `{name}: {{}}` to depend on every instance of `{name}`"
                    ),
                );
            }
        }
    }
}

/// Layout specification §8.5, for the instances of one env on one cluster:
/// each entry designates at least one instance, and no instance depends on
/// itself, directly or through others.
pub(super) fn check(
    cluster: &str,
    env: &str,
    existing: &BTreeSet<Instance>,
    declared: &[Declared],
    out: &mut Findings,
) {
    let mut graph: BTreeMap<&Instance, BTreeSet<&Instance>> = BTreeMap::new();
    let mut files = BTreeMap::new();
    for item in declared {
        files.insert(&item.instance, item.file.as_str());
        let targets = graph.entry(&item.instance).or_default();
        for entry in &item.entries {
            let designated = designated(existing, entry);
            if designated.is_empty() {
                let what = entry.instance.as_ref().map_or_else(
                    || format!("no instance of `{}`", entry.app),
                    |instance| format!("no instance `{instance}` of `{}`", entry.app),
                );
                out.push(
                    &item.file,
                    "§8.5",
                    format!(
                        "effective configuration: `dependencies.{}` designates no instance: \
                         {what} exists in `{env}` on `{cluster}`",
                        entry.app
                    ),
                );
            }
            targets.extend(designated);
        }
    }
    for cycle in cycles(&graph) {
        let names = cycle
            .iter()
            .map(|(app, instance)| format!("`{app}/{instance}`"))
            .collect::<Vec<_>>()
            .join(", ");
        let message = if cycle.len() == 1 {
            format!("effective configuration: {names} depends on itself")
        } else {
            format!(
                "effective configuration: {names} depend on one another; \
                 an instance must not depend on itself, directly or through others"
            )
        };
        for instance in &cycle {
            if let Some(file) = files.get(instance) {
                out.push(file, "§8.5", message.clone());
            }
        }
    }
}

/// The instances of `existing` that `entry` designates.
pub(crate) fn designated<'a>(existing: &'a BTreeSet<Instance>, entry: &Entry) -> Vec<&'a Instance> {
    existing
        .iter()
        .filter(|(app, instance)| {
            *app == entry.app && entry.instance.as_ref().is_none_or(|i| i == instance)
        })
        .collect()
}

/// The groups of instances that reach themselves, each group holding the
/// instances that reach one another, sorted.
fn cycles<'a>(graph: &BTreeMap<&'a Instance, BTreeSet<&'a Instance>>) -> Vec<Vec<&'a Instance>> {
    let reach: BTreeMap<&Instance, BTreeSet<&Instance>> = graph
        .keys()
        .map(|&node| (node, reachable(graph, node)))
        .collect();
    let mut groups: Vec<Vec<&Instance>> = Vec::new();
    let mut grouped = BTreeSet::new();
    for (&node, reached) in &reach {
        if !reached.contains(node) || grouped.contains(node) {
            continue;
        }
        let group: Vec<&Instance> = reached
            .iter()
            .copied()
            .filter(|other| reach.get(other).is_some_and(|back| back.contains(node)))
            .collect();
        grouped.extend(group.iter().copied());
        groups.push(group);
    }
    groups
}

/// The instances reachable from `start` through at least one dependency.
fn reachable<'a>(
    graph: &BTreeMap<&'a Instance, BTreeSet<&'a Instance>>,
    start: &'a Instance,
) -> BTreeSet<&'a Instance> {
    let mut seen = BTreeSet::new();
    let mut stack: Vec<&Instance> = graph.get(start).into_iter().flatten().copied().collect();
    while let Some(node) = stack.pop() {
        if seen.insert(node) {
            stack.extend(graph.get(node).into_iter().flatten().copied());
        }
    }
    seen
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};

    use super::{Instance, cycles};

    fn node(app: &str) -> Instance {
        (app.to_owned(), "default".to_owned())
    }

    #[test]
    fn groups_mutually_reachable_instances() {
        let (a, b, c, d) = (node("a"), node("b"), node("c"), node("d"));
        let graph: BTreeMap<&Instance, BTreeSet<&Instance>> = BTreeMap::from([
            (&a, BTreeSet::from([&b])),
            (&b, BTreeSet::from([&a, &c])),
            (&c, BTreeSet::from([&c])),
            (&d, BTreeSet::from([&a])),
        ]);
        assert_eq!(cycles(&graph), vec![vec![&a, &b], vec![&c]]);
    }

    #[test]
    fn finds_no_cycle_in_a_chain() {
        let (a, b) = (node("a"), node("b"));
        let graph: BTreeMap<&Instance, BTreeSet<&Instance>> =
            BTreeMap::from([(&a, BTreeSet::from([&b])), (&b, BTreeSet::new())]);
        assert_eq!(cycles(&graph), Vec::<Vec<&Instance>>::new());
    }
}
