// Helpers shared by the integration tests. A `tests/common.rs` would be built
// as a test target of its own, hence `mod.rs`; each test target uses only some
// of the helpers, hence `dead_code`.
#![allow(dead_code)]

use std::fs;
use std::path::Path;

use assert_cmd::cargo::cargo_bin_cmd;
use predicates::Predicate;

/// The binary, isolated from any `TRLCTL_*` variable of the calling shell.
pub fn trlctl() -> assert_cmd::Command {
    let mut cmd = cargo_bin_cmd!("trlctl");
    for (name, _) in std::env::vars().filter(|(name, _)| name.starts_with("TRLCTL_")) {
        cmd.env_remove(name);
    }
    cmd
}

/// `predicate` on the output with `\\` turned into `/`: trlctl joins the
/// relative paths it prints onto the directory given, so on Windows they mix
/// both separators.
pub fn slashed(predicate: impl Predicate<str>) -> impl Predicate<str> {
    predicates::function::function(move |output: &str| predicate.eval(&output.replace('\\', "/")))
}

pub fn copy_dir(from: &Path, to: &Path) {
    fs::create_dir_all(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let target = to.join(entry.file_name());
        if entry.file_type().unwrap().is_dir() {
            copy_dir(&entry.path(), &target);
        } else {
            fs::copy(entry.path(), target).unwrap();
        }
    }
}
