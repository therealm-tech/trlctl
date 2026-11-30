//! Scaffolding and validation of repositories that follow the THEREALM GitOps
//! layout (<https://github.com/therealm-tech/layout-spec>).

/// Version of the specification the crate implements.
// `scripts/release.sh` reads this line to fill the documentation site's compatibility matrix.
pub const SPEC_VERSION: &str = "1.0";

pub mod docs;
pub mod git;
pub mod init;
pub mod names;
pub mod output;
pub mod render;
pub mod sbom;
pub mod urls;
pub mod validate;
