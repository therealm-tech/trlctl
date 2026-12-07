use std::fs;

use assert_cmd::cargo::cargo_bin_cmd;
use predicates::str::contains;

mod common;
use common::{copy_dir, slashed};

#[test]
fn creates_a_site_that_renders_the_layout_around_it() {
    let dir = tempfile::tempdir().unwrap();
    let layout = dir.path().join("gitops");
    fs::create_dir_all(&layout).unwrap();
    cargo_bin_cmd!("trlctl")
        .current_dir(&layout)
        .args(["docs", "site", "docs/site", "--title", "Platform \"docs\""])
        .assert()
        .success()
        .stdout(slashed(contains("docs/site/package-lock.json")))
        .stderr(contains("npm ci && trlctl docs serve"));
    let site = layout.join("docs/site");
    let package = fs::read_to_string(site.join("package.json")).unwrap();
    assert!(package.contains("\"render\": \"trlctl docs render --site .\""));
    let _: serde_json::Value = serde_json::from_str(&package).unwrap();
    let settings: serde_json::Value =
        serde_json::from_str(&fs::read_to_string(site.join("trlctl-site.json")).unwrap()).unwrap();
    assert_eq!(
        settings,
        serde_json::json!({ "title": "Platform \"docs\"", "catalog": "../..", "platform": "../.." })
    );
    for file in [
        "astro.config.mjs",
        "src/content.config.mjs",
        "src/route-data.mjs",
        "src/sidebar.mjs",
        "src/content/docs/index.md",
        ".gitignore",
    ] {
        assert!(site.join(file).is_file(), "{file} missing");
    }
}

#[test]
fn records_the_layout_root_of_every_repo_platform() {
    let dir = tempfile::tempdir().unwrap();
    cargo_bin_cmd!("trlctl")
        .current_dir(dir.path())
        .args([
            "docs",
            "site",
            "site",
            "--catalog",
            "gitops",
            "--platform",
            "gitops",
            "--platform",
            "edge",
        ])
        .assert()
        .success();
    let settings: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(dir.path().join("site/trlctl-site.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(
        settings["platform"],
        serde_json::json!(["../gitops", "../edge"])
    );
}

#[test]
fn records_the_public_url_and_base() {
    let dir = tempfile::tempdir().unwrap();
    cargo_bin_cmd!("trlctl")
        .current_dir(dir.path())
        .args([
            "docs",
            "site",
            "site",
            "--site",
            "https://org.github.io",
            "--base",
            "/gitops",
        ])
        .assert()
        .success();
    let settings: serde_json::Value = serde_json::from_str(
        &fs::read_to_string(dir.path().join("site/trlctl-site.json")).unwrap(),
    )
    .unwrap();
    assert_eq!(settings["site"], "https://org.github.io");
    assert_eq!(settings["base"], "/gitops/");
}

#[test]
fn refuses_a_non_empty_directory_and_a_relative_base() {
    let dir = tempfile::tempdir().unwrap();
    fs::create_dir_all(dir.path().join("site")).unwrap();
    fs::write(dir.path().join("site/keep.md"), "mine").unwrap();
    cargo_bin_cmd!("trlctl")
        .current_dir(dir.path())
        .args(["docs", "site", "site"])
        .assert()
        .code(2)
        .stderr(contains("is not empty"));
    assert_eq!(
        fs::read_to_string(dir.path().join("site/keep.md")).unwrap(),
        "mine"
    );
    cargo_bin_cmd!("trlctl")
        .current_dir(dir.path())
        .args(["docs", "site", "other", "--base", "gitops"])
        .assert()
        .code(2)
        .stderr(contains("does not start with `/`"));
}

#[test]
fn renders_a_site_s_pages_from_its_settings() {
    let dir = tempfile::tempdir().unwrap();
    let layout = dir.path().join("gitops");
    copy_dir(std::path::Path::new("tests/fixtures/example"), &layout);
    cargo_bin_cmd!("trlctl")
        .current_dir(&layout)
        .args(["docs", "site", "site"])
        .assert()
        .success();
    cargo_bin_cmd!("trlctl")
        .current_dir(layout.join("site"))
        .args(["docs", "render", "--site", "."])
        .assert()
        .success();
    let index = fs::read_to_string(layout.join("site/src/content/docs/layout/index.md")).unwrap();
    assert!(index.starts_with("---\ntitle: "));
    assert!(index.contains("href=\"/layout/catalog/apps/whoami/\""));
}

#[test]
fn refuses_a_directory_that_is_no_site() {
    let dir = tempfile::tempdir().unwrap();
    cargo_bin_cmd!("trlctl")
        .current_dir(dir.path())
        .args(["docs", "render", "--site", "."])
        .assert()
        .code(2)
        .stderr(contains("trlctl-site.json"));
    cargo_bin_cmd!("trlctl")
        .current_dir(dir.path())
        .args(["docs", "serve", "."])
        .assert()
        .code(2)
        .stderr(contains("trlctl-site.json"));
}

#[test]
fn serve_asks_for_the_dependencies_first() {
    let dir = tempfile::tempdir().unwrap();
    cargo_bin_cmd!("trlctl")
        .current_dir(dir.path())
        .args(["docs", "site", "site"])
        .assert()
        .success();
    cargo_bin_cmd!("trlctl")
        .current_dir(dir.path().join("site"))
        .args(["docs", "serve"])
        .assert()
        .code(2)
        .stderr(contains("run `npm ci` in it first"));
}

#[test]
fn upgrades_the_files_trlctl_owns_in_a_site_an_older_release_created() {
    let fixture = std::path::Path::new("tests/fixtures/site-1.0.1");
    let dir = tempfile::tempdir().unwrap();
    let site = dir.path().join("site");
    copy_dir(fixture, &site);
    cargo_bin_cmd!("trlctl")
        .current_dir(dir.path())
        .args(["docs", "site", "--upgrade", "site"])
        .assert()
        .success()
        .stdout(slashed(predicates::str::diff(
            "site/src/layout.css\nsite/src/sidebar.mjs\n",
        )))
        .stderr(contains(
            "note: package.json, astro.config.mjs differ from what trlctl",
        ));
    assert_eq!(
        fs::read_to_string(site.join("src/layout.css")).unwrap(),
        include_str!("../src/docs/site/src/layout.css")
    );
    assert!(
        fs::read_to_string(site.join("src/layout.css"))
            .unwrap()
            .contains(".tl-matrix")
    );
    assert_eq!(
        fs::read_to_string(site.join("src/sidebar.mjs")).unwrap(),
        include_str!("../src/docs/site/src/sidebar.mjs")
    );
    for own in [
        "trlctl-site.json",
        "package.json",
        "astro.config.mjs",
        ".gitignore",
        "README.md",
        "src/content/docs/index.md",
    ] {
        assert_eq!(
            fs::read_to_string(site.join(own)).unwrap(),
            fs::read_to_string(fixture.join(own)).unwrap(),
            "{own} changed"
        );
    }
    assert!(!site.join("package-lock.json").exists());
    cargo_bin_cmd!("trlctl")
        .current_dir(dir.path())
        .args(["docs", "site", "--upgrade", "site"])
        .assert()
        .success()
        .stdout("")
        .stderr(contains("the files trlctl owns are up to date"));
}

#[test]
fn upgrades_only_a_site_and_takes_no_creation_option() {
    let dir = tempfile::tempdir().unwrap();
    cargo_bin_cmd!("trlctl")
        .current_dir(dir.path())
        .args(["docs", "site", "--upgrade", "."])
        .assert()
        .code(2)
        .stderr(contains("trlctl-site.json"));
    assert!(fs::read_dir(dir.path()).unwrap().next().is_none());
    cargo_bin_cmd!("trlctl")
        .current_dir(dir.path())
        .args(["docs", "site", "--upgrade", "--title", "Docs", "."])
        .assert()
        .code(2)
        .stderr(contains("cannot be used with"));
}
