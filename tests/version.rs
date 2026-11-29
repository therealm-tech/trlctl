use assert_cmd::cargo::cargo_bin_cmd;
use trlctl::SPEC_VERSION;

#[test]
fn version_names_the_specification_version() {
    cargo_bin_cmd!("trlctl")
        .arg("--version")
        .assert()
        .success()
        .stdout(format!(
            "trlctl {} (THEREALM GitOps layout {SPEC_VERSION})\n",
            env!("CARGO_PKG_VERSION")
        ));
}
