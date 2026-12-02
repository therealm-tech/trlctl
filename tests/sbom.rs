use std::fs;
use std::path::{Path, PathBuf};

use predicates::str::contains;
use serde_json::{Value, json};
use tempfile::TempDir;

mod common;
use common::{copy_dir, trlctl};

const CLUSTER: &str = "repo:\n  catalog:\n    url: https://git.example.com/org/gitops.git\n    revision: main\n  platform:\n    url: https://git.example.com/org/gitops.git\n    revision: main\n";

/// A layout in a temporary directory, with its cache.
struct Layout {
    dir: TempDir,
}

impl Layout {
    /// One cluster `c1`, without apps.
    fn new() -> Self {
        let layout = Self {
            dir: tempfile::tempdir().unwrap(),
        };
        layout.write("layout/clusters/c1/cluster.yaml", CLUSTER);
        layout
    }

    /// The worked example.
    fn example() -> Self {
        let layout = Self {
            dir: tempfile::tempdir().unwrap(),
        };
        copy_dir(Path::new("tests/fixtures/example"), &layout.path("layout"));
        layout
    }

    fn path(&self, path: &str) -> PathBuf {
        self.dir.path().join(path)
    }

    fn write(&self, path: &str, content: &str) {
        let path = self.path(path);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    /// An app of plain manifests, with one instance `c1/dev/<app>/default`.
    fn app(&self, app: &str, config: &str, manifests: &str) {
        self.write(&format!("layout/apps/{app}/app.yaml"), config);
        self.write(&format!("layout/apps/{app}/manifests/all.yaml"), manifests);
        self.write(
            &format!("layout/clusters/c1/envs/dev/apps/{app}/default/app.yaml"),
            "",
        );
    }

    fn sbom(&self, out: &str) -> assert_cmd::Command {
        let mut cmd = trlctl();
        cmd.current_dir(self.dir.path()).args([
            "sbom",
            "--catalog",
            "layout",
            "--platform",
            "layout",
            "--cache-dir",
            "cache",
            "--out",
            out,
        ]);
        cmd
    }

    fn read(&self, path: &str) -> String {
        fs::read_to_string(self.path(path)).unwrap()
    }

    /// The document at `path`, once checked against the `CycloneDX` 1.6 schema.
    fn document(&self, path: &str) -> Value {
        let document: Value = serde_json::from_str(&self.read(path)).unwrap();
        assert_valid(&document);
        document
    }
}

fn read_schema(name: &str) -> Value {
    let path = Path::new("tests/fixtures/cyclonedx").join(name);
    serde_json::from_str(&fs::read_to_string(path).unwrap()).unwrap()
}

fn assert_valid(document: &Value) {
    let errors = schema_errors(document);
    assert!(errors.is_empty(), "{errors:#?}");
}

fn schema_errors(document: &Value) -> Vec<String> {
    let registry = jsonschema::Registry::new()
        .extend(["spdx.schema.json", "jsf-0.82.schema.json"].map(|name| {
            (
                format!("http://cyclonedx.org/schema/{name}"),
                jsonschema::Resource::from_contents(read_schema(name)),
            )
        }))
        .unwrap()
        .prepare()
        .unwrap();
    let validator = jsonschema::options()
        .with_registry(&registry)
        .should_validate_formats(true)
        .build(&read_schema("bom-1.6.schema.json"))
        .unwrap();
    validator
        .iter_errors(document)
        .map(|error| format!("{}: {error}", error.instance_path()))
        .collect()
}

#[test]
fn the_schema_check_rejects_what_cyclonedx_does_not_accept() {
    let document = json!({
        "bomFormat": "CycloneDX",
        "specVersion": "1.6",
        "components": [{"type": "chart", "name": "web"}],
        "dependencies": [{"ref": "a", "dependsOn": ["b", "b"]}]
    });
    assert_eq!(
        schema_errors(&document).len(),
        2,
        "{:#?}",
        schema_errors(&document)
    );
}

/// The component of `bom-ref` `reference`, at any depth.
fn component<'a>(document: &'a Value, reference: &str) -> &'a Value {
    fn find<'a>(components: &'a Value, reference: &str) -> Option<&'a Value> {
        components.as_array()?.iter().find_map(|component| {
            if component["bom-ref"] == reference {
                Some(component)
            } else {
                find(&component["components"], reference)
            }
        })
    }
    find(&document["components"], reference)
        .unwrap_or_else(|| panic!("no component {reference} in {document:#}"))
}

const DB: &str = r"apiVersion: apps/v1
kind: StatefulSet
metadata:
  name: db
spec:
  template:
    spec:
      initContainers:
        - name: init
          image: busybox
      containers:
        - name: postgres
          image: postgres:17
---
apiVersion: batch/v1
kind: CronJob
metadata:
  name: backup
spec:
  jobTemplate:
    spec:
      template:
        spec:
          containers:
            - name: backup
              image: postgres:17
            - name: upload
              image: ghcr.io/org/upload@sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef
";

const WEB: &str = r"apiVersion: apps/v1
kind: Deployment
metadata:
  name: web
spec:
  template:
    spec:
      containers:
        - name: web
          image: ghcr.io/org/web:1.0
---
apiVersion: v1
kind: ConfigMap
metadata:
  name: web
data:
  image: not-a-workload:1
";

#[test]
fn inventories_the_images_and_the_dependency_graph_of_a_cluster() {
    let layout = Layout::new();
    layout.app("db", "app:\n  path: apps/db/manifests\n", DB);
    layout.app(
        "web",
        "app:\n  path: apps/web/manifests\n  namespace: web\n  dependencies:\n    db: {}\n",
        WEB,
    );
    layout
        .sbom("out")
        .assert()
        .success()
        .stdout(contains("out/c1.cdx.json"));
    let document = layout.document("out/c1.cdx.json");

    assert_eq!(document["metadata"]["component"]["name"], "c1");
    assert_eq!(
        document["dependencies"],
        json!([
            {"ref": "c1/dev/db/default", "dependsOn": []},
            {"ref": "c1/dev/web/default", "dependsOn": ["c1/dev/db/default"]}
        ])
    );

    let postgres = component(&document, "c1/dev/db/default#docker.io/library/postgres:17");
    assert_eq!(postgres["type"], "container");
    assert_eq!(postgres["name"], "docker.io/library/postgres");
    assert_eq!(postgres["version"], "17");
    assert_eq!(
        postgres["properties"],
        json!([
            {"name": "trlctl:workload", "value": "CronJob/backup"},
            {"name": "trlctl:workload", "value": "StatefulSet/db"}
        ])
    );
    component(
        &document,
        "c1/dev/db/default#docker.io/library/busybox:latest",
    );
    let upload = component(
        &document,
        "c1/dev/db/default#ghcr.io/org/upload@sha256:0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
    );
    assert_eq!(upload["hashes"][0]["alg"], "SHA-256");
    assert!(
        upload["purl"]
            .as_str()
            .unwrap()
            .starts_with("pkg:oci/upload@sha256%3A")
    );

    let web = component(&document, "c1/dev/web/default");
    assert_eq!(web["group"], "dev");
    assert_eq!(web["name"], "web/default");
    assert_eq!(
        web["externalReferences"],
        json!([{"type": "vcs", "url": "https://git.example.com/org/gitops.git"}])
    );
    let images: Vec<&Value> = web["components"]
        .as_array()
        .unwrap()
        .iter()
        .map(|image| &image["bom-ref"])
        .collect();
    assert_eq!(images, [&json!("c1/dev/web/default#ghcr.io/org/web:1.0")]);
}

#[test]
fn adds_the_charts_and_images_an_instance_declares() {
    let layout = Layout::new();
    layout.app(
        "web",
        "app:\n  path: apps/web/manifests\n  sbom:\n    images:\n      ghcr.io/org/web: \"1.0\"\n      ghcr.io/org/worker: \"1.0\"\n      ghcr.io/org/old: \"1\"\n    charts:\n      addon:\n        url: ghcr.io/org/charts\n        version: 1.0.0\n",
        WEB,
    );
    layout.write(
        "layout/clusters/c1/envs/dev/apps/web/default/app.yaml",
        "app:\n  sbom:\n    images:\n      ghcr.io/org/worker: \"2.0\"\n      ghcr.io/org/old:\n",
    );
    layout.sbom("out").assert().success();
    let document = layout.document("out/c1.cdx.json");

    let web = component(&document, "c1/dev/web/default#ghcr.io/org/web:1.0");
    assert_eq!(
        web["properties"],
        json!([
            {"name": "trlctl:workload", "value": "Deployment/web"},
            {"name": "trlctl:declared", "value": "apps/web/app.yaml"}
        ])
    );
    let worker = component(&document, "c1/dev/web/default#ghcr.io/org/worker:2.0");
    assert_eq!(worker["type"], "container");
    assert_eq!(
        worker["properties"],
        json!([{
            "name": "trlctl:declared",
            "value": "clusters/c1/envs/dev/apps/web/default/app.yaml"
        }])
    );
    let instance = component(&document, "c1/dev/web/default");
    assert!(
        !instance["components"]
            .as_array()
            .unwrap()
            .iter()
            .any(|image| image["name"] == "ghcr.io/org/old"),
        "{instance:#}"
    );
    let addon = component(&document, "c1/dev/web/default#chart:addon");
    assert_eq!(
        (&addon["name"], &addon["version"]),
        (&json!("addon"), &json!("1.0.0"))
    );
    assert_eq!(
        addon["externalReferences"],
        json!([{"type": "distribution", "url": "oci://ghcr.io/org/charts"}])
    );
}

#[test]
fn writes_the_same_documents_twice() {
    let layout = Layout::new();
    layout.app("db", "app:\n  path: apps/db/manifests\n", DB);
    layout.app(
        "web",
        "app:\n  path: apps/web/manifests\n  dependencies:\n    db: {}\n",
        WEB,
    );
    layout.sbom("out").assert().success();
    layout.sbom("again").assert().success();
    assert_eq!(
        layout.read("out/c1.cdx.json"),
        layout.read("again/c1.cdx.json")
    );
}

#[test]
fn reports_the_violations_of_an_invalid_layout() {
    let layout = Layout::new();
    layout.app("p", "app:\n  path: apps/p/manifests\n  revision: v1\n", WEB);
    layout.sbom("out").assert().code(1).stderr(contains("§8.2"));
    assert!(!layout.path("out").exists());
}

/// Fetches the `argo-cd` chart from ghcr.io and the remote base of `katib`
/// from GitHub.
#[test]
fn inventories_the_worked_example() {
    let layout = Layout::example();
    layout.sbom("out").assert().success();

    let mgmt = layout.document("out/mgmt-1.cdx.json");
    let chart = component(&mgmt, "mgmt-1/prod/argocd/default#chart");
    assert_eq!(chart["name"], "argo-cd");
    assert_eq!(chart["version"], "10.11.6");
    assert_eq!(
        chart["externalReferences"],
        json!([{"type": "distribution", "url": "oci://ghcr.io/argoproj/argo-helm"}])
    );
    let argocd = component(&mgmt, "mgmt-1/prod/argocd/default");
    assert!(
        argocd["components"]
            .as_array()
            .unwrap()
            .iter()
            .any(|image| image["name"] == "quay.io/argoproj/argocd"),
        "{argocd:#}"
    );

    let prod = layout.document("out/prod-eu-1.cdx.json");
    let chart = component(&prod, "prod-eu-1/prod/whoami/default#chart");
    assert_eq!(
        (&chart["name"], &chart["version"]),
        (&json!("whoami"), &json!("0.1.0"))
    );
    let whoami = component(
        &prod,
        "prod-eu-1/prod/whoami/default#docker.io/traefik/whoami:v1.12.0",
    );
    assert_eq!(whoami["properties"][0]["value"], "Deployment/whoami");
    let katib = component(&prod, "prod-eu-1/prod/katib/default");
    assert!(
        katib["components"].as_array().unwrap().len() > 1,
        "{katib:#}"
    );
    let optuna = component(
        &prod,
        "prod-eu-1/prod/katib/default#ghcr.io/kubeflow/katib/suggestion-optuna:v0.19.0",
    );
    assert_eq!(optuna["properties"][0]["value"], "apps/katib/app.yaml");

    let nonprod = layout.document("out/nonprod-1.cdx.json");
    let dependency = nonprod["dependencies"]
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["ref"] == "nonprod-1/dev/team-network-policies/default")
        .unwrap();
    assert_eq!(
        dependency["dependsOn"],
        json!(["nonprod-1/dev/team-quotas/default"])
    );
}

/// `db` on `c1`, and `web` on `c1` and on a second cluster `c2`.
fn two_clusters() -> Layout {
    let layout = Layout::new();
    layout.write("layout/clusters/c2/cluster.yaml", CLUSTER);
    layout.app("db", "app:\n  path: apps/db/manifests\n", DB);
    layout.app("web", "app:\n  path: apps/web/manifests\n", WEB);
    layout.write("layout/clusters/c2/envs/dev/apps/web/default/app.yaml", "");
    layout
}

#[test]
fn inventories_one_cluster_beside_the_others() {
    let layout = two_clusters();
    layout
        .sbom("out")
        .arg("c1")
        .assert()
        .success()
        .stdout("out/c1.cdx.json\n");
    layout
        .sbom("out")
        .arg("c2")
        .assert()
        .success()
        .stdout("out/c2.cdx.json\n");

    let c2 = layout.document("out/c2.cdx.json");
    let instances: Vec<&Value> = c2["components"]
        .as_array()
        .unwrap()
        .iter()
        .map(|instance| &instance["bom-ref"])
        .collect();
    assert_eq!(instances, [&json!("c2/dev/web/default")]);

    layout.sbom("all").assert().success();
    assert_eq!(
        layout.read("out/c1.cdx.json"),
        layout.read("all/c1.cdx.json")
    );
    assert_eq!(
        layout.read("out/c2.cdx.json"),
        layout.read("all/c2.cdx.json")
    );
}

#[test]
fn replaces_the_file_of_one_cluster_only_with_clean() {
    let layout = two_clusters();
    layout.sbom("out").assert().success();
    layout.write("out/notes.txt", "kept");
    layout
        .sbom("out")
        .arg("c1")
        .assert()
        .code(2)
        .stderr(contains("c1.cdx.json exists: pass --clean to replace it"));
    layout
        .sbom("out")
        .args(["c1", "--clean"])
        .assert()
        .success();
    assert!(layout.path("out/c2.cdx.json").exists());
    assert_eq!(layout.read("out/notes.txt"), "kept");
}

#[test]
fn refuses_a_cluster_the_layout_has_not() {
    let layout = two_clusters();
    layout
        .sbom("out")
        .arg("c3")
        .assert()
        .code(2)
        .stderr(contains("c3 is no cluster of the layout"));
    assert!(!layout.path("out").exists());
}
