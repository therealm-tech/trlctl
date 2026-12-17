//! The model `trlctl docs export` prints. Its JSON Schema is committed as
//! `schemas/docs-export.schema.json`; a change here bumps `SCHEMA_VERSION`
//! when it is not backward compatible.

use std::collections::BTreeMap;

use serde::Serialize;

/// Bumped on every change a consumer of the previous model could break on.
pub const SCHEMA_VERSION: u32 = 2;

/// A layout, resolved: every instance with its effective configuration, and
/// the documentation of every place the specification lets one document.
#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Export {
    pub schema_version: u32,
    /// The version of the layout specification the model follows.
    pub spec_version: String,
    /// Whether the repo catalogue shares its layout root with a repo
    /// platform, whose documentation it then is (layout specification §4).
    pub shared_layout_root: bool,
    pub catalog: Catalog,
    pub platform: Platform,
    /// Every instance, keyed by its id `<cluster>/<env>/<app>/<instance>`.
    pub instances: BTreeMap<String, Instance>,
    pub dependency_graph: DependencyGraph,
    /// The clusters whose inventory `--sbom` gives, which hold the `sbom` of
    /// each of their instances; `null` without `--sbom`.
    pub inventoried_clusters: Option<Vec<String>>,
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Catalog {
    /// The documentation at the layout root; `null` when the root is shared.
    pub documentation: Option<Documentation>,
    pub apps: BTreeMap<String, CatalogApp>,
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct CatalogApp {
    pub documentation: Documentation,
    /// The extra manifests of `apps/<app>/extra-manifests/`, which every
    /// instance deploys unless its effective configuration sets
    /// `extraManifests` to `false`; empty for a Kustomize directory.
    pub extra_manifests: Vec<String>,
    /// The Kubernetes objects those extra manifests declare, in file and
    /// document order.
    pub extra_manifest_objects: Vec<ManifestObject>,
    /// `apps/<app>/extra-manifests/kustomization.yaml` when that file makes
    /// the directory Kustomize, whose objects only `kustomize build` knows;
    /// `null` otherwise.
    pub extra_manifests_kustomization: Option<String>,
    /// The ids of the app's instances.
    pub instances: Vec<String>,
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Platform {
    /// The documentation at the layout root of each repo platform, in the
    /// order their layout roots are given: a repo platform is known by its
    /// index in this list.
    pub documentation: Vec<Documentation>,
    /// The envs that have instances, merged by name across the repo platforms.
    pub envs: BTreeMap<String, Env>,
    /// The clusters of every repo platform; a name is unique across them.
    pub clusters: BTreeMap<String, Cluster>,
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Env {
    /// The documentation of `envs/<env>/` in each repo platform that has the
    /// directory, in their order.
    pub documentation: Vec<Documentation>,
    /// The ids of the env's instances on every cluster.
    pub instances: Vec<String>,
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Cluster {
    /// The repo platform the cluster's directory is in.
    pub repository: usize,
    pub documentation: Documentation,
    pub bootstrap: Option<Document>,
    pub repo: Repos,
    pub envs: BTreeMap<String, ClusterEnv>,
    /// What its instances run, from the inventory `trlctl sbom` wrote; `null`
    /// unless the inventory holds the cluster.
    pub sbom: Option<ClusterInventory>,
}

/// The charts and images of a cluster's inventory, each once, with the
/// instances running it.
#[derive(Debug, Default, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct ClusterInventory {
    /// By name, version and URL.
    pub charts: Vec<ClusterChart>,
    /// By name, tag and digest.
    pub images: Vec<ClusterImage>,
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct ClusterChart {
    pub name: String,
    pub version: String,
    pub url: String,
    /// The ids of the instances deploying it.
    pub instances: Vec<String>,
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct ClusterImage {
    pub name: String,
    pub tag: Option<String>,
    pub digest: Option<String>,
    /// The ids of the instances running it.
    pub instances: Vec<String>,
}

/// An env as one cluster runs it.
#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct ClusterEnv {
    pub documentation: Documentation,
    pub instances: Vec<String>,
}

/// The repositories a `cluster.yaml` names, without credentials.
#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Repos {
    pub catalog: Repo,
    pub platform: Repo,
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Repo {
    pub url: String,
    pub revision: String,
    pub path: String,
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Instance {
    pub cluster: String,
    pub env: String,
    pub app: String,
    pub instance: String,
    pub source: Source,
    /// The effective `app.yaml` configuration.
    pub config: Resolved,
    /// The effective configuration of each binding file, keyed by binding.
    pub bindings: BTreeMap<String, Resolved>,
    /// The Helm values files of the levels that exist, least specific first;
    /// empty for a source that is not a Helm chart.
    pub values_files: Vec<LevelFile>,
    /// The effective Helm values those files set, merged as Helm merges
    /// them; empty for a source that is not a Helm chart.
    pub values: Resolved,
    /// The extra manifests of its app the instance deploys: none when its
    /// effective configuration sets `extraManifests` to `false`, or when
    /// they are a Kustomize directory.
    pub extra_manifests: Vec<String>,
    /// The Kubernetes objects those extra manifests declare, in file and
    /// document order.
    pub extra_manifest_objects: Vec<ManifestObject>,
    /// The kustomization file of its app's Kustomize `extra-manifests/` when
    /// the instance deploys them; `null` otherwise.
    pub extra_manifests_kustomization: Option<String>,
    /// The plain manifests of the instance's `manifests/`.
    pub manifests: Vec<String>,
    /// The Kubernetes objects those manifests declare, in file and document
    /// order.
    pub manifest_objects: Vec<ManifestObject>,
    /// The documentation of the four levels, least specific first: the
    /// `README.md` of each stacks on the instance's documentation.
    pub documentation: Vec<LevelDocumentation>,
    /// The ids of the instances this one depends on.
    pub dependencies: Vec<String>,
    /// The ids of the instances that depend on this one.
    pub dependents: Vec<String>,
    /// What the instance runs, from the inventory `trlctl sbom` wrote; `null`
    /// unless the inventory holds its cluster.
    pub sbom: Option<Inventory>,
}

/// The charts and images of one instance in its cluster's inventory.
#[derive(Debug, Default, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Inventory {
    /// The chart of its source, if any, then those `sbom` declares, by name.
    pub charts: Vec<InventoryChart>,
    /// By name, then by reference.
    pub images: Vec<InventoryImage>,
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct InventoryChart {
    pub name: String,
    pub version: String,
    /// The chart repository or OCI registry (`oci://…`) it is pulled from, or
    /// the Git repository of the repo catalogue that holds it.
    pub url: String,
    /// The `app.yaml` declaring it in `sbom`; `null` for the chart of the
    /// source.
    pub declared_in: Option<LevelFile>,
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct InventoryImage {
    /// `<registry>/<repository>`, as the container runtime pulls it.
    pub name: String,
    pub tag: Option<String>,
    /// `<algorithm>:<encoded>`, when the reference names one.
    pub digest: Option<String>,
    /// The workloads running it, as `<kind>/<name>`.
    pub workloads: Vec<String>,
    /// The `app.yaml` declaring it in `sbom`, if one does.
    pub declared_in: Option<LevelFile>,
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Source {
    /// `helm`, `kustomize`, `jsonnet` or `manifests`; `null` for a directory
    /// of another repository, whose type depends on content trlctl does not
    /// fetch.
    #[serde(rename = "type")]
    pub kind: Option<String>,
    pub repository: String,
    pub chart: Option<String>,
    pub path: Option<String>,
    pub revision: String,
    pub held_by_catalog: bool,
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Resolved {
    pub effective: serde_json::Value,
    /// The level file each leaf comes from, keyed by its JSON Pointer.
    pub provenance: BTreeMap<String, String>,
    /// The level files that set each leaf, least specific first, keyed like
    /// `provenance`. A `null` removing the leaf, or a level discarding the
    /// less specific ones, starts its list over: the last step sets the
    /// effective value.
    pub history: BTreeMap<String, Vec<HistoryStep>>,
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct HistoryStep {
    /// The level file, relative to its layout root.
    pub file: String,
    pub level: Level,
    /// The value this file sets.
    pub value: serde_json::Value,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub enum Level {
    Catalogue,
    Env,
    ClusterApp,
    Instance,
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct LevelFile {
    pub level: Level,
    pub path: String,
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
/// An object a plain manifest declares; a file that is not one, such as a
/// document without `kind`, declares none, and the rest of the model is still
/// exported.
pub struct ManifestObject {
    /// The manifest declaring it, relative to its layout root.
    pub file: String,
    pub kind: String,
    pub name: String,
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct LevelDocumentation {
    pub level: Level,
    pub documentation: Documentation,
}

/// The documentation of one place: its `README.md`, the Markdown documents
/// of its `docs/`, and the other files of `docs/` those reference.
#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Documentation {
    /// The repo platform holding the place, by its index in
    /// `platform.documentation`; `null` for a place of the repo catalogue.
    /// Its paths are relative to that repository's layout root.
    pub repository: Option<usize>,
    pub readme: Option<Document>,
    pub docs: Vec<Document>,
    pub assets: Vec<String>,
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Document {
    pub path: String,
    pub content: String,
}

#[derive(Debug, Default, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct DependencyGraph {
    pub nodes: Vec<String>,
    pub edges: Vec<Edge>,
}

#[derive(Debug, Serialize)]
#[cfg_attr(test, derive(schemars::JsonSchema))]
#[serde(rename_all = "camelCase")]
pub struct Edge {
    pub from: String,
    pub to: String,
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use super::Export;

    /// The committed schema matches the model; `task schema` rewrites it.
    #[test]
    fn the_committed_schema_matches_the_model() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("schemas/docs-export.schema.json");
        let schema = serde_json::to_string_pretty(&schemars::schema_for!(Export)).unwrap() + "\n";
        if std::env::var_os("TRLCTL_UPDATE_SCHEMA").is_some() {
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(&path, &schema).unwrap();
        }
        let committed = fs::read_to_string(&path).unwrap_or_default();
        assert!(
            committed == schema,
            "{} is out of date: run `task schema`",
            path.display()
        );
    }
}
