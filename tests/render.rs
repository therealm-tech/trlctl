use std::fs;
use std::path::{Path, PathBuf};

use assert_cmd::cargo::cargo_bin_cmd;
use tempfile::TempDir;
use trlctl::docs::export::export;
use trlctl::docs::render::{LinkStyle, Options, Preset, RouteBase, Templates, render};

mod common;
use common::{copy_dir, slashed};

/// A temporary copy of the worked example, outside any Git checkout, and an
/// output directory next to it.
struct Site {
    dir: TempDir,
    root: PathBuf,
    /// The layout roots of the repo platforms; the worked example's alone
    /// unless a test splits it.
    platforms: Vec<PathBuf>,
    source_url: Option<String>,
    route_base: Option<RouteBase>,
}

impl Site {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("example");
        copy_dir(Path::new("tests/fixtures/example"), &root);
        Self {
            dir,
            platforms: vec![root.clone()],
            root,
            source_url: None,
            route_base: None,
        }
    }

    fn out(&self) -> PathBuf {
        self.dir.path().join("site")
    }

    fn render(&self, templates: Templates, style: LinkStyle) -> anyhow::Result<Vec<PathBuf>> {
        self.render_into(&self.out(), templates, style, false)
    }

    fn render_into(
        &self,
        out: &Path,
        templates: Templates,
        style: LinkStyle,
        clean: bool,
    ) -> anyhow::Result<Vec<PathBuf>> {
        let model = export(&self.root, &self.platforms)?;
        render(
            &model,
            &Options {
                catalog: &self.root,
                platforms: &self.platforms,
                templates,
                link_style: style,
                route_base: self.route_base.clone(),
                out,
                clean,
                source_url: self.source_url.as_deref(),
            },
        )
    }

    fn read(&self, path: &str) -> String {
        fs::read_to_string(self.out().join(path)).unwrap()
    }
}

const WHOAMI_PROD: &str = "clusters/prod-eu-1/envs/prod/apps/whoami/default/index.md";

fn markdown() -> Templates {
    Templates::Preset(Preset::Markdown)
}

#[test]
fn renders_a_page_for_every_place_with_the_markdown_preset() {
    let site = Site::new();
    let written = site.render(markdown(), LinkStyle::Files).unwrap();
    for page in [
        "index.md",
        "catalog/apps/whoami/index.md",
        "catalog/apps/whoami/docs/troubleshooting.md",
        "envs/prod/index.md",
        "clusters/mgmt-1/index.md",
        "docs/adding-an-app.md",
        "guide.md",
        "clusters/mgmt-1/BOOTSTRAP.md",
        WHOAMI_PROD,
    ] {
        assert!(
            written.contains(&PathBuf::from(page)),
            "{page} missing from {written:#?}"
        );
    }
    let index = site.read("index.md");
    assert!(index.starts_with("# Platform GitOps repository\n"));
    assert!(index.contains("[whoami](catalog/apps/whoami/index.md)"));
    assert!(index.contains("[Bootstrap mgmt-1](clusters/mgmt-1/BOOTSTRAP.md)"));
    assert!(index.contains("[Repository guide](guide.md)"));
    assert!(index.contains("| nonprod-1 (dev, staging) · prod-eu-1 (prod) |"));
    assert!(index.contains("```mermaid"));
    assert!(
        site.read("clusters/mgmt-1/index.md")
            .contains("| Bootstrap | [")
    );
}

#[test]
fn shows_the_levels_overrides_and_manifests_of_an_instance() {
    let site = Site::new();
    site.render(markdown(), LinkStyle::Files).unwrap();
    let page = site.read(WHOAMI_PROD);
    for part in [
        "| | **catalogue** | **prod** (env) | **prod-eu-1** (cluster) | **default** (instance) |\n",
        "| **app.yaml** | `app.yaml` | — | — | — |\n\
         | **argocd.yaml** | `argocd.yaml` | — | — | `argocd.yaml` |\n\
         | **values.yaml** | `values.yaml` | `values.yaml` | — | — |\n\
         | **extra-manifests/** | `extra-manifests/` | — | — | — |\n\
         | **manifests/** | — | — | — | `manifests/` |\n",
        "<details open>\n<summary><code>argocd.yaml</code></summary>\n",
        "| `syncOptions` | `CreateNamespace=true`<br>+ `RespectIgnoreDifferences=true` (default) \
         | `CreateNamespace=true` (catalogue) |\n",
        "| `whoami.replicaCount` | `3` (prod) | ~~`1`~~ (catalogue) |\n",
        "| Kind | Name | File |\n| --- | --- | --- |\n\
         | HorizontalPodAutoscaler | `whoami` | `horizontal-pod-autoscaler.yaml` (default) |\n",
        "| PodDisruptionBudget | `whoami` | `pod-disruption-budget.yaml` (default) |\n",
        "## Notes\n\n### default\n",
    ] {
        assert!(page.contains(part), "{part} missing from {page}");
    }
    assert!(!page.contains("## Argo CD"));
    let staging = site.read("clusters/nonprod-1/envs/staging/apps/whoami/default/index.md");
    assert!(
        staging.contains("| Namespace | `whoami-staging` (staging) | ~~`whoami`~~ (catalogue) |"),
        "{staging}"
    );
}

#[test]
fn shows_the_extra_manifests_as_plain_manifests_or_who_leaves_them_out() {
    let site = Site::new();
    site.render(markdown(), LinkStyle::Files).unwrap();
    let prod = site.read(WHOAMI_PROD);
    let rows = "| NetworkPolicy | `allow-http` | `allow-http.yaml` (catalogue) |\n\
                |  | `allow-same-namespace` | `allow-same-namespace.yaml` (catalogue) |\n\
                |  | `default-deny-ingress` | `default-deny-ingress.yaml` (catalogue) |\n";
    assert!(prod.contains(rows), "{prod}");
    let dev = site.read("clusters/nonprod-1/envs/dev/apps/whoami/default/index.md");
    assert!(
        dev.contains(
            "The extra manifests of the app are not deployed: dev `app.yaml` sets `extraManifests` to `false`.\n"
        ),
        "{dev}"
    );
    assert!(!dev.contains("allow-http.yaml"), "{dev}");
    let app = site.read("catalog/apps/whoami/index.md");
    for part in [
        "The extra manifests of the app, deployed by every instance but \
         [nonprod-1 · dev](../../../clusters/nonprod-1/envs/dev/apps/whoami/default/index.md).\n",
        "| NetworkPolicy | `allow-http` | `allow-http.yaml` |\n",
    ] {
        assert!(app.contains(part), "{part} missing from {app}");
    }
    assert!(
        !site
            .read("catalog/apps/katib/index.md")
            .contains("extra manifests")
    );
}

#[test]
fn shows_the_extra_manifests_in_starlight() {
    let site = Site::new();
    site.render(Templates::Preset(Preset::Starlight), LinkStyle::Routes)
        .unwrap();
    let prod = site.read(WHOAMI_PROD);
    assert!(
        prod.contains(
            "<tr class=\"tl-first\"><td class=\"tl-kind\" rowspan=\"3\">NetworkPolicy</td>\
             <td class=\"tl-name\"><code>allow-http</code></td><td><span class=\"tl-side\">\
             <span class=\"tl-file\"><span>allow-http.yaml</span></span>\
             <span class=\"tl-chip tl-lv-catalogue\" title=\"apps/whoami/\">catalogue</span></span></td></tr>"
        ),
        "{prod}"
    );
    let dev = site.read("clusters/nonprod-1/envs/dev/apps/whoami/default/index.md");
    assert!(
        dev.contains(
            "The extra manifests of the app are not deployed: \
             <span class=\"tl-chip tl-lv-env\" title=\"env\">dev</span> <span>app.yaml</span> \
             sets <code>extraManifests</code> to <code>false</code>."
        ),
        "{dev}"
    );
    let app = site.read("catalog/apps/whoami/index.md");
    assert!(
        app.contains(
            "deployed by every instance but \
             <a href=\"../../../clusters/nonprod-1/envs/dev/apps/whoami/default/\">nonprod-1 · dev</a>"
        ),
        "{app}"
    );
}

#[test]
fn shows_who_builds_kustomize_extra_manifests() {
    let site = Site::new();
    fs::write(
        site.root
            .join("apps/whoami/extra-manifests/kustomization.yaml"),
        "resources:\n  - network-policies/allow-http.yaml\n",
    )
    .unwrap();

    site.render(markdown(), LinkStyle::Files).unwrap();

    let prod = site.read(WHOAMI_PROD);
    let app = site.read("catalog/apps/whoami/index.md");
    assert!(
        prod.contains(
            "The extra manifests of the app are built by Kustomize from `extra-manifests/kustomization.yaml`.\n"
        ),
        "{prod}"
    );
    assert!(!prod.contains("allow-http.yaml"), "{prod}");
    assert!(
        app.contains(
            "The extra manifests of the app, built by Kustomize from `extra-manifests/kustomization.yaml` \
             and deployed by every instance but"
        ),
        "{app}"
    );
}

#[test]
fn shows_who_builds_kustomize_extra_manifests_in_starlight() {
    let site = Site::new();
    fs::write(
        site.root
            .join("apps/whoami/extra-manifests/kustomization.yaml"),
        "resources:\n  - network-policies/allow-http.yaml\n",
    )
    .unwrap();

    site.render(Templates::Preset(Preset::Starlight), LinkStyle::Routes)
        .unwrap();

    let prod = site.read(WHOAMI_PROD);
    assert!(
        prod.contains(
            "<p class=\"tl-hint\">The extra manifests of the app are built by Kustomize from \
             <span class=\"tl-chip tl-lv-catalogue\" title=\"apps/whoami/\">catalogue</span> \
             <span>extra-manifests/kustomization.yaml</span>.</p>"
        ),
        "{prod}"
    );
}

#[test]
fn shows_the_keys_a_level_overrides_and_folds_a_long_file() {
    let site = Site::new();
    let keys = |value: &str| -> String {
        (0..9)
            .map(|i| format!("k{i}: {value}"))
            .collect::<Vec<_>>()
            .join("\n")
    };
    let (catalogue, prod) = (keys("a"), keys("b"));
    fs::write(
        site.root.join("apps/whoami/values.yaml"),
        format!("{catalogue}\nargs: [--port=80, --verbose]\n"),
    )
    .unwrap();
    fs::write(
        site.root.join("envs/prod/apps/whoami/values.yaml"),
        format!("{prod}\nargs: [--port=8080, --verbose]\n"),
    )
    .unwrap();
    site.render(starlight(), LinkStyle::Routes).unwrap();
    let page = site.read(WHOAMI_PROD);
    for part in [
        "## Overrides\n",
        "<details class=\"tl-file\" open>\n<summary><code>argocd.yaml</code></summary>",
        "<details class=\"tl-file\">\n<summary><code>values.yaml</code></summary>",
        "<span class=\"tl-key\">args<span class=\"tl-sub\">list · 2 items</span></span>",
        "<span class=\"tl-ln tl-ln-win\"><span class=\"tl-add\" aria-label=\"added\">+</span><span>--port=8080</span></span>\
         <span class=\"tl-ln tl-ln-win\"><span></span><span>--verbose</span></span>",
        "<span class=\"tl-ln tl-ln-old\"><span class=\"tl-del\" aria-label=\"dropped\">−</span><span>--port=80</span></span>\
         <span class=\"tl-ln tl-ln-kept\"><span></span><span>--verbose</span></span>",
        "<span class=\"tl-chip tl-lv-env\" title=\"prod · envs/prod/apps/whoami/values.yaml\">prod</span>",
    ] {
        assert!(page.contains(part), "{part} missing from {page}");
    }
    assert!(
        !page.contains("\n\n</"),
        "a blank line ends the HTML: {page}"
    );
}

#[test]
fn copies_the_referenced_assets_and_links_them() {
    let site = Site::new();
    let docs = site.root.join("apps/whoami/docs");
    fs::create_dir_all(docs.join("img")).unwrap();
    fs::write(docs.join("img/flow.png"), "png").unwrap();
    fs::write(
        site.root.join("apps/whoami/README.md"),
        "# whoami\n\n![flow](docs/img/flow.png)\n",
    )
    .unwrap();
    site.render(markdown(), LinkStyle::Files).unwrap();
    assert_eq!(site.read("catalog/apps/whoami/docs/img/flow.png"), "png");
    assert!(
        site.read("catalog/apps/whoami/index.md")
            .contains("![flow](docs/img/flow.png)")
    );
}

#[test]
fn writes_starlight_frontmatter_and_route_links() {
    let site = Site::new();
    site.render(Templates::Preset(Preset::Starlight), LinkStyle::Routes)
        .unwrap();
    let page = site.read(WHOAMI_PROD);
    assert!(
        page.starts_with("---\ntitle: \"whoami\"\nsidebar:\n  label: \"prod-eu-1 · prod\"\n---\n")
    );
    for (path, label) in [
        ("index.md", "Overview"),
        ("catalog/apps/whoami/index.md", "whoami"),
        ("envs/prod/index.md", "prod"),
        ("clusters/mgmt-1/index.md", "mgmt-1"),
    ] {
        let frontmatter = format!("\nsidebar:\n  label: \"{label}\"\n---\n");
        assert!(site.read(path).contains(&frontmatter), "{path}");
    }
    assert!(!page.contains("\n# "));
    assert!(page.contains("<a href=\"../../../../../\">prod-eu-1</a>"));
    let doc = site.read("catalog/apps/whoami/docs/troubleshooting.md");
    assert!(doc.starts_with("---\ntitle: \"Troubleshooting whoami\"\n---\n"));
    assert!(!doc.contains("# Troubleshooting whoami"));
}

#[test]
fn labels_a_named_instance_with_its_app_and_name() {
    let site = Site::new();
    let instances = site
        .root
        .join("clusters/prod-eu-1/envs/prod/apps/team-quotas");
    fs::rename(instances.join("default"), instances.join("blue")).unwrap();
    site.render(Templates::Preset(Preset::Starlight), LinkStyle::Routes)
        .unwrap();
    assert!(
        site.read("clusters/prod-eu-1/envs/prod/apps/team-quotas/blue/index.md")
            .contains("\n  label: \"prod-eu-1 · prod · blue\"\n")
    );
}

#[test]
fn writes_absolute_route_links_under_a_route_base() {
    let site = Site::new();
    let docs = site.root.join("apps/whoami/docs");
    fs::create_dir_all(docs.join("img")).unwrap();
    fs::write(docs.join("img/flow.png"), "png").unwrap();
    fs::write(
        docs.join("troubleshooting.md"),
        "# Troubleshooting whoami\n\nBack to [whoami](../README.md).\n\n![flow](img/flow.png)\n",
    )
    .unwrap();
    cargo_bin_cmd!("trlctl")
        .args(["docs", "render", "--preset", "starlight", "--catalog"])
        .arg(&site.root)
        .arg("--platform")
        .arg(&site.root)
        .arg("--out")
        .arg(site.out())
        .env("TRLCTL_DOCS_ROUTE_BASE", "/layout")
        .assert()
        .success();
    let page = site.read(WHOAMI_PROD);
    assert!(page.contains("<a href=\"/layout/clusters/prod-eu-1/\">prod-eu-1</a>"));
    assert!(
        site.read("catalog/apps/whoami/index.md")
            .contains("[troubleshooting](/layout/catalog/apps/whoami/docs/troubleshooting/)")
    );
    let doc = site.read("catalog/apps/whoami/docs/troubleshooting.md");
    assert!(doc.contains("[whoami](/layout/catalog/apps/whoami/)"));
    assert!(doc.contains("![flow](img/flow.png)"));
}

#[test]
fn refuses_a_route_base_with_links_to_files() {
    let site = Site::new();
    let templates = site.dir.path().join("templates");
    fs::create_dir_all(&templates).unwrap();
    fs::write(templates.join("index.md.j2"), "# {{ page.title }}\n").unwrap();
    let render = |extra: &[&std::ffi::OsStr]| {
        cargo_bin_cmd!("trlctl")
            .args(["docs", "render", "--route-base", "/layout/", "--catalog"])
            .arg(&site.root)
            .arg("--platform")
            .arg(&site.root)
            .arg("--out")
            .arg(site.out())
            .args(extra)
            .assert()
            .code(2)
            .stderr(predicates::str::contains(
                "--route-base needs the routes link style",
            ));
    };
    render(&["--link-style".as_ref(), "files".as_ref()]);
    render(&["--templates".as_ref(), templates.as_os_str()]);
    assert!(!site.out().exists());
}

#[test]
fn renders_only_the_kinds_a_template_directory_defines() {
    let site = Site::new();
    let templates = site.dir.path().join("templates");
    fs::create_dir_all(&templates).unwrap();
    fs::write(templates.join("app.md.j2"), "{{ page.title }}\n").unwrap();
    fs::write(
        templates.join("instance.txt.j2"),
        "{{ instance.id }} -> {{ link(\"app\", instance.app) }}\n",
    )
    .unwrap();
    let written = site
        .render(Templates::Dir(templates), LinkStyle::Files)
        .unwrap();
    assert!(!written.contains(&PathBuf::from("index.md")));
    assert!(!written.contains(&PathBuf::from("envs/prod/index.md")));
    assert_eq!(
        site.read("clusters/prod-eu-1/envs/prod/apps/whoami/default/index.txt"),
        "prod-eu-1/prod/whoami/default -> ../../../../../../../catalog/apps/whoami/index.md\n"
    );
    assert_eq!(site.read("catalog/apps/whoami/index.md"), "whoami\n");
    assert!(written.contains(&PathBuf::from("docs/adding-an-app.md")));
}

#[test]
fn refuses_two_templates_for_one_kind() {
    let site = Site::new();
    let templates = site.dir.path().join("templates");
    fs::create_dir_all(&templates).unwrap();
    fs::write(templates.join("app.md.j2"), "a").unwrap();
    fs::write(templates.join("app.mdx.j2"), "b").unwrap();
    let error = site
        .render(Templates::Dir(templates), LinkStyle::Files)
        .unwrap_err();
    assert!(
        error
            .to_string()
            .contains("two templates render the app pages")
    );
}

#[test]
fn names_the_template_that_fails() {
    let site = Site::new();
    let templates = site.dir.path().join("templates");
    fs::create_dir_all(&templates).unwrap();
    fs::write(templates.join("app.md.j2"), "{{ app.missing.field }}").unwrap();
    let error = site
        .render(Templates::Dir(templates), LinkStyle::Files)
        .unwrap_err();
    assert!(format!("{error:#}").contains("app.md.j2"), "{error:#}");
}

#[test]
fn refuses_a_non_empty_output_unless_cleaning_it() {
    let site = Site::new();
    let out = site.out();
    fs::create_dir_all(&out).unwrap();
    fs::write(out.join("stale.md"), "old").unwrap();
    let error = site
        .render_into(&out, markdown(), LinkStyle::Files, false)
        .unwrap_err();
    assert!(error.to_string().contains("--clean"));
    site.render_into(&out, markdown(), LinkStyle::Files, true)
        .unwrap();
    assert!(!out.join("stale.md").exists());
    assert!(out.join("index.md").exists());
}

#[test]
fn refuses_an_output_that_holds_or_feeds_the_layout() {
    let site = Site::new();
    let holding = site
        .render_into(site.dir.path(), markdown(), LinkStyle::Files, true)
        .unwrap_err();
    assert!(holding.to_string().contains("holds the layout root"));
    let feeding = site
        .render_into(
            &site.root.join("docs/site"),
            markdown(),
            LinkStyle::Files,
            false,
        )
        .unwrap_err();
    assert!(feeding.to_string().contains("which the layout reads"));
    assert!(site.root.join("apps").exists());
}

#[test]
fn prints_the_rendered_files() {
    let site = Site::new();
    cargo_bin_cmd!("trlctl")
        .args(["docs", "render", "--preset", "starlight", "--catalog"])
        .arg(&site.root)
        .arg("--platform")
        .arg(&site.root)
        .arg("--out")
        .arg(site.out())
        .assert()
        .success()
        .stdout(slashed(predicates::str::contains("site/index.md")));
    assert!(site.read("index.md").starts_with("---\n"));
}

/// Waits up to ten seconds for `check` to hold.
#[cfg(unix)]
fn eventually(mut check: impl FnMut() -> bool) -> bool {
    for _ in 0..100 {
        if check() {
            return true;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    false
}

#[cfg(unix)]
#[test]
fn does_not_render_again_without_a_change() {
    use std::process::{Command, Stdio};

    let site = Site::new();
    let mut child = Command::new(assert_cmd::cargo::cargo_bin!("trlctl"))
        .args(["docs", "render", "--watch", "--catalog"])
        .arg(&site.root)
        .arg("--platform")
        .arg(&site.root)
        .arg("--out")
        .arg(site.out())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let index = site.out().join("index.md");
    assert!(eventually(|| index.exists()), "first render missing");
    let modified = || fs::metadata(&index).and_then(|m| m.modified()).ok();
    let first = modified();
    std::thread::sleep(std::time::Duration::from_millis(1500));
    let later = modified();
    child.kill().unwrap();
    child.wait().unwrap();
    assert_eq!(first, later, "a render triggered another");
}

#[cfg(unix)]
#[test]
fn renders_again_on_changes_and_stops_on_sigterm() {
    use std::process::{Command, Stdio};

    let site = Site::new();
    let mut child = Command::new(assert_cmd::cargo::cargo_bin!("trlctl"))
        .args(["docs", "render", "--watch", "--catalog"])
        .arg(&site.root)
        .arg("--platform")
        .arg(&site.root)
        .arg("--out")
        .arg(site.out())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    let index = site.out().join("index.md");
    assert!(eventually(|| index.exists()), "first render missing");
    // Give the watcher time to start before editing.
    std::thread::sleep(std::time::Duration::from_millis(500));
    fs::write(site.root.join("README.md"), "# Edited\n\nNew text.\n").unwrap();
    assert!(
        eventually(|| fs::read_to_string(&index).is_ok_and(|page| page.contains("New text."))),
        "the edit was not rendered"
    );
    fs::remove_file(site.root.join("clusters/prod-eu-1/cluster.yaml")).unwrap();
    fs::write(site.root.join("README.md"), "# Broken\n").unwrap();
    std::thread::sleep(std::time::Duration::from_millis(1500));
    assert!(
        child.try_wait().unwrap().is_none(),
        "a violation stopped the watch"
    );
    let status = Command::new("kill")
        .args(["-TERM", &child.id().to_string()])
        .status()
        .unwrap();
    assert!(status.success());
    let mut exit = None;
    assert!(eventually(|| {
        exit = child.try_wait().unwrap();
        exit.is_some()
    }));
    assert!(exit.unwrap().success(), "exited with {exit:?}");
}

#[test]
fn renders_the_documented_template_example() {
    let site = Site::new();
    let written = site
        .render(
            Templates::Dir(PathBuf::from("examples/templates/inventory")),
            LinkStyle::Files,
        )
        .unwrap();
    assert!(!written.contains(&PathBuf::from("catalog/apps/whoami/index.md")));
    let index = site.read("index.md");
    assert!(index.contains(
        "| [prod-eu-1/prod/whoami/default](clusters/prod-eu-1/envs/prod/apps/whoami/default/index.md) | helm `apps/whoami/charts/whoami` | `catalog-2026.10.0` | whoami | 0 |"
    ));
    assert!(index.contains("THEREALM GitOps layout\n2.1."));
    let policies =
        site.read("clusters/nonprod-1/envs/dev/apps/team-network-policies/default/index.md");
    assert!(policies.contains("| depends on | [nonprod-1/dev/team-quotas/default]("));
    assert!(policies.contains("[Back to the inventory](../../../../../../../index.md)"));
}

/// Points every cluster of the worked example at `url` for both roles.
fn repository(site: &Site, url: &str) {
    for cluster in ["mgmt-1", "nonprod-1", "prod-eu-1"] {
        let revision = if cluster == "prod-eu-1" {
            "catalog-2026.10.0"
        } else {
            "main"
        };
        fs::write(
            site.root.join(format!("clusters/{cluster}/cluster.yaml")),
            format!(
                "repo:\n  catalog:\n    url: {url}\n    revision: {revision}\n  platform:\n    url: {url}\n    revision: main\n"
            ),
        )
        .unwrap();
    }
}

#[test]
fn links_repository_files_to_github() {
    let site = Site::new();
    repository(&site, "https://github.com/org/gitops.git");
    fs::write(
        site.root.join("README.md"),
        "# GitOps\n\nSee [the design](ARCHITECTURE.md#why), [the clusters](clusters/), \
         [bootstrap](clusters/mgmt-1/BOOTSTRAP.md) and [nothing](missing.md).\n",
    )
    .unwrap();
    fs::write(site.root.join("ARCHITECTURE.md"), "# Architecture\n").unwrap();
    site.render(markdown(), LinkStyle::Files).unwrap();
    let index = site.read("index.md");
    assert!(
        index.contains("[the design](https://github.com/org/gitops/blob/main/ARCHITECTURE.md#why)"),
        "{index}"
    );
    assert!(
        index.contains("[the clusters](https://github.com/org/gitops/tree/main/clusters)"),
        "{index}"
    );
    assert!(
        index.contains("[bootstrap](clusters/mgmt-1/BOOTSTRAP.md)"),
        "{index}"
    );
    assert!(index.contains("[nothing](missing.md)"), "{index}");
}

#[test]
fn links_catalogue_files_at_the_default_branch_when_clusters_disagree() {
    let site = Site::new();
    repository(&site, "https://github.com/org/gitops.git");
    fs::write(
        site.root.join("apps/whoami/README.md"),
        "# whoami\n\nIts [values](values.yaml).\n",
    )
    .unwrap();
    site.render(markdown(), LinkStyle::Files).unwrap();
    assert!(
        site.read("catalog/apps/whoami/index.md")
            .contains("[values](https://github.com/org/gitops/blob/HEAD/apps/whoami/values.yaml)")
    );
}

#[test]
fn links_repository_files_through_a_source_url() {
    let mut site = Site::new();
    site.source_url =
        Some("https://git.example.com/platform/gitops/src/branch/main/{path}".to_owned());
    fs::write(
        site.root.join("README.md"),
        "# GitOps\n\n[Root](clusters/mgmt-1/root.yaml)\n",
    )
    .unwrap();
    site.render(markdown(), LinkStyle::Files).unwrap();
    assert!(site.read("index.md").contains(
        "[Root](https://git.example.com/platform/gitops/src/branch/main/clusters/mgmt-1/root.yaml)"
    ));
}

#[test]
fn gives_custom_templates_the_source_url_of_a_cluster() {
    let site = Site::new();
    repository(&site, "https://github.com/org/gitops.git");
    let templates = site.dir.path().join("templates");
    fs::create_dir(&templates).unwrap();
    fs::write(
        templates.join("index.md.j2"),
        "{{ source_url('prod-eu-1', 'catalog', 'apps/') }}\n\
         {{ source_url('mgmt-1', 'platform', 'clusters/mgmt-1/cluster.yaml') or 'no link' }}\n",
    )
    .unwrap();
    site.render(Templates::Dir(templates.clone()), LinkStyle::Files)
        .unwrap();
    assert_eq!(
        site.read("index.md"),
        "https://github.com/org/gitops/tree/catalog-2026.10.0/apps\n\
         https://github.com/org/gitops/blob/main/clusters/mgmt-1/cluster.yaml\n"
    );

    repository(&site, "https://git.example.com/org/gitops.git");
    fs::write(
        templates.join("index.md.j2"),
        "{{ source_url('mgmt-1', 'platform', 'README.md') is none }}\n",
    )
    .unwrap();
    site.render_into(
        &site.out(),
        Templates::Dir(templates),
        LinkStyle::Files,
        true,
    )
    .unwrap();
    assert_eq!(site.read("index.md"), "True\n");
}

fn starlight() -> Templates {
    Templates::Preset(Preset::Starlight)
}

/// The worked example rendered with the `starlight` preset under `/layout/`.
fn routed() -> Site {
    let mut site = Site::new();
    site.route_base = Some("/layout/".parse().unwrap());
    site
}

/// Keeps only the cluster `mgmt-1`, which runs `argocd` in `prod`.
fn only_mgmt(site: &Site) {
    for dir in [
        "clusters/nonprod-1",
        "clusters/prod-eu-1",
        "envs/dev",
        "envs/staging",
    ] {
        fs::remove_dir_all(site.root.join(dir)).unwrap();
    }
}

const ARGOCD_DIR: &str = "clusters/mgmt-1/envs/prod/apps/argocd";

#[test]
fn shows_the_only_instance_of_an_app_on_the_app_page() {
    let site = routed();
    fs::write(
        site.root.join(ARGOCD_DIR).join("default/README.md"),
        "# argocd on mgmt-1\n",
    )
    .unwrap();
    fs::write(
        site.root.join("docs/adding-an-app.md"),
        format!(
            "# Adding an app\n\nSee [the instance](../{ARGOCD_DIR}/default/README.md) \
             and [the cluster](../clusters/mgmt-1/apps/argocd/README.md#notes).\n"
        ),
    )
    .unwrap();
    let written = site.render(starlight(), LinkStyle::Routes).unwrap();
    assert!(!written.contains(&PathBuf::from(format!("{ARGOCD_DIR}/default/index.md"))));
    assert!(written.contains(&PathBuf::from(WHOAMI_PROD)));
    let doc = site.read("docs/adding-an-app.md");
    assert!(
        doc.contains("[the instance](/layout/catalog/apps/argocd/)"),
        "{doc}"
    );
    assert!(
        doc.contains("[the cluster](/layout/catalog/apps/argocd/#notes)"),
        "{doc}"
    );
}

#[test]
fn keeps_a_page_for_every_instance_with_a_template_directory() {
    let site = Site::new();
    let templates = site.dir.path().join("templates");
    fs::create_dir_all(&templates).unwrap();
    fs::write(templates.join("instance.md.j2"), "{{ page.title }}\n").unwrap();
    fs::write(templates.join("env.md.j2"), "{{ page.title }}\n").unwrap();
    only_mgmt(&site);
    let written = site
        .render(Templates::Dir(templates), LinkStyle::Files)
        .unwrap();
    for page in [
        format!("{ARGOCD_DIR}/default/index.md"),
        "envs/prod/index.md".to_owned(),
    ] {
        assert!(written.contains(&PathBuf::from(&page)), "{page}");
    }
    assert!(!written.contains(&PathBuf::from("guide.md")));
}

#[test]
fn gives_a_lone_env_a_page_only_when_it_is_documented() {
    let site = routed();
    only_mgmt(&site);
    let written = site.render(starlight(), LinkStyle::Routes).unwrap();
    assert!(!written.contains(&PathBuf::from("envs/prod/index.md")));
    assert!(!site.read("clusters/mgmt-1/index.md").contains("Env page"));
    fs::write(site.root.join("envs/prod/README.md"), "# Production\n").unwrap();
    let written = site
        .render_into(&site.out(), starlight(), LinkStyle::Routes, true)
        .unwrap();
    assert!(written.contains(&PathBuf::from("envs/prod/index.md")));
}

#[test]
fn renders_the_bootstrap_and_the_root_readme_on_pages_of_their_own() {
    let site = routed();
    fs::write(
        site.root.join("docs/adding-an-app.md"),
        "# Adding an app\n\nRead [the guide](../README.md#apps) \
         and [the bootstrap](../clusters/mgmt-1/BOOTSTRAP.md).\n",
    )
    .unwrap();
    let written = site.render(starlight(), LinkStyle::Routes).unwrap();
    for page in ["guide.md", "clusters/mgmt-1/BOOTSTRAP.md"] {
        assert!(written.contains(&PathBuf::from(page)), "{page}");
    }
    let doc = site.read("docs/adding-an-app.md");
    assert!(doc.contains("[the guide](/layout/guide/#apps)"), "{doc}");
    assert!(
        doc.contains("[the bootstrap](/layout/clusters/mgmt-1/bootstrap/)"),
        "{doc}"
    );
}

#[test]
fn shows_an_app_with_one_instance_on_its_page() {
    let site = routed();
    repository(&site, "https://github.com/org/gitops.git");
    site.render(starlight(), LinkStyle::Routes).unwrap();
    let page = site.read("catalog/apps/argocd/index.md");
    for part in [
        "<span class=\"tl-chip tl-lv-instance\">10.11.6</span>",
        "## Configuration\n",
        "<div class=\"tl-scroll\"><table class=\"tl-matrix\">",
        "<tr><th scope=\"row\">app.yaml</th>",
        "<a class=\"tl-chip tl-lv-clusterApp\" href=\"https://github.com/org/gitops/tree/main/clusters/mgmt-1/apps/argocd\" title=\"clusters/mgmt-1/apps/argocd/\">mgmt-1</a>",
        "<a href=\"https://github.com/org/gitops/blob/main/clusters/mgmt-1/envs/prod/apps/argocd/default/app.yaml\">app.yaml</a>",
    ] {
        assert!(page.contains(part), "{part} missing from {page}");
    }
    assert!(
        !page.contains("\n\n</t"),
        "a blank line ends the HTML: {page}"
    );
}

#[test]
fn lists_the_instances_of_an_app_that_has_several() {
    let site = routed();
    site.render(starlight(), LinkStyle::Routes).unwrap();
    let page = site.read("catalog/apps/whoami/index.md");
    for part in [
        "## Deployments\n",
        "<a href=\"/layout/clusters/nonprod-1/envs/staging/apps/whoami/default/\">nonprod-1 · staging</a>",
        "<a class=\"tl-chip tl-lv-env\" title=\"envs/staging/apps/whoami/app.yaml\">app</a>",
        "## Catalogue\n",
    ] {
        assert!(page.contains(part), "{part} missing from {page}");
    }
    assert!(!page.contains("## Settings"));
    let index = site.read("index.md");
    assert!(index.contains(
        "<span class=\"tl-where\">nonprod-1 <span class=\"tl-muted\">dev, staging</span></span>"
    ));
    assert!(index.contains("<a href=\"/layout/guide/\">Repository guide</a>"));
    let cluster = site.read("clusters/nonprod-1/index.md");
    assert!(cluster.contains("## staging\n\n[Env page](/layout/envs/staging/)"));
}

/// The worked example split in two repo platforms sharing its catalogue:
/// `prod-eu-1` moves to `edge`, a repository of its own on GitHub, with an
/// `envs/prod/` and a root `README.md` of its own.
fn split(site: &mut Site) -> PathBuf {
    repository(site, "https://github.com/org/gitops.git");
    let edge = site.dir.path().join("edge");
    fs::create_dir_all(edge.join("clusters")).unwrap();
    fs::create_dir_all(edge.join("envs/prod")).unwrap();
    fs::rename(
        site.root.join("clusters/prod-eu-1"),
        edge.join("clusters/prod-eu-1"),
    )
    .unwrap();
    fs::write(
        edge.join("clusters/prod-eu-1/cluster.yaml"),
        "repo:\n  catalog:\n    url: https://github.com/org/gitops.git\n    revision: main\n  \
         platform:\n    url: https://github.com/org/edge.git\n    revision: main\n",
    )
    .unwrap();
    fs::write(
        site.root.join("envs/prod/README.md"),
        "# Prod\n\nSee [the Argo CD values](apps/argocd/values.yaml).\n",
    )
    .unwrap();
    fs::write(
        edge.join("envs/prod/README.md"),
        "# Prod on the edge\n\nRead by [its cluster](../../clusters/prod-eu-1/cluster.yaml).\n",
    )
    .unwrap();
    fs::write(edge.join("README.md"), "# Edge\n\nThe edge clusters.\n").unwrap();
    site.platforms.push(edge.clone());
    edge
}

#[test]
fn renders_one_site_for_several_repo_platforms() {
    let mut site = Site::new();
    split(&mut site);
    site.render(markdown(), LinkStyle::Files).unwrap();
    let prod = site.read("envs/prod/index.md");
    for expected in [
        "See [the Argo CD values](https://github.com/org/gitops/blob/main/envs/prod/apps/argocd/values.yaml).",
        "Read by [its cluster](https://github.com/org/edge/blob/main/clusters/prod-eu-1/cluster.yaml).",
        "[mgmt-1](../../clusters/mgmt-1/index.md), [prod-eu-1](../../clusters/prod-eu-1/index.md)",
    ] {
        assert!(prod.contains(expected), "{expected} missing from {prod}");
    }
    for cluster in ["mgmt-1", "nonprod-1", "prod-eu-1"] {
        assert!(
            site.out()
                .join(format!("clusters/{cluster}/index.md"))
                .is_file()
        );
    }
    let index = site.read("index.md");
    assert!(index.contains("The edge clusters."), "{index}");
    assert!(index.contains("[Edge](guide-2.md)"), "{index}");
    assert!(site.read("guide-2.md").contains("The edge clusters."));
}

#[test]
fn refuses_two_documents_rendering_to_one_page() {
    let mut site = Site::new();
    let edge = split(&mut site);
    fs::create_dir_all(edge.join("docs")).unwrap();
    fs::copy(
        site.root.join("docs/adding-an-app.md"),
        edge.join("docs/adding-an-app.md"),
    )
    .unwrap();
    let error = site
        .render(markdown(), LinkStyle::Files)
        .unwrap_err()
        .to_string();
    for path in [
        site.root.join("docs/adding-an-app.md"),
        edge.join("docs/adding-an-app.md"),
    ] {
        assert!(error.contains(&path.display().to_string()), "{error}");
    }
    assert!(!site.out().join("docs").exists());
}
