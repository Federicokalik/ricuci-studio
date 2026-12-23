// SPDX-License-Identifier: AGPL-3.0-or-later

//! Dependency rules between crates (ADR 0003, ADR 0004).
//!
//! - No core crate depends on a UI crate (egui, eframe, wgpu, winit and their
//!   family), directly or through other crates.
//! - `ricuci-geom` and `ricuci-threads` have no dependencies; `ricuci-stitch`
//!   depends only on `ricuci-geom`. This covers normal, build and dev
//!   dependencies.
//! - No core crate depends on `ricuci-app` or `xtask`.
//! - The browser worker (`ricuci-worker`) reaches neither a UI crate nor
//!   `ricuci-app`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use cargo_metadata::{CargoOpt, DependencyKind, MetadataCommand};

/// The crates without UI and without platform I/O.
pub const CORE: [&str; 8] = [
    "ricuci-geom",
    "ricuci-stitch",
    "ricuci-text",
    "ricuci-formats",
    "ricuci-doc",
    "ricuci-print",
    "ricuci-threads",
    "ricuci-jobs",
];

/// Name prefixes of the UI crates a core crate must not reach.
const UI_PREFIXES: [&str; 4] = ["egui", "eframe", "wgpu", "winit"];

/// Crates outside the core that must not reach a UI crate either: the
/// browser worker loads only the core (ADR 0029, point 6).
const UI_FREE: [&str; 1] = ["ricuci-worker"];

/// Allowed dependencies of the crates that use only `std`.
const STD_ONLY: [(&str, &[&str]); 3] = [
    ("ricuci-geom", &[]),
    ("ricuci-stitch", &["ricuci-geom"]),
    ("ricuci-threads", &[]),
];

/// Crates that no core crate may depend on.
const ABOVE_CORE: [&str; 2] = ["ricuci-app", "xtask"];

/// Kind of a dependency edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// `[dependencies]`.
    Normal,
    /// `[build-dependencies]`.
    Build,
    /// `[dev-dependencies]`.
    Dev,
}

/// One package of the resolved graph.
#[derive(Debug, Clone, Default)]
pub struct Node {
    /// Package name.
    pub name: String,
    /// Direct dependencies: package id and kind.
    pub deps: Vec<(String, Kind)>,
}

/// Resolved dependency graph, by package id.
pub type Graph = BTreeMap<String, Node>;

/// Reads the graph of the workspace with all features enabled.
fn load(root: &Path) -> Result<Graph, String> {
    let metadata = MetadataCommand::new()
        .manifest_path(root.join("Cargo.toml"))
        .features(CargoOpt::AllFeatures)
        .exec()
        .map_err(|err| format!("cargo metadata failed: {err}"))?;
    let resolve = metadata
        .resolve
        .as_ref()
        .ok_or_else(|| "cargo metadata has no resolve graph".to_owned())?;

    let names: BTreeMap<String, String> = metadata
        .packages
        .iter()
        .map(|p| (p.id.repr.clone(), p.name.to_string()))
        .collect();

    let mut graph = Graph::new();
    for node in &resolve.nodes {
        let mut deps = Vec::new();
        for dep in &node.deps {
            for info in &dep.dep_kinds {
                let kind = match info.kind {
                    DependencyKind::Development => Kind::Dev,
                    DependencyKind::Build => Kind::Build,
                    _ => Kind::Normal,
                };
                deps.push((dep.pkg.repr.clone(), kind));
            }
        }
        let name = names.get(&node.id.repr).cloned().unwrap_or_default();
        graph.insert(node.id.repr.clone(), Node { name, deps });
    }
    Ok(graph)
}

fn ids_named<'g>(graph: &'g Graph, name: &str) -> impl Iterator<Item = &'g String> {
    graph
        .iter()
        .filter(move |(_, n)| n.name == name)
        .map(|(id, _)| id)
}

/// Every package reachable from `start`: all kinds on the first hop, then
/// normal and build dependencies only (dev dependencies of a dependency are
/// never built). Returns `(name, path)` with a path for the message.
fn reachable(graph: &Graph, start: &str) -> Vec<(String, Vec<String>)> {
    let mut seen = BTreeSet::new();
    let mut out = Vec::new();
    let mut stack: Vec<(String, Vec<String>, bool)> = vec![(start.to_owned(), Vec::new(), true)];
    while let Some((id, path, first)) = stack.pop() {
        let Some(node) = graph.get(&id) else { continue };
        for (dep, kind) in &node.deps {
            if !first && *kind == Kind::Dev {
                continue;
            }
            if !seen.insert(dep.clone()) {
                continue;
            }
            let dep_name = graph.get(dep).map(|n| n.name.clone()).unwrap_or_default();
            let mut dep_path = path.clone();
            dep_path.push(dep_name.clone());
            out.push((dep_name, dep_path.clone()));
            stack.push((dep.clone(), dep_path, false));
        }
    }
    out
}

/// Every rule violation in `graph`, as readable lines. Empty means clean.
#[must_use]
pub fn violations(graph: &Graph) -> Vec<String> {
    let mut out = Vec::new();

    for core in CORE {
        for id in ids_named(graph, core) {
            for (name, path) in reachable(graph, id) {
                let via = path.join(" -> ");
                if UI_PREFIXES.iter().any(|p| name.starts_with(p)) {
                    out.push(format!(
                        "{core} reaches UI crate `{name}` ({core} -> {via})"
                    ));
                }
                if ABOVE_CORE.contains(&name.as_str()) {
                    out.push(format!("{core} depends on `{name}` ({core} -> {via})"));
                }
            }
        }
    }

    for krate in UI_FREE {
        for id in ids_named(graph, krate) {
            for (name, path) in reachable(graph, id) {
                if UI_PREFIXES.iter().any(|p| name.starts_with(p)) || name == "ricuci-app" {
                    let via = path.join(" -> ");
                    out.push(format!("{krate} reaches `{name}` ({krate} -> {via})"));
                }
            }
        }
    }

    for (krate, allowed) in STD_ONLY {
        for id in ids_named(graph, krate) {
            let Some(node) = graph.get(id) else { continue };
            for (dep, kind) in &node.deps {
                let name = graph.get(dep).map(|n| n.name.as_str()).unwrap_or_default();
                if !allowed.contains(&name) {
                    out.push(format!(
                        "{krate} must use only std, but has the {kind:?} dependency `{name}`"
                    ));
                }
            }
        }
    }

    out.sort();
    out.dedup();
    out
}

/// `cargo xtask boundaries`.
///
/// # Errors
///
/// The violations, one per line.
pub fn run(root: &Path) -> Result<(), String> {
    let graph = load(root)?;
    for core in CORE {
        if ids_named(&graph, core).next().is_none() {
            return Err(format!("core crate `{core}` not found in the workspace"));
        }
    }
    let found = violations(&graph);
    if found.is_empty() {
        println!("boundaries: ok ({} packages checked)", graph.len());
        Ok(())
    } else {
        Err(format!("boundaries violated:\n  {}", found.join("\n  ")))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A graph from `(name, [(dep, kind)])`; ids are the names.
    fn graph(nodes: &[(&str, &[(&str, Kind)])]) -> Graph {
        let mut g = Graph::new();
        for (name, deps) in nodes {
            g.insert(
                (*name).to_owned(),
                Node {
                    name: (*name).to_owned(),
                    deps: deps.iter().map(|(d, k)| ((*d).to_owned(), *k)).collect(),
                },
            );
        }
        for node in g.clone().values() {
            for (dep, _) in &node.deps {
                g.entry(dep.clone()).or_insert_with(|| Node {
                    name: dep.clone(),
                    deps: Vec::new(),
                });
            }
        }
        g
    }

    fn clean() -> Graph {
        graph(&[
            ("ricuci-geom", &[]),
            ("ricuci-stitch", &[("ricuci-geom", Kind::Normal)]),
            (
                "ricuci-doc",
                &[
                    ("ricuci-geom", Kind::Normal),
                    ("ricuci-stitch", Kind::Normal),
                    ("thiserror", Kind::Normal),
                ],
            ),
            ("ricuci-formats", &[("ricuci-doc", Kind::Normal)]),
            (
                "ricuci-app",
                &[("eframe", Kind::Normal), ("ricuci-doc", Kind::Normal)],
            ),
            (
                "eframe",
                &[
                    ("egui", Kind::Normal),
                    ("winit", Kind::Normal),
                    ("wgpu", Kind::Normal),
                ],
            ),
        ])
    }

    #[test]
    fn clean_graph_passes() {
        assert_eq!(violations(&clean()), Vec::<String>::new());
    }

    #[test]
    fn direct_ui_dependency_fails() {
        let mut g = clean();
        g.get_mut("ricuci-doc")
            .unwrap()
            .deps
            .push(("egui".into(), Kind::Normal));
        let v = violations(&g);
        assert!(
            v.iter()
                .any(|l| l.contains("ricuci-doc reaches UI crate `egui`")),
            "{v:?}"
        );
    }

    #[test]
    fn transitive_ui_dependency_fails() {
        let mut g = clean();
        g.insert(
            "helper".into(),
            Node {
                name: "helper".into(),
                deps: vec![("winit".into(), Kind::Normal)],
            },
        );
        g.get_mut("ricuci-formats")
            .unwrap()
            .deps
            .push(("helper".into(), Kind::Normal));
        let v = violations(&g);
        assert!(
            v.iter().any(|l| l.contains(
                "ricuci-formats reaches UI crate `winit` (ricuci-formats -> helper -> winit)"
            )),
            "{v:?}"
        );
    }

    #[test]
    fn dev_dependency_on_ui_fails() {
        let mut g = clean();
        g.get_mut("ricuci-formats")
            .unwrap()
            .deps
            .push(("wgpu".into(), Kind::Dev));
        let v = violations(&g);
        assert!(
            v.iter()
                .any(|l| l.contains("ricuci-formats reaches UI crate `wgpu`")),
            "{v:?}"
        );
    }

    #[test]
    fn dev_dependencies_of_dependencies_are_ignored() {
        let mut g = clean();
        g.insert(
            "helper".into(),
            Node {
                name: "helper".into(),
                deps: vec![("egui".into(), Kind::Dev)],
            },
        );
        g.get_mut("ricuci-doc")
            .unwrap()
            .deps
            .push(("helper".into(), Kind::Normal));
        assert_eq!(violations(&g), Vec::<String>::new());
    }

    #[test]
    fn external_dependency_in_geom_fails() {
        let mut g = clean();
        g.insert(
            "serde".into(),
            Node {
                name: "serde".into(),
                deps: vec![],
            },
        );
        g.get_mut("ricuci-geom")
            .unwrap()
            .deps
            .push(("serde".into(), Kind::Normal));
        let v = violations(&g);
        assert!(
            v.iter()
                .any(|l| l.contains("ricuci-geom must use only std") && l.contains("`serde`")),
            "{v:?}"
        );
    }

    #[test]
    fn stitch_may_use_only_geom() {
        let mut g = clean();
        g.get_mut("ricuci-stitch")
            .unwrap()
            .deps
            .push(("ricuci-doc".into(), Kind::Build));
        let v = violations(&g);
        assert!(
            v.iter().any(
                |l| l.contains("ricuci-stitch must use only std") && l.contains("`ricuci-doc`")
            ),
            "{v:?}"
        );
    }

    #[test]
    fn core_depending_on_the_app_fails() {
        let mut g = clean();
        g.get_mut("ricuci-doc")
            .unwrap()
            .deps
            .push(("ricuci-app".into(), Kind::Normal));
        let v = violations(&g);
        assert!(
            v.iter()
                .any(|l| l.contains("ricuci-doc depends on `ricuci-app`")),
            "{v:?}"
        );
    }

    #[test]
    fn workspace_graph_is_clean() {
        let root = crate::workspace_root();
        let g = load(&root).unwrap();
        assert_eq!(violations(&g), Vec::<String>::new());
    }
}
