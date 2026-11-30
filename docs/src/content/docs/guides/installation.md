---
title: Installation
description: Install trlctl with Homebrew, Cargo or a release archive, and verify what you downloaded.
sidebar:
  order: 1
---

## Prerequisites

- macOS or Linux, on arm64 or x86-64;
- Git, optional: `trlctl init` reads the repository's `origin` remote with
  it, and `trlctl validate` checks `repo.platform` against the checkout;
- for [`trlctl render`](/guides/render/) and [`trlctl sbom`](/guides/sbom/)
  only: Helm, Kustomize and
  go-jsonnet's `jsonnet`, and Git for the sources with a `url`.

## Homebrew

On macOS and on Linux:

```sh
brew install therealm-tech/tap/trlctl
```

## Cargo

With Rust 1.88 or later installed through [rustup](https://rustup.rs):

```sh
cargo install --locked trlctl
```

## Prebuilt archives

Each
[GitHub release](https://github.com/therealm-tech/trlctl/releases) carries a
`trlctl-<version>-<target>.tar.gz` archive per target, holding the `trlctl`
binary, the licence and the README, next to its `.sha256` checksum. The
release also carries its SBOM, `trlctl-<version>.cdx.json` (CycloneDX), and
`trlctl-<version>.sigstore.json`, the Sigstore bundle of its provenance
attestation. The Linux binaries are static (musl), so they run on any
distribution:

| Target | Platform |
| --- | --- |
| `aarch64-apple-darwin` | macOS, Apple silicon |
| `x86_64-apple-darwin` | macOS, Intel |
| `aarch64-unknown-linux-musl` | Linux, arm64 |
| `x86_64-unknown-linux-musl` | Linux, x86-64 |

### Download and verify

Set `TARGET` to your platform's target from the table, for instance:

**macOS**, Apple silicon:

```sh
TARGET=aarch64-apple-darwin
```

**Linux**, x86-64:

```sh
TARGET=x86_64-unknown-linux-musl
```

Download the latest archive with the [GitHub CLI](https://cli.github.com):

```sh
gh release download --repo therealm-tech/trlctl --pattern "trlctl-*-${TARGET}.tar.gz"
```

Verify its build provenance attestation, which proves the archive was built
from the trlctl repository by its release workflow:

```sh
gh attestation verify trlctl-*-"${TARGET}".tar.gz --repo therealm-tech/trlctl
```

Without access to GitHub's attestation API, check it against the bundle
attached to the release instead; that form cannot tell a renamed repository
from the original:

```sh
gh release download --repo therealm-tech/trlctl --pattern 'trlctl-*.sigstore.json'
```

```sh
gh attestation verify trlctl-*-"${TARGET}".tar.gz --bundle trlctl-*.sigstore.json --repo therealm-tech/trlctl
```

### Install the binary

Extract it into `trlctl-<version>-<target>/`:

```sh
tar -xzf trlctl-*-"${TARGET}".tar.gz
```

Install `trlctl` into a directory on your `PATH`, here `~/.local/bin`:

```sh
mkdir -p ~/.local/bin
```

```sh
install -m 0755 trlctl-*-"${TARGET}"/trlctl ~/.local/bin/
```

Check the installation, which also prints the version of the specification
the binary implements:

```sh
trlctl --version
```

The [compatibility matrix](/reference/compatibility/) lists it for every
release.
