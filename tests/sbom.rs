use std::fs;
use std::path::{Path, PathBuf};

use predicates::str::contains;
use serde_json::{Value, json};
use tempfile::TempDir;

mod common;
use common::{copy_dir, slashed, trlctl};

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

    /// `trlctl docs <args>` on the layout, with the inventory in `sbom`.
    fn docs(&self, args: &[&str], sbom: &str) -> assert_cmd::Command {
        let mut cmd = trlctl();
        cmd.current_dir(self.dir.path())
            .arg("docs")
            .args(args)
            .args([
                "--catalog",
                "layout",
                "--platform",
                "layout",
                "--sbom",
                sbom,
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
        .stdout(slashed(contains("out/c1.cdx.json")));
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
        .stdout(slashed(predicates::str::diff("out/c1.cdx.json\n")));
    layout
        .sbom("out")
        .arg("c2")
        .assert()
        .success()
        .stdout(slashed(predicates::str::diff("out/c2.cdx.json\n")));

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

/// A layout whose `web` declares an image and a chart, inventoried into `out`.
fn inventoried() -> Layout {
    let layout = Layout::new();
    layout.app("db", "app:\n  path: apps/db/manifests\n", DB);
    layout.app(
        "web",
        "app:\n  path: apps/web/manifests\n  sbom:\n    images:\n      ghcr.io/org/worker: \"1.0\"\n    charts:\n      addon:\n        url: ghcr.io/org/charts\n        version: 1.0.0\n",
        WEB,
    );
    layout.sbom("out").assert().success();
    layout
}

#[test]
fn docs_export_carries_the_inventory() {
    let layout = inventoried();
    let output = layout.docs(&["export"], "out").output().unwrap();
    assert!(output.status.success(), "{output:?}");
    let model: Value = serde_json::from_slice(&output.stdout).unwrap();
    let sbom = &model["instances"]["c1/dev/web/default"]["sbom"];
    assert_eq!(
        sbom["charts"],
        json!([{
            "name": "addon",
            "version": "1.0.0",
            "url": "oci://ghcr.io/org/charts",
            "declaredIn": {"level": "catalogue", "path": "apps/web/app.yaml"}
        }])
    );
    assert_eq!(
        sbom["images"],
        json!([
            {
                "name": "ghcr.io/org/web",
                "tag": "1.0",
                "digest": null,
                "workloads": ["Deployment/web"],
                "declaredIn": null
            },
            {
                "name": "ghcr.io/org/worker",
                "tag": "1.0",
                "digest": null,
                "workloads": [],
                "declaredIn": {"level": "catalogue", "path": "apps/web/app.yaml"}
            }
        ])
    );
    let upload = &model["instances"]["c1/dev/db/default"]["sbom"]["images"]
        .as_array()
        .unwrap()
        .iter()
        .find(|image| image["name"] == "ghcr.io/org/upload")
        .unwrap()
        .clone();
    assert_eq!(upload["tag"], Value::Null);
    assert!(
        upload["digest"]
            .as_str()
            .unwrap()
            .starts_with("sha256:0123")
    );
}

#[test]
fn docs_export_has_no_inventory_without_sbom() {
    let layout = Layout::new();
    layout.app("web", "app:\n  path: apps/web/manifests\n", WEB);
    let output = trlctl()
        .current_dir(layout.dir.path())
        .args([
            "docs",
            "export",
            "--catalog",
            "layout",
            "--platform",
            "layout",
        ])
        .output()
        .unwrap();
    let model: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(
        model["instances"]["c1/dev/web/default"]["sbom"],
        Value::Null
    );
}

#[test]
fn docs_render_shows_the_inventory_of_each_instance() {
    let layout = inventoried();
    layout
        .docs(&["render", "--out", "md"], "out")
        .assert()
        .success();
    let page = layout.read("md/catalog/apps/web/index.md");
    assert!(page.contains("## SBOM"), "{page}");
    assert!(
        page.contains("| `addon` | `1.0.0` | oci://ghcr.io/org/charts | `app.yaml` (catalogue) |"),
        "{page}"
    );
    assert!(
        page.contains("| `ghcr.io/org/web` | `1.0` | Deployment/web | — |"),
        "{page}"
    );
    assert!(
        page.contains("| `ghcr.io/org/worker` | `1.0` | — | `app.yaml` (catalogue) |"),
        "{page}"
    );
    let db = layout.read("md/catalog/apps/db/index.md");
    assert!(
        db.contains("| `ghcr.io/org/upload` | `sha256:0123456789ab` | CronJob/backup | — |"),
        "{db}"
    );
    assert!(
        db.contains("| `docker.io/library/postgres` | `17` | CronJob/backup, StatefulSet/db | — |"),
        "{db}"
    );

    layout
        .docs(&["render", "--preset", "starlight", "--out", "site"], "out")
        .assert()
        .success();
    let page = layout.read("site/catalog/apps/web/index.md");
    assert!(
        page.contains("<div class=\"tl-scroll\"><table class=\"tl-sbom\">"),
        "{page}"
    );
    assert!(page.contains("<code>ghcr.io/org/worker</code>"), "{page}");
}

#[test]
fn docs_render_shows_a_cluster_without_inventory_as_such() {
    let layout = inventoried();
    layout.write("layout/clusters/c2/cluster.yaml", CLUSTER);
    layout.write("layout/clusters/c2/envs/dev/apps/web/default/app.yaml", "");

    let output = layout.docs(&["export"], "out").output().unwrap();
    assert!(output.status.success(), "{output:?}");
    let model: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(model["inventoriedClusters"], json!(["c1"]));
    assert_eq!(
        model["instances"]["c2/dev/web/default"]["sbom"],
        Value::Null
    );

    layout
        .docs(&["render", "--out", "md"], "out")
        .assert()
        .success();
    let c1 = layout.read("md/clusters/c1/envs/dev/apps/web/default/index.md");
    assert!(c1.contains("| `ghcr.io/org/web` | `1.0` |"), "{c1}");
    let c2 = layout.read("md/clusters/c2/envs/dev/apps/web/default/index.md");
    assert!(
        c2.contains("No inventory of c2: run `trlctl sbom c2` to list what it runs."),
        "{c2}"
    );
    assert!(!layout.path("md/clusters/c2/sbom").exists());
    let cluster = layout.read("md/clusters/c2/index.md");
    assert!(
        cluster.contains("| SBOM | No inventory: run `trlctl sbom c2` |"),
        "{cluster}"
    );
}

#[test]
fn docs_render_writes_the_sbom_page_of_each_inventoried_cluster() {
    let layout = inventoried();
    let output = layout.docs(&["export"], "out").output().unwrap();
    let model: Value = serde_json::from_slice(&output.stdout).unwrap();
    let sbom = &model["platform"]["clusters"]["c1"]["sbom"];
    assert_eq!(
        sbom["images"][1],
        json!({
            "name": "docker.io/library/postgres",
            "tag": "17",
            "digest": null,
            "instances": ["c1/dev/db/default"]
        }),
        "{sbom:#}"
    );

    layout
        .docs(&["render", "--out", "md"], "out")
        .assert()
        .success();
    let page = layout.read("md/clusters/c1/sbom/index.md");
    assert!(page.contains("1 chart and 5 images"), "{page}");
    assert!(
        page.contains("| `addon` | `1.0.0` | oci://ghcr.io/org/charts | [web](../../../catalog/apps/web/index.md) | dev | [default](../../../catalog/apps/web/index.md) |"),
        "{page}"
    );
    assert!(
        page.contains("| `docker.io/library/postgres` | `17` | [db](../../../catalog/apps/db/index.md) | dev | [default](../../../catalog/apps/db/index.md) |"),
        "{page}"
    );
    let cluster = layout.read("md/clusters/c1/index.md");
    assert!(
        cluster.contains("| SBOM | [1 chart, 5 images](sbom/index.md) |"),
        "{cluster}"
    );

    layout
        .docs(&["render", "--preset", "starlight", "--out", "site"], "out")
        .assert()
        .success();
    let page = layout.read("site/clusters/c1/sbom/index.md");
    assert!(page.starts_with("---\ntitle: \"SBOM of c1\""), "{page}");
    assert!(
        page.contains("<th>Image</th><th>Version</th><th>App</th><th>Env</th><th>Instance</th>"),
        "{page}"
    );
    assert!(
        page.contains("<td><a href=\"../../../catalog/apps/db/\">db</a></td><td>dev</td><td><a href=\"../../../catalog/apps/db/\">default</a></td>"),
        "{page}"
    );
}

#[test]
fn docs_render_shows_no_sbom_section_without_sbom() {
    let layout = Layout::new();
    layout.app("web", "app:\n  path: apps/web/manifests\n", WEB);
    trlctl()
        .current_dir(layout.dir.path())
        .args([
            "docs",
            "render",
            "--catalog",
            "layout",
            "--platform",
            "layout",
            "--out",
            "md",
        ])
        .assert()
        .success();
    assert!(
        !layout
            .read("md/catalog/apps/web/index.md")
            .contains("## SBOM")
    );
}

#[test]
fn docs_render_refuses_an_inventory_directory_that_does_not_exist() {
    let layout = inventoried();
    layout
        .docs(&["render", "--out", "md"], "missing")
        .assert()
        .code(2)
        .stderr(contains("missing is no directory"));
}

#[test]
fn docs_render_refuses_an_inventory_of_another_state_of_the_layout() {
    let layout = inventoried();
    layout.app("api", "app:\n  path: apps/api/manifests\n", WEB);
    layout
        .docs(&["render", "--out", "md"], "out")
        .assert()
        .code(2)
        .stderr(contains(
            "has no component for the instance `c1/dev/api/default`",
        ));

    let layout = inventoried();
    fs::remove_dir_all(layout.path("layout/apps/db")).unwrap();
    fs::remove_dir_all(layout.path("layout/clusters/c1/envs/dev/apps/db")).unwrap();
    layout
        .docs(&["render", "--out", "md"], "out")
        .assert()
        .code(2)
        .stderr(contains("has a component `c1/dev/db/default`"));
}
