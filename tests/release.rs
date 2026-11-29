//! `scripts/release.sh` against the real compatibility matrix and `src/lib.rs`,
//! in a throwaway repository with a local `origin`.

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};

use trlctl::SPEC_VERSION;

const MATRIX_HEADER: &str = "| trlctl | THEREALM GitOps layout |\n| --- | --- |\n";
const CURRENT: &str = "999.0.0";
const MATRIX: &str = "docs/src/content/docs/reference/compatibility.md";

struct Sandbox {
    dir: tempfile::TempDir,
}

impl Sandbox {
    fn new() -> Self {
        let sandbox = Self {
            dir: tempfile::tempdir().unwrap(),
        };
        let root = Path::new(env!("CARGO_MANIFEST_DIR"));
        for file in [MATRIX, "src/lib.rs", "scripts/release.sh"] {
            let target = sandbox.repo().join(file);
            fs::create_dir_all(target.parent().unwrap()).unwrap();
            fs::copy(root.join(file), target).unwrap();
        }
        sandbox.write(
            "repo/Cargo.toml",
            &format!(
                "[package]\nname = \"trlctl\"\nversion = \"{CURRENT}\"\n\
                 edition = \"2024\"\n\n[workspace]\n"
            ),
        );
        sandbox.write("repo/.gitignore", "target/\n");
        // The script requires the command; no test here changes the version,
        // so it never runs.
        sandbox.write("bin/cargo-set-version", "#!/bin/sh\nexit 1\n");
        fs::set_permissions(
            sandbox.dir.path().join("bin/cargo-set-version"),
            fs::Permissions::from_mode(0o755),
        )
        .unwrap();
        sandbox.run("cargo", &["generate-lockfile", "--offline", "--quiet"]);
        sandbox.run("git", &["init", "--quiet", "--initial-branch", "main"]);
        sandbox.commit_all("initial");
        sandbox.run("git", &["init", "--quiet", "--bare", "../origin.git"]);
        sandbox.run("git", &["remote", "add", "origin", "../origin.git"]);
        sandbox.run("git", &["push", "--quiet", "origin", "main"]);
        sandbox
    }

    fn repo(&self) -> PathBuf {
        self.dir.path().join("repo")
    }

    fn write(&self, file: &str, content: &str) {
        let path = self.dir.path().join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
    }

    fn matrix(&self) -> String {
        fs::read_to_string(self.repo().join(MATRIX)).unwrap()
    }

    /// The matrix page with a row for `CURRENT` on top of the matrix.
    fn matrix_with_row(&self, spec: &str) -> String {
        self.matrix().replace(
            MATRIX_HEADER,
            &format!("{MATRIX_HEADER}| {CURRENT} | {spec} |\n"),
        )
    }

    fn commit_all(&self, message: &str) {
        self.run("git", &["add", "--all"]);
        self.run("git", &["commit", "--quiet", "--message", message]);
    }

    /// Runs in the repository, blind to the caller's Git configuration.
    fn output(&self, program: &str, args: &[&str]) -> Output {
        let path = std::env::join_paths(
            std::iter::once(self.dir.path().join("bin"))
                .chain(std::env::split_paths(&std::env::var_os("PATH").unwrap())),
        )
        .unwrap();
        Command::new(program)
            .args(args)
            .current_dir(self.repo())
            .stdin(Stdio::null())
            .env("PATH", path)
            .env("GIT_CONFIG_GLOBAL", "/dev/null")
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_AUTHOR_NAME", "test")
            .env("GIT_AUTHOR_EMAIL", "test@example.com")
            .env("GIT_COMMITTER_NAME", "test")
            .env("GIT_COMMITTER_EMAIL", "test@example.com")
            .env_remove("CARGO_TARGET_DIR")
            .output()
            .unwrap()
    }

    fn run(&self, program: &str, args: &[&str]) -> String {
        let output = self.output(program, args);
        assert!(
            output.status.success(),
            "{program} {args:?}: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout).unwrap()
    }

    fn release(&self, args: &[&str]) -> String {
        self.run("bash", &[&["scripts/release.sh"], args].concat())
    }
}

#[test]
fn dry_run_shows_the_row_and_changes_nothing() {
    let sandbox = Sandbox::new();
    let before = sandbox.matrix();
    let report = sandbox.release(&["--dry-run", "999.1.0"]);
    assert!(
        report.contains(&format!("matrix:  add | 999.1.0 | {SPEC_VERSION} |\n")),
        "{report}"
    );
    assert_eq!(sandbox.matrix(), before);
    assert_eq!(sandbox.run("git", &["status", "--porcelain"]), "");
    assert_eq!(sandbox.run("git", &["tag"]), "");
}

#[test]
fn a_release_commits_its_row_on_top_of_the_matrix() {
    let sandbox = Sandbox::new();
    let expected = sandbox.matrix_with_row(SPEC_VERSION);
    sandbox.release(&[CURRENT]);
    assert_eq!(sandbox.matrix(), expected);
    assert_eq!(sandbox.run("git", &["status", "--porcelain"]), "");
    assert_eq!(
        sandbox.run("git", &["log", "-1", "--format=%s", &format!("v{CURRENT}")]),
        format!("release {CURRENT}\n")
    );
}

#[test]
fn a_pre_release_adds_no_row() {
    let sandbox = Sandbox::new();
    let report = sandbox.release(&["--dry-run", "999.1.0-rc.1"]);
    assert!(
        report.contains("matrix:  no row for a pre-release\n"),
        "{report}"
    );
}

#[test]
fn a_release_whose_row_is_there_tags_head() {
    let sandbox = Sandbox::new();
    let matrix = sandbox.matrix_with_row(SPEC_VERSION);
    sandbox.write(&format!("repo/{MATRIX}"), &matrix);
    sandbox.commit_all("add the row");
    let report = sandbox.release(&[CURRENT]);
    assert!(report.contains("commit:  none, tagging HEAD\n"), "{report}");
    assert_eq!(sandbox.matrix(), matrix);
}

#[test]
fn refuses_a_row_that_contradicts_spec_version() {
    let sandbox = Sandbox::new();
    sandbox.write(&format!("repo/{MATRIX}"), &sandbox.matrix_with_row("0.0"));
    sandbox.commit_all("add a wrong row");
    let output = sandbox.output("bash", &["scripts/release.sh", CURRENT]);
    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("fix the matrix"));
    assert_eq!(sandbox.run("git", &["tag"]), "");
}
