use std::collections::BTreeMap;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

use predicates::str::contains;
use tempfile::TempDir;

mod common;
use common::{copy_dir, slashed, trlctl};

/// Every file under `dir`, by path relative to it, with its content.
fn tree(dir: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    fn walk(root: &Path, dir: &Path, out: &mut BTreeMap<PathBuf, Vec<u8>>) {
        for entry in fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                walk(root, &path, out);
            } else {
                out.insert(
                    path.strip_prefix(root).unwrap().to_owned(),
                    fs::read(&path).unwrap(),
                );
            }
        }
    }
    let mut files = BTreeMap::new();
    walk(dir, dir, &mut files);
    files
}

/// A layout in a temporary directory, outside any Git checkout, with one
/// cluster and its cache.
struct Layout {
    dir: TempDir,
}

const CLUSTER: &str = "repo:\n  catalog:\n    url: https://git.example.com/org/gitops.git\n    revision: main\n  platform:\n    url: https://git.example.com/org/gitops.git\n    revision: main\n";

impl Layout {
    fn new() -> Self {
        let layout = Self {
            dir: tempfile::tempdir().unwrap(),
        };
        layout.write("layout/clusters/c1/cluster.yaml", CLUSTER);
        layout
    }

    /// Copies the worked example as the layout.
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

    /// An app of the catalogue, with one instance `c1/dev/<app>/default`.
    fn app(&self, app: &str, config: &str) {
        self.write(&format!("layout/apps/{app}/app.yaml"), config);
        self.write(
            &format!("layout/clusters/c1/envs/dev/apps/{app}/default/app.yaml"),
            "",
        );
    }

    fn render(&self, out: &str) -> assert_cmd::Command {
        let mut cmd = trlctl();
        cmd.current_dir(self.dir.path()).args([
            "render",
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
        fs::read_to_string(self.path(path)).unwrap_or_else(|error| {
            panic!(
                "{path}: {error}; rendered: {:?}",
                tree(&self.path("out")).keys()
            )
        })
    }

    fn rendered(&self, out: &str) -> Vec<String> {
        tree(&self.path(out))
            .into_keys()
            .map(|path| path.to_string_lossy().replace('\\', "/"))
            .collect()
    }
}

/// Fetches the `argo-cd` chart from ghcr.io and the remote base of `katib`
/// from GitHub.
#[test]
fn renders_the_worked_example_twice_byte_for_byte() {
    let layout = Layout::example();
    layout
        .render("out")
        .assert()
        .success()
        .stdout(slashed(contains(
            "out/prod-eu-1/prod/whoami/default/Deployment.apps_whoami.yaml",
        )));
    layout.render("again").assert().success();
    assert_eq!(tree(&layout.path("out")), tree(&layout.path("again")));

    // A chart of the repo catalogue, with the values of its levels.
    let deployment = layout.read("out/prod-eu-1/prod/whoami/default/Deployment.apps_whoami.yaml");
    assert!(deployment.contains("replicas: 3"), "{deployment}");
    let staging = layout.read("out/nonprod-1/staging/whoami/default/Deployment.apps_whoami.yaml");
    assert!(staging.contains("replicas: 2"), "{staging}");
    // The instance's `manifests/`.
    layout
        .read("out/prod-eu-1/prod/whoami/default/HorizontalPodAutoscaler.autoscaling_whoami.yaml");
    // A chart of an OCI registry, released under the app's name.
    let server =
        layout.read("out/mgmt-1/prod/argocd/default/Deployment.apps_argocd_argocd-server.yaml");
    assert!(
        server.contains("app.kubernetes.io/instance: argocd"),
        "{server}"
    );
    // Kustomize, with a remote base.
    layout.read("out/nonprod-1/dev/katib/default/Deployment.apps_kubeflow_katib-controller.yaml");
    // The extra manifests of the app, which `dev` leaves out.
    layout
        .read("out/prod-eu-1/prod/whoami/default/NetworkPolicy.networking.k8s.io_allow-http.yaml");
    assert!(!layout.rendered("out").iter().any(|file| file.starts_with("nonprod-1/dev/whoami/") && file.contains("NetworkPolicy")));
    // Jsonnet importing `lib/`.
    let namespace = layout.read("out/nonprod-1/dev/team-quotas/default/Namespace_team-data.yaml");
    assert!(
        namespace.contains("platform.example.com/team: data"),
        "{namespace}"
    );
}

const CHART: &str = "apiVersion: v2\nname: web\nversion: 0.1.0\n";

const CHART_TEMPLATE: &str = r#"apiVersion: v1
kind: ConfigMap
metadata:
  name: {{ .Release.Name }}
  namespace: {{ .Release.Namespace }}
data:
  greeting: {{ .Values.greeting | quote }}
  kube: {{ .Capabilities.KubeVersion.Version | quote }}
  monitoring: {{ .Capabilities.APIVersions.Has "monitoring.coreos.com/v1" | quote }}
"#;

#[test]
fn renders_a_chart_with_the_values_of_every_level_and_the_capabilities() {
    let layout = Layout::new();
    layout.app(
        "web",
        "app:\n  path: apps/web/charts/web\n  namespace: web\n",
    );
    layout.write("layout/apps/web/charts/web/Chart.yaml", CHART);
    layout.write(
        "layout/apps/web/charts/web/values.yaml",
        "greeting: chart\n",
    );
    layout.write(
        "layout/apps/web/charts/web/templates/cm.yaml",
        CHART_TEMPLATE,
    );
    layout.write("layout/apps/web/values.yaml", "greeting: catalogue\n");
    layout.write("layout/envs/dev/apps/web/values.yaml", "greeting: env\n");
    layout
        .render("out")
        .args([
            "--kube-version",
            "1.31.0",
            "--api-versions",
            "monitoring.coreos.com/v1",
        ])
        .assert()
        .success();
    assert_eq!(
        layout.read("out/c1/dev/web/default/ConfigMap_web_web.yaml"),
        "apiVersion: v1\ndata:\n  greeting: env\n  kube: v1.31.0\n  monitoring: 'true'\nkind: ConfigMap\nmetadata:\n  name: web\n  namespace: web\n"
    );
}

#[test]
fn builds_the_dependencies_of_a_chart_outside_the_checkout() {
    let layout = Layout::new();
    layout.app("web", "app:\n  path: apps/web/charts/web\n");
    layout.write(
        "layout/apps/web/charts/web/Chart.yaml",
        "apiVersion: v2\nname: web\nversion: 0.1.0\ndependencies:\n  - name: common\n    version: 0.1.0\n    repository: file://../common\n",
    );
    layout.write(
        "layout/apps/web/charts/common/Chart.yaml",
        "apiVersion: v2\nname: common\nversion: 0.1.0\n",
    );
    layout.write(
        "layout/apps/web/charts/common/templates/cm.yaml",
        "apiVersion: v1\nkind: ConfigMap\nmetadata:\n  name: common\n",
    );
    layout.render("out").assert().success();
    layout.read("out/c1/dev/web/default/ConfigMap_common.yaml");
    assert!(!layout.path("layout/apps/web/charts/web/charts").exists());
}

#[test]
fn renders_kustomize() {
    let layout = Layout::new();
    layout.app("k", "app:\n  path: apps/k/manifests\n  namespace: k\n");
    layout.write(
        "layout/apps/k/manifests/kustomization.yaml",
        "namespace: k\nresources:\n  - cm.yaml\n",
    );
    layout.write(
        "layout/apps/k/manifests/cm.yaml",
        "apiVersion: v1\nkind: ConfigMap\nmetadata:\n  name: settings\n",
    );
    layout.render("out").assert().success();
    assert_eq!(
        layout.rendered("out"),
        ["c1/dev/k/default/ConfigMap_k_settings.yaml"]
    );
}

#[test]
fn renders_jsonnet_with_the_yaml_beside_it() {
    let layout = Layout::new();
    layout.app("j", "app:\n  path: apps/j/manifests\n");
    layout.write(
        "layout/apps/j/manifests/main.jsonnet",
        "local lib = import 'sub/lib.libsonnet';\n[{ apiVersion: 'v1', kind: 'Namespace', metadata: { name: lib.name } }]\n",
    );
    layout.write(
        "layout/apps/j/manifests/sub/lib.libsonnet",
        "{ name: 'from-lib' }\n",
    );
    layout.write(
        "layout/apps/j/manifests/extra.yaml",
        "apiVersion: v1\nkind: Namespace\nmetadata:\n  name: extra\n",
    );
    layout.render("out").assert().success();
    assert_eq!(
        layout.rendered("out"),
        [
            "c1/dev/j/default/Namespace_extra.yaml",
            "c1/dev/j/default/Namespace_from-lib.yaml",
        ]
    );
}

#[test]
fn renders_plain_manifests_directly_in_the_directory() {
    let layout = Layout::new();
    layout.app("p", "app:\n  path: apps/p/manifests\n");
    layout.write(
        "layout/apps/p/manifests/all.yaml",
        "apiVersion: v1\nkind: Namespace\nmetadata:\n  name: a\n---\napiVersion: v1\nkind: Namespace\nmetadata:\n  name: b\n",
    );
    layout.write(
        "layout/apps/p/manifests/ignored.yml",
        "apiVersion: v1\nkind: Namespace\nmetadata:\n  name: yml\n",
    );
    layout.write(
        "layout/apps/p/manifests/sub/ignored.yaml",
        "apiVersion: v1\nkind: Namespace\nmetadata:\n  name: sub\n",
    );
    layout.render("out").assert().success();
    assert_eq!(
        layout.rendered("out"),
        [
            "c1/dev/p/default/Namespace_a.yaml",
            "c1/dev/p/default/Namespace_b.yaml",
        ]
    );
}

/// Only a render sees what a chart declares, so `validate` cannot catch it.
#[test]
fn refuses_an_object_both_the_source_and_manifests_deploy() {
    let layout = Layout::new();
    layout.app(
        "web",
        "app:\n  path: apps/web/charts/web\n  namespace: web\n",
    );
    layout.write("layout/apps/web/charts/web/Chart.yaml", CHART);
    layout.write(
        "layout/apps/web/charts/web/templates/cm.yaml",
        "apiVersion: v1\nkind: ConfigMap\nmetadata:\n  name: settings\n",
    );
    layout.write(
        "layout/clusters/c1/envs/dev/apps/web/default/manifests/cm.yaml",
        "apiVersion: v1\nkind: ConfigMap\nmetadata:\n  name: settings\n  namespace: web\n",
    );
    layout.render("out").assert().code(2).stderr(contains(
        "c1/dev/web/default: §6.8, §7.3: ConfigMap_web_settings.yaml is declared twice",
    ));
}

#[test]
fn adds_the_extra_manifests_of_the_app_unless_the_instance_opts_out() {
    let layout = Layout::new();
    layout.app("p", "app:\n  path: apps/p/manifests\n");
    layout.write("layout/apps/p/manifests/.keep", "");
    layout.write(
        "layout/apps/p/extra-manifests/policies/deny.yaml",
        "apiVersion: networking.k8s.io/v1\nkind: NetworkPolicy\nmetadata:\n  name: deny\n  namespace: p\n",
    );
    layout.write(
        "layout/clusters/c1/envs/dev/apps/p/without/app.yaml",
        "app:\n  extraManifests: false\n",
    );
    layout.render("out").assert().success();
    assert_eq!(
        layout.rendered("out"),
        ["c1/dev/p/default/NetworkPolicy.networking.k8s.io_p_deny.yaml"]
    );
}

/// An app `k` whose `extra-manifests/` is Kustomize: a `NetworkPolicy` it
/// lists, one it does not, and a `ConfigMap` generated from a Python file.
fn kustomized_extra_manifests(layout: &Layout) {
    layout.app("k", "app:\n  path: apps/k/manifests\n  namespace: k\n");
    layout.write("layout/apps/k/manifests/.keep", "");
    layout.write(
        "layout/apps/k/extra-manifests/kustomization.yaml",
        "namePrefix: k-\nresources:\n  - policies/deny.yaml\nconfigMapGenerator:\n  - name: code\n    files:\n      - code/main.py\ngeneratorOptions:\n  disableNameSuffixHash: true\n",
    );
    layout.write(
        "layout/apps/k/extra-manifests/policies/deny.yaml",
        "apiVersion: networking.k8s.io/v1\nkind: NetworkPolicy\nmetadata:\n  name: deny\n",
    );
    layout.write(
        "layout/apps/k/extra-manifests/policies/unlisted.yaml",
        "apiVersion: networking.k8s.io/v1\nkind: NetworkPolicy\nmetadata:\n  name: unlisted\n",
    );
    layout.write(
        "layout/apps/k/extra-manifests/code/main.py",
        "print('hello')\n",
    );
}

#[test]
fn builds_kustomize_extra_manifests_unless_the_instance_opts_out() {
    let layout = Layout::new();
    kustomized_extra_manifests(&layout);
    layout.write(
        "layout/clusters/c1/envs/dev/apps/k/without/app.yaml",
        "app:\n  extraManifests: false\n",
    );

    layout.render("out").assert().success();

    assert_eq!(
        layout.rendered("out"),
        [
            "c1/dev/k/default/ConfigMap_k-code.yaml",
            "c1/dev/k/default/NetworkPolicy.networking.k8s.io_k-deny.yaml",
        ]
    );
}

#[test]
fn generates_a_config_map_from_a_non_yaml_file_of_the_extra_manifests() {
    let layout = Layout::new();
    kustomized_extra_manifests(&layout);

    layout.render("out").assert().success();

    let config_map = layout.read("out/c1/dev/k/default/ConfigMap_k-code.yaml");
    assert!(
        config_map.contains("main.py: |\n    print('hello')\n"),
        "{config_map}"
    );
}

#[test]
fn refuses_an_object_kustomize_extra_manifests_name_like_a_manifest() {
    let layout = Layout::new();
    kustomized_extra_manifests(&layout);
    layout.write(
        "layout/clusters/c1/envs/dev/apps/k/default/manifests/code.yaml",
        "apiVersion: v1\nkind: ConfigMap\nmetadata:\n  name: k-code\n",
    );

    let assert = layout.render("out").assert();

    assert.code(2).stderr(contains(
        "c1/dev/k/default: §6.8, §7.3: ConfigMap_k-code.yaml is declared twice",
    ));
}

#[test]
fn fails_when_kustomize_cannot_build_the_extra_manifests() {
    let layout = Layout::new();
    kustomized_extra_manifests(&layout);
    layout.write(
        "layout/apps/k/extra-manifests/kustomization.yaml",
        "resources:\n  - policies\n",
    );

    let assert = layout.render("out").assert();

    assert.code(2).stderr(contains(
        "c1/dev/k/default: cannot render the extra manifests",
    ));
}

#[test]
fn keeps_the_cache_out_of_the_output() {
    let layout = Layout::new();
    layout.app("p", "app:\n  path: apps/p/manifests\n");
    layout.write("layout/apps/p/manifests/.keep", "");
    trlctl()
        .current_dir(layout.dir.path())
        .args(["render", "--catalog", "layout", "--platform", "layout"])
        .args(["--out", "out", "--cache-dir", "out/cache"])
        .assert()
        .code(2)
        .stderr(contains("which render writes"));
}

#[test]
fn reports_the_violations_of_an_invalid_layout() {
    let layout = Layout::new();
    layout.app("p", "app:\n  path: apps/p/manifests\n  revision: v1\n");
    layout
        .render("out")
        .assert()
        .code(1)
        .stderr(contains("§8.2"));
    assert!(!layout.path("out").exists());
}

#[test]
fn needs_clean_for_a_directory_that_is_not_empty() {
    let layout = Layout::new();
    layout.app("p", "app:\n  path: apps/p/manifests\n");
    layout.write("layout/apps/p/manifests/.keep", "");
    layout.write("out/stale.yaml", "");
    layout
        .render("out")
        .assert()
        .code(2)
        .stderr(contains("pass --clean"));
    layout.render("out").arg("--clean").assert().success();
    assert!(!layout.path("out/stale.yaml").exists());
}

/// Git without the user's or the system's configuration.
const HERMETIC_GIT: [(&str, &str); 2] = [
    ("GIT_CONFIG_GLOBAL", "/dev/null"),
    ("GIT_CONFIG_NOSYSTEM", "1"),
];

fn git(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .arg("-C")
        .arg(dir)
        .envs(HERMETIC_GIT)
        .args(["-c", "user.name=t", "-c", "user.email=t@example.com"])
        .args(args)
        .output()
        .unwrap();
    assert!(output.status.success(), "git {args:?}: {output:?}");
    String::from_utf8(output.stdout).unwrap().trim().to_owned()
}

const REMOTE: &str = "https://git.example.com/org/deploy.git";

/// A repository `REMOTE` designates through Git's own
/// `url.<base>.insteadOf`, as a mirror setting would; returns its local URL
/// and its commit.
fn remote(layout: &Layout) -> (String, String) {
    let repo = layout.path("remote");
    fs::create_dir_all(repo.join("deploy")).unwrap();
    fs::write(
        repo.join("deploy/ns.yaml"),
        "apiVersion: v1\nkind: Namespace\nmetadata:\n  name: from-git\n",
    )
    .unwrap();
    git(&repo, &["init", "--quiet", "--initial-branch", "main"]);
    git(&repo, &["add", "."]);
    git(&repo, &["commit", "--quiet", "--message", "deploy"]);
    (
        format!("file://{}", repo.display()),
        git(&repo, &["rev-parse", "HEAD"]),
    )
}

/// An app whose source is `deploy/` of `REMOTE` at `revision`.
fn git_app(layout: &Layout, revision: &str) {
    layout.write(
        "layout/apps/g/app.yaml",
        &format!("app:\n  url: {REMOTE}\n  path: deploy\n  revision: {revision}\n"),
    );
    layout.write("layout/clusters/c1/envs/dev/apps/g/default/app.yaml", "");
}

fn render_with_git(layout: &Layout, local: &str, out: &str) -> assert_cmd::Command {
    let mut cmd = layout.render(out);
    cmd.envs(HERMETIC_GIT)
        .env("GIT_CONFIG_COUNT", "1")
        .env("GIT_CONFIG_KEY_0", format!("url.{local}.insteadOf"))
        .env("GIT_CONFIG_VALUE_0", REMOTE);
    cmd
}

#[test]
fn renders_a_git_source_through_the_cache() {
    let layout = Layout::new();
    let (local, commit) = remote(&layout);
    git_app(&layout, "main");
    render_with_git(&layout, &local, "out").assert().success();
    assert_eq!(
        layout.rendered("out"),
        ["c1/dev/g/default/Namespace_from-git.yaml"]
    );

    // A commit the cache holds renders without its repository.
    fs::remove_dir_all(layout.path("remote")).unwrap();
    git_app(&layout, &commit);
    render_with_git(&layout, &local, "again").assert().success();
    assert_eq!(tree(&layout.path("out")), tree(&layout.path("again")));

    // A branch is fetched on every run.
    git_app(&layout, "main");
    render_with_git(&layout, &local, "branch")
        .assert()
        .code(2)
        .stderr(contains(
            "c1/dev/g/default: cannot render the source: `git --git-dir",
        ));
}

/// Helm with a configuration and a cache of its own, under the layout's
/// `helm/`.
fn hermetic_helm(layout: &Layout) -> Vec<(&'static str, PathBuf)> {
    let helm = layout.path("helm");
    vec![
        ("HELM_CONFIG_HOME", helm.join("config")),
        ("HELM_CACHE_HOME", helm.join("cache")),
        ("HELM_DATA_HOME", helm.join("data")),
        ("HELM_REPOSITORY_CONFIG", helm.join("repositories.yaml")),
        ("HELM_REPOSITORY_CACHE", helm.join("repository")),
        ("HELM_REGISTRY_CONFIG", helm.join("registry.json")),
    ]
}

fn helm(layout: &Layout, args: &[&str], stdin: &str) {
    let mut child = Command::new("helm")
        .current_dir(layout.dir.path())
        .envs(hermetic_helm(layout))
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(stdin.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(output.status.success(), "helm {args:?}: {output:?}");
}

/// A Helm chart repository serving the files of `dir` only to the basic
/// credentials `u:p`; returns its URL.
fn protected_repository(dir: PathBuf) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}/charts", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for mut stream in listener.incoming().map_while(Result::ok) {
            let mut reader = BufReader::new(stream.try_clone().unwrap());
            let mut request = String::new();
            reader.read_line(&mut request).unwrap();
            let mut authorized = false;
            loop {
                let mut header = String::new();
                if reader.read_line(&mut header).unwrap() == 0 || header == "\r\n" {
                    break;
                }
                if let Some((name, value)) = header.split_once(':') {
                    // `u:p` in base64.
                    authorized |=
                        name.eq_ignore_ascii_case("authorization") && value.trim() == "Basic dTpw";
                }
            }
            let file = request
                .split(' ')
                .nth(1)
                .and_then(|path| path.strip_prefix("/charts/"))
                .filter(|name| !name.contains('/'))
                .and_then(|name| fs::read(dir.join(name)).ok());
            let (status, body) = match (authorized, file) {
                (false, _) => ("401 Unauthorized", Vec::new()),
                (true, Some(body)) => ("200 OK", body),
                (true, None) => ("404 Not Found", Vec::new()),
            };
            let head = format!(
                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nWWW-Authenticate: Basic realm=\"charts\"\r\nConnection: close\r\n\r\n",
                body.len()
            );
            stream.write_all(head.as_bytes()).unwrap();
            stream.write_all(&body).unwrap();
        }
    });
    url
}

#[test]
fn pulls_a_protected_chart_with_the_credentials_of_helms_repository_entry() {
    let layout = Layout::new();
    layout.write(
        "chart/private/Chart.yaml",
        "apiVersion: v2\nname: private\nversion: 0.1.0\n",
    );
    layout.write(
        "chart/private/templates/cm.yaml",
        "apiVersion: v1\nkind: ConfigMap\nmetadata:\n  name: private\n",
    );
    helm(
        &layout,
        &["package", "chart/private", "--destination", "repo"],
        "",
    );
    let url = protected_repository(layout.path("repo"));
    helm(&layout, &["repo", "index", "repo", "--url", &url], "");
    layout.app(
        "p",
        &format!("app:\n  url: {url}\n  chart: private\n  revision: 0.1.0\n"),
    );

    // Without an entry, Helm asks anonymously.
    layout
        .render("anonymous")
        .envs(hermetic_helm(&layout))
        .assert()
        .code(2)
        .stderr(contains("401"));

    // The entry's URL has a trailing slash the app's does not.
    helm(
        &layout,
        &[
            "repo",
            "add",
            "private",
            &format!("{url}/"),
            "--username",
            "u",
            "--password-stdin",
        ],
        "p\n",
    );
    layout
        .render("out")
        .envs(hermetic_helm(&layout))
        .assert()
        .success();
    assert_eq!(
        layout.rendered("out"),
        ["c1/dev/p/default/ConfigMap_private.yaml"]
    );
}
