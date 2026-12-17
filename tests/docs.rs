use std::fs;
use std::path::{Path, PathBuf};

use assert_cmd::cargo::cargo_bin_cmd;
use predicates::str::contains;
use tempfile::TempDir;
use trlctl::docs::export::{InvalidLayout, export};
use trlctl::docs::model::Level;

mod common;
use common::copy_dir;

/// A temporary copy of the worked example, outside any Git checkout.
fn example() -> (TempDir, PathBuf) {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("example");
    copy_dir(Path::new("tests/fixtures/example"), &root);
    (dir, root)
}

/// The worked example split in two repo platforms sharing its catalogue:
/// `prod-eu-1` moves to `edge`, with an `envs/prod/` of its own that sets
/// nothing for `whoami`.
fn split() -> (TempDir, PathBuf, PathBuf) {
    let (dir, root) = example();
    let edge = dir.path().join("edge");
    fs::create_dir_all(edge.join("clusters")).unwrap();
    fs::create_dir_all(edge.join("envs/prod")).unwrap();
    fs::rename(
        root.join("clusters/prod-eu-1"),
        edge.join("clusters/prod-eu-1"),
    )
    .unwrap();
    fs::write(root.join("envs/prod/README.md"), "# Prod\n").unwrap();
    fs::write(edge.join("envs/prod/README.md"), "# Prod on the edge\n").unwrap();
    (dir, root, edge)
}

const WHOAMI_PROD: &str = "prod-eu-1/prod/whoami/default";
const ARGOCD_PROD: &str = "mgmt-1/prod/argocd/default";

#[test]
fn resolves_every_instance_of_the_worked_example() {
    let (_dir, root) = example();
    let model = export(&root, &[&root]).unwrap();
    assert_eq!(model.instances.len(), 10);
    assert_eq!(model.dependency_graph.nodes.len(), 10);
    let whoami = &model.instances[WHOAMI_PROD];
    assert_eq!(whoami.source.kind.as_deref(), Some("helm"));
    assert_eq!(whoami.source.revision, "catalog-2026.10.0");
    assert!(whoami.source.held_by_catalog);
    assert_eq!(
        whoami
            .config
            .provenance
            .get("/namespace")
            .map(String::as_str),
        Some("apps/whoami/app.yaml")
    );
    assert_eq!(
        whoami.bindings["argocd"]
            .provenance
            .get("/ignoreDifferences")
            .map(String::as_str),
        Some("clusters/prod-eu-1/envs/prod/apps/whoami/default/argocd.yaml")
    );
    assert_eq!(whoami.manifests.len(), 2);
    let objects: Vec<(&str, &str)> = whoami
        .manifest_objects
        .iter()
        .map(|object| (object.kind.as_str(), object.name.as_str()))
        .collect();
    assert_eq!(
        objects,
        [
            ("HorizontalPodAutoscaler", "whoami"),
            ("PodDisruptionBudget", "whoami"),
        ]
    );
}

#[test]
fn lists_the_extra_manifests_of_an_app_and_of_the_instances_that_deploy_them() {
    let (_dir, root) = example();
    let model = export(&root, &[&root]).unwrap();
    let policies = [
        "apps/whoami/extra-manifests/network-policies/allow-http.yaml",
        "apps/whoami/extra-manifests/network-policies/allow-same-namespace.yaml",
        "apps/whoami/extra-manifests/network-policies/default-deny-ingress.yaml",
    ];
    assert_eq!(model.catalog.apps["whoami"].extra_manifests, policies);
    assert_eq!(model.instances[WHOAMI_PROD].extra_manifests, policies);
    let dev = &model.instances["nonprod-1/dev/whoami/default"];
    assert_eq!(dev.extra_manifests, Vec::<String>::new());
    assert_eq!(
        dev.config
            .provenance
            .get("/extraManifests")
            .map(String::as_str),
        Some("envs/dev/apps/whoami/app.yaml")
    );
    assert_eq!(
        model.catalog.apps["katib"].extra_manifests,
        Vec::<String>::new()
    );
}

#[test]
fn points_at_the_kustomization_of_kustomize_extra_manifests() {
    let (_dir, root) = example();
    let kustomization = "apps/whoami/extra-manifests/kustomization.yaml";
    fs::write(
        root.join(kustomization),
        "resources:\n  - network-policies/allow-http.yaml\n",
    )
    .unwrap();

    let model = export(&root, &[&root]).unwrap();

    let app = &model.catalog.apps["whoami"];
    let prod = &model.instances[WHOAMI_PROD];
    let dev = &model.instances["nonprod-1/dev/whoami/default"];
    assert_eq!(
        app.extra_manifests_kustomization.as_deref(),
        Some(kustomization)
    );
    assert_eq!(app.extra_manifests, Vec::<String>::new());
    assert_eq!(
        prod.extra_manifests_kustomization.as_deref(),
        Some(kustomization)
    );
    assert_eq!(prod.extra_manifests, Vec::<String>::new());
    assert_eq!(dev.extra_manifests_kustomization, None);
}

#[test]
fn chains_the_level_files_that_set_each_value() {
    let (_dir, root) = example();
    let model = export(&root, &[&root]).unwrap();
    let argocd = &model.instances[WHOAMI_PROD].bindings["argocd"];
    let chain: Vec<(Level, &str, &serde_json::Value)> = argocd.history["/syncOptions"]
        .iter()
        .map(|step| (step.level, step.file.as_str(), &step.value))
        .collect();
    assert_eq!(
        chain,
        [
            (
                Level::Catalogue,
                "apps/whoami/argocd.yaml",
                &serde_json::json!(["CreateNamespace=true"])
            ),
            (
                Level::Instance,
                "clusters/prod-eu-1/envs/prod/apps/whoami/default/argocd.yaml",
                &argocd.effective["syncOptions"]
            ),
        ]
    );
    assert_eq!(
        argocd.history.keys().collect::<Vec<_>>(),
        argocd.provenance.keys().collect::<Vec<_>>()
    );
}

#[test]
fn stacks_the_readme_of_each_level() {
    let (_dir, root) = example();
    let model = export(&root, &[&root]).unwrap();
    let levels: Vec<(Level, Option<&str>)> = model.instances[WHOAMI_PROD]
        .documentation
        .iter()
        .map(|l| {
            (
                l.level,
                l.documentation.readme.as_ref().map(|d| d.path.as_str()),
            )
        })
        .collect();
    assert_eq!(
        levels,
        [
            (Level::Catalogue, Some("apps/whoami/README.md")),
            (Level::Env, None),
            (Level::ClusterApp, None),
            (
                Level::Instance,
                Some("clusters/prod-eu-1/envs/prod/apps/whoami/default/README.md")
            ),
        ]
    );
    let catalogue = &model.instances[WHOAMI_PROD].documentation[0].documentation;
    assert_eq!(
        catalogue.docs[0].path,
        "apps/whoami/docs/troubleshooting.md"
    );
    assert!(
        catalogue.docs[0]
            .content
            .starts_with("# Troubleshooting whoami")
    );
}

#[test]
fn documents_the_places_outside_instances() {
    let (_dir, root) = example();
    let model = export(&root, &[&root]).unwrap();
    assert!(model.shared_layout_root);
    assert!(model.catalog.documentation.is_none());
    assert_eq!(
        model.platform.documentation[0]
            .readme
            .as_ref()
            .map(|d| d.path.as_str()),
        Some("README.md")
    );
    let mgmt = &model.platform.clusters["mgmt-1"];
    assert_eq!(
        mgmt.bootstrap.as_ref().map(|d| d.path.as_str()),
        Some("clusters/mgmt-1/BOOTSTRAP.md")
    );
    let staging = &model.platform.clusters["nonprod-1"].envs["staging"];
    assert!(staging.documentation.readme.is_some());
    assert_eq!(model.platform.envs["prod"].instances.len(), 5);
    assert_eq!(model.catalog.apps["whoami"].instances.len(), 3);
}

#[test]
fn links_dependencies_both_ways() {
    let (_dir, root) = example();
    let model = export(&root, &[&root]).unwrap();
    let (policies, quotas) = (
        "nonprod-1/dev/team-network-policies/default",
        "nonprod-1/dev/team-quotas/default",
    );
    assert_eq!(model.instances[policies].dependencies, [quotas]);
    assert_eq!(model.instances[quotas].dependents, [policies]);
    assert!(
        model
            .dependency_graph
            .edges
            .iter()
            .any(|e| e.from == policies && e.to == quotas)
    );
}

#[test]
fn lists_only_the_assets_a_document_references() {
    let (_dir, root) = example();
    fs::create_dir_all(root.join("apps/whoami/docs/img")).unwrap();
    fs::write(root.join("apps/whoami/docs/img/flow.png"), "").unwrap();
    fs::write(root.join("apps/whoami/docs/img/unused.png"), "").unwrap();
    fs::write(
        root.join("apps/whoami/docs/troubleshooting.md"),
        "# Troubleshooting\n\n![flow](img/flow.png)\n",
    )
    .unwrap();
    let model = export(&root, &[&root]).unwrap();
    assert_eq!(
        model.catalog.apps["whoami"].documentation.assets,
        ["apps/whoami/docs/img/flow.png"]
    );
}

#[test]
fn keeps_credentials_out_of_repository_urls() {
    let (_dir, root) = example();
    fs::write(
        root.join("clusters/prod-eu-1/cluster.yaml"),
        "repo:\n  catalog:\n    url: https://user:s3cret@git.example.com/platform/gitops.git\n    \
         revision: main\n  platform:\n    url: https://git.example.com/platform/gitops.git\n    \
         revision: main\n",
    )
    .unwrap();
    let model = export(&root, &[&root]).unwrap();
    let json = serde_json::to_string(&model).unwrap();
    assert!(!json.contains("s3cret"));
    assert_eq!(
        model.instances[WHOAMI_PROD].source.repository,
        "https://git.example.com/platform/gitops.git"
    );
}

#[test]
fn documents_a_catalogue_with_its_own_layout_root() {
    let (_catalog_dir, catalog) = example();
    let (_platform_dir, platform) = example();
    let model = export(&catalog, &[&platform]).unwrap();
    assert!(!model.shared_layout_root);
    assert!(model.catalog.documentation.is_some());
}

#[test]
fn merges_the_envs_of_several_repo_platforms_by_name() {
    let (_dir, root, edge) = split();
    let model = export(&root, &[&root, &edge]).unwrap();
    assert_eq!(model.platform.documentation.len(), 2);
    assert_eq!(model.platform.documentation[1].repository, Some(1));
    let clusters: Vec<(&str, usize)> = model
        .platform
        .clusters
        .iter()
        .map(|(name, cluster)| (name.as_str(), cluster.repository))
        .collect();
    assert_eq!(
        clusters,
        [("mgmt-1", 0), ("nonprod-1", 0), ("prod-eu-1", 1)]
    );
    let prod = &model.platform.envs["prod"];
    assert!(prod.instances.iter().any(|id| id == ARGOCD_PROD));
    assert!(prod.instances.iter().any(|id| id == WHOAMI_PROD));
    let readmes: Vec<(Option<usize>, &str)> = prod
        .documentation
        .iter()
        .map(|d| {
            let readme = d.readme.as_ref().unwrap();
            (d.repository, readme.content.as_str())
        })
        .collect();
    assert_eq!(
        readmes,
        [(Some(0), "# Prod\n"), (Some(1), "# Prod on the edge\n")]
    );
    assert_eq!(model.instances.len(), 10);
}

#[test]
fn resolves_the_env_level_from_the_repository_of_the_cluster() {
    let (_dir, root, edge) = split();
    let model = export(&root, &[&root, &edge]).unwrap();
    let env_values = |id: &str| -> Vec<String> {
        model.instances[id]
            .values_files
            .iter()
            .filter(|f| f.level == Level::Env)
            .map(|f| f.path.clone())
            .collect()
    };
    assert_eq!(
        env_values(ARGOCD_PROD),
        ["envs/prod/apps/argocd/values.yaml"]
    );
    assert!(
        root.join("envs/prod/apps/whoami/values.yaml").is_file(),
        "the first repo platform sets values for whoami in prod"
    );
    assert_eq!(env_values(WHOAMI_PROD), Vec::<String>::new());
    let env_level = model.instances[WHOAMI_PROD]
        .documentation
        .iter()
        .find(|l| l.level == Level::Env)
        .unwrap();
    assert_eq!(env_level.documentation.repository, Some(1));
}

#[test]
fn refuses_a_cluster_name_two_repo_platforms_hold() {
    let (_dir, root, edge) = split();
    copy_dir(
        &edge.join("clusters/prod-eu-1"),
        &root.join("clusters/prod-eu-1"),
    );
    let error = export(&root, &[&root, &edge]).unwrap_err().to_string();
    assert!(error.contains("`prod-eu-1`"), "{error}");
    assert!(error.contains(&root.display().to_string()), "{error}");
    assert!(error.contains(&edge.display().to_string()), "{error}");
}

#[test]
fn prints_the_model_of_several_repo_platforms() {
    let (_dir, root, edge) = split();
    let output = cargo_bin_cmd!("trlctl")
        .args(["docs", "export", "--catalog"])
        .arg(&root)
        .arg("--platform")
        .arg(&root)
        .arg("--platform")
        .arg(&edge)
        .output()
        .unwrap();
    assert!(output.status.success());
    let model: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(model["platform"]["clusters"]["prod-eu-1"]["repository"], 1);
    assert_eq!(
        model["platform"]["documentation"].as_array().unwrap().len(),
        2
    );
}

#[test]
fn refuses_an_invalid_layout() {
    let (_dir, root) = example();
    fs::remove_file(root.join("clusters/prod-eu-1/cluster.yaml")).unwrap();
    let error = export(&root, &[&root]).unwrap_err();
    let InvalidLayout(findings) = error.downcast::<InvalidLayout>().unwrap();
    assert!(
        findings
            .iter()
            .any(|f| f.file == "clusters/prod-eu-1/cluster.yaml")
    );
}

#[test]
fn prints_the_model_as_json() {
    let (_dir, root) = example();
    let output = cargo_bin_cmd!("trlctl")
        .args(["docs", "export", "--catalog"])
        .arg(&root)
        .arg("--platform")
        .arg(&root)
        .output()
        .unwrap();
    assert!(output.status.success());
    let model: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(model["schemaVersion"], 2);
    assert_eq!(model["specVersion"], "3.0");
}

#[test]
fn prints_the_violations_on_stderr_and_nothing_on_stdout() {
    let (_dir, root) = example();
    fs::remove_file(root.join("clusters/prod-eu-1/cluster.yaml")).unwrap();
    cargo_bin_cmd!("trlctl")
        .args(["docs", "export", "--catalog"])
        .arg(&root)
        .arg("--platform")
        .arg(&root)
        .assert()
        .code(1)
        .stdout("")
        .stderr(contains("clusters/prod-eu-1/cluster.yaml"));
}

#[test]
fn lists_every_object_of_a_manifest_and_skips_a_file_that_is_not_one() {
    let (_dir, root) = example();
    let manifests = root.join("clusters/prod-eu-1/envs/prod/apps/whoami/default/manifests");
    fs::write(
        manifests.join("pod-disruption-budget.yaml"),
        "# comment only\n---\napiVersion: v1\nkind: ConfigMap\nmetadata:\n  name: a\n---\n\
         apiVersion: v1\nkind: List\nitems:\n  - apiVersion: v1\n    kind: Secret\n    metadata:\n      name: b\n",
    )
    .unwrap();
    fs::write(
        manifests.join("horizontal-pod-autoscaler.yaml"),
        "apiVersion: v1\nkind: Secret\n",
    )
    .unwrap();
    let model = export(&root, &[&root]).unwrap();
    let objects: Vec<(&str, &str, &str)> = model.instances[WHOAMI_PROD]
        .manifest_objects
        .iter()
        .map(|o| {
            (
                o.file.rsplit('/').next().unwrap(),
                o.kind.as_str(),
                o.name.as_str(),
            )
        })
        .collect();
    assert_eq!(
        objects,
        [
            ("pod-disruption-budget.yaml", "ConfigMap", "a"),
            ("pod-disruption-budget.yaml", "Secret", "b"),
        ]
    );
}

#[test]
fn chains_the_values_files_that_set_each_helm_value() {
    let (_dir, root) = example();
    let model = export(&root, &[&root]).unwrap();
    let values = &model.instances[WHOAMI_PROD].values;
    let chain: Vec<(Level, &str, &serde_json::Value)> = values.history["/whoami/replicaCount"]
        .iter()
        .map(|step| (step.level, step.file.as_str(), &step.value))
        .collect();
    assert_eq!(
        chain,
        [
            (
                Level::Catalogue,
                "apps/whoami/values.yaml",
                &serde_json::json!(1)
            ),
            (
                Level::Env,
                "envs/prod/apps/whoami/values.yaml",
                &serde_json::json!(3)
            ),
        ]
    );
    assert_eq!(values.effective["whoami"]["replicaCount"], 3);
}
