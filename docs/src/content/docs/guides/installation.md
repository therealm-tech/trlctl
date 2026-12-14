---
title: Installation
description: Install trlctl with Homebrew, Cargo or a release archive, on macOS, Linux or Windows, and verify what you downloaded.
sidebar:
  order: 1
---

## Prerequisites

- macOS, Linux or Windows, on arm64 or x86-64;
- Git, optional: `trlctl init` reads the repository's `origin` remote with
  it, and `trlctl validate` checks `repo.platform` against the checkout;
- for [`trlctl render`](/guides/render/) and [`trlctl sbom`](/guides/sbom/)
  only: Helm, Kustomize and go-jsonnet's `jsonnet`, the versions your Argo CD
  runs, and Git for the sources with a `url`.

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
[GitHub release](https://github.com/therealm-tech/trlctl/releases) carries an
archive per target, holding the `trlctl` binary, the licence and the README,
next to its `.sha256` checksum: `trlctl-<version>-<target>.tar.gz` on macOS and
Linux, `trlctl-<version>-<target>.zip` with `trlctl.exe` on Windows. The
release also carries its SBOM, `trlctl-<version>.cdx.json` (CycloneDX), and
`trlctl-<version>.sigstore.json`, the Sigstore bundle of its provenance
attestation, which covers every archive. The Linux binaries are static (musl),
so they run on any distribution; the Windows binaries carry the C runtime, so
they need no Visual C++ Redistributable:

| Target | Platform |
| --- | --- |
| `aarch64-apple-darwin` | macOS, Apple silicon |
| `x86_64-apple-darwin` | macOS, Intel |
| `aarch64-unknown-linux-musl` | Linux, arm64 |
| `x86_64-unknown-linux-musl` | Linux, x86-64 |
| `aarch64-pc-windows-msvc` | Windows, arm64 |
| `x86_64-pc-windows-msvc` | Windows, x86-64 |

### Download and verify on macOS and Linux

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

### Install the binary on macOS and Linux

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

### Download and verify on Windows

In PowerShell, set `$Target` to your platform's target from the table, here
x86-64:

```powershell
$Target = "x86_64-pc-windows-msvc"
```

Download the latest archive with the [GitHub CLI](https://cli.github.com),
and keep its name, since PowerShell does not expand `*` for other programs:

```powershell
gh release download --repo therealm-tech/trlctl --pattern "trlctl-*-$Target.zip"
```

```powershell
$Archive = (Get-Item "trlctl-*-$Target.zip").Name
```

Verify its build provenance attestation:

```powershell
gh attestation verify $Archive --repo therealm-tech/trlctl
```

Or, without access to GitHub's attestation API, against the bundle attached to
the release:

```powershell
gh release download --repo therealm-tech/trlctl --pattern 'trlctl-*.sigstore.json'
```

```powershell
gh attestation verify $Archive --bundle (Get-Item 'trlctl-*.sigstore.json').Name --repo therealm-tech/trlctl
```

### Install the binary on Windows

Extract it into `trlctl-<version>-<target>\`:

```powershell
Expand-Archive $Archive -DestinationPath .
```

Copy `trlctl.exe` into a directory of its own, here
`%LOCALAPPDATA%\Programs\trlctl`:

```powershell
$Dir = "$env:LOCALAPPDATA\Programs\trlctl"
```

```powershell
New-Item -ItemType Directory -Force $Dir
```

```powershell
Copy-Item "$($Archive -replace '\.zip$')\trlctl.exe" $Dir
```

Add that directory to your user `PATH`, then open a new terminal:

```powershell
[Environment]::SetEnvironmentVariable('Path', [Environment]::GetEnvironmentVariable('Path', 'User') + ";$Dir", 'User')
```

### Check the installation

Check it, which also prints the version of the specification the binary
implements:

```sh
trlctl --version
```

The [compatibility matrix](/reference/compatibility/) lists it for every
release.
