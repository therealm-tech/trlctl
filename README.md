<p align="center">
  <a href="https://therealm.tech"><img src="docs/assets/therealm-mark.svg" alt="THEREALM logo" width="120"></a>
</p>

# trlctl

[![OpenSSF Scorecard](https://api.scorecard.dev/projects/github.com/therealm-tech/trlctl/badge)](https://scorecard.dev/viewer/?uri=github.com/therealm-tech/trlctl)
[![OpenSSF Best Practices](https://www.bestpractices.dev/projects/17223/badge)](https://www.bestpractices.dev/projects/17223)

`trlctl`, the THEREALM Layout Controller, scaffolds, validates, documents
and renders Git repositories that follow the THEREALM GitOps layout.

Built and maintained by [THEREALM](https://therealm.tech).

## Description

`trlctl` implements the
[THEREALM GitOps layout specification](https://github.com/therealm-tech/layout-spec/blob/main/SPEC.md),
which says where the files describing deployments to Kubernetes clusters live:
its core and its Argo CD binding. It checks a layout before the merge, creates
a cluster's skeleton, renders what every instance deploys and the SBOM of
every cluster, and documents the layout as a site. It works on local checkouts
and does not talk to Argo CD or a cluster. Every command is on the
[documentation site](https://trlctl.therealm.tech), and the design and the
reasoning behind it in [ARCHITECTURE.md](ARCHITECTURE.md).

## The need

A platform team reviews pull requests on its GitOps repository, where a file's
place decides what gets deployed, and where. Without a checker, the rules live
in reviewers' heads. A `values.yaml` one level off, an `app.yaml` setting
`revision` without `url`, or a source path pointing at a chart that does not
exist all look fine in a diff. They surface after the merge: as an app Argo CD
fails to render, or as an override that silently never applies. Starting a new
cluster means copying another one's directory and editing its repository URLs
by hand.

`trlctl validate` runs the specification's checks on the files, before the
merge. Each finding names the file and the section it breaks, and the command
exits non-zero, so it fits a pull-request pipeline:

```sh
trlctl validate --output json
```

`trlctl init` creates a cluster's skeleton with its URLs taken from the
repository's `origin` remote.

## Getting started

### Prerequisites

- macOS, Linux or Windows, on arm64 or x86-64;
- for `trlctl render` and `trlctl sbom`, the tools the
  [installation guide](https://trlctl.therealm.tech/guides/installation/#prerequisites)
  lists.

### Installation

**Homebrew**, on macOS and on Linux:

```sh
brew install therealm-tech/tap/trlctl
```

**Cargo**, with Rust 1.88 or later installed through [rustup](https://rustup.rs):

```sh
cargo install --locked trlctl
```

Prebuilt archives for every platform, the Windows `.zip` included, and how to
verify their provenance, are in the
[installation guide](https://trlctl.therealm.tech/guides/installation/).

### Configuration

Every flag and environment variable is in the
[configuration reference](https://trlctl.therealm.tech/reference/configuration/).

### Usage

Validate the layout of the current repository:

```sh
trlctl validate
```

Every finding names the file at fault and the section of the specification it
breaks, and `trlctl` exits with `1` when there is one.

Write what every instance deploys into `manifests/`, then compare the
renders of two revisions with `diff -r`:

```sh
trlctl render --out manifests
```

## Documentation

The documentation lives at <https://trlctl.therealm.tech>: a guide per
command, and the
[templates reference](https://trlctl.therealm.tech/reference/templates/) for
`trlctl docs render --templates`. For a language model,
[`llms.txt`](https://trlctl.therealm.tech/llms.txt) describes the latest
release.

## Contributing

See [CONTRIBUTING.md](CONTRIBUTING.md).

## License

MIT — see [LICENSE](LICENSE).
