# Contributing

Bug reports and feature requests go to the
[issue tracker](https://github.com/therealm-tech/trlctl/issues), pull requests
to [therealm-tech/trlctl](https://github.com/therealm-tech/trlctl); a
vulnerability goes through [SECURITY.md](SECURITY.md) instead, never a public
issue. The short version: install the tools with mise, keep the tests and
`task lint` green, and update the docs in the same change.
[ARCHITECTURE.md](ARCHITECTURE.md) explains how the code fits together and
why.

## Development setup

Install [mise](https://mise.jdx.dev/installing-mise.html), which installs
every other tool at the version pinned in [`mise.toml`](mise.toml): the Rust
toolchain, Node.js for the documentation site, pre-commit, Task, Trivy,
cargo-llvm-cov, zizmor, ShellCheck, Helm, Kustomize and go-jsonnet, which `trlctl render` and its
tests run, and what the hooks and the release script call.
You also need **Git**, used by `trlctl init`, `trlctl render` and the tests.

Then, from a fresh clone:

```sh
mise trust
```

```sh
mise install
```

```sh
task setup
```

`task setup` installs the documentation site's dependencies and the git
hooks. Check the setup with:

```sh
task test
```

A green run means the setup works. `task --list` shows the other tasks; the
[documentation](https://trlctl.therealm.tech) covers running `trlctl` itself.

## Running the tests

The Rust suite, its unit and integration tests:

```sh
task test
```

A single test, with the arguments after `--` passed to `cargo test`:

```sh
task test -- --test validate rejects_a_revision_without_url
```

`task test` runs `cargo test` only. The JavaScript tests have tasks of their
own, which CI runs as well:
`task docs:test` for the [documentation site](#writing-the-documentation) and
`task site:test` for [the site `docs site` creates](#the-site-docs-site-creates).

- **Unit tests** live next to the code they cover, in `src/`, and need nothing
  but the toolchain: none runs Helm, Kustomize, go-jsonnet or Git, and those
  of the chart cache, in [`src/render/cache.rs`](src/render/cache.rs), use a
  mock of them.
- **Integration tests**, in `tests/*.rs` with their shared helpers in
  [`tests/common/`](tests/common/), run the `trlctl` binary in temporary
  directories. Many use a copy of
  [`tests/fixtures/example/`](tests/fixtures/example/), the worked example of
  the specification: the unchanged copy must validate with no finding, and
  each `validate` test changes one file and asserts the finding it causes,
  with its section. The others write the small layout or the temporary Git
  repository they need. They call the Helm, Kustomize and go-jsonnet that mise
  installs, and Git; a Git source is served from a local repository through
  Git's `url.<base>.insteadOf`. Each SBOM is checked against the CycloneDX 1.6
  JSON Schema vendored in [`tests/fixtures/cyclonedx/`](tests/fixtures/cyclonedx/),
  under its Apache 2.0 licence. `tests/release.rs` runs
  [`scripts/release.sh`](scripts/release.sh) with Bash on a temporary
  repository holding a copy of the
  [compatibility matrix](docs/src/content/docs/reference/compatibility.md) and
  of `src/lib.rs`, so that the matrix, `SPEC_VERSION` and the script stay
  consistent.
- **The documentation site's tests**, run by `task docs:test`, cover its own
  code under `docs/src/` and need Node.js only.
- **The tests of the site `docs site` creates**, run by `task site:test`, test
  its sidebar and links with Node.js, then build and serve it with npm and
  Bash: they need the npm registry.

No test needs a container runtime or a cluster. Two integration tests need a
network: rendering the fixture in `tests/manifests.rs` and inventorying it in
`tests/sbom.rs` pull the `argo-cd` chart from ghcr.io and the Kustomize
remote base of `katib` from GitHub.

CI runs `task test` on Linux, and on Windows on `main` only, like the macOS
builds. On Windows, `tests/release.rs`, the tests of unreadable files and
directories and those of `docs render --watch` are compiled out
(`#[cfg(unix)]`): the first runs a Bash script, the others need Unix
permissions or signals.

The JSON Schema of `docs export`,
[`schemas/docs-export.schema.json`](schemas/docs-export.schema.json), is
generated from the model's types; a unit test fails when it is out of date.
Regenerate it after changing the model, and raise `SCHEMA_VERSION` in
[`src/docs/model.rs`](src/docs/model.rs) when the change can break a consumer:

```sh
task schema
```

The suite with its line and region coverage, and the
[documentation site's](#writing-the-documentation) and site template's tests
(`tests/site/`) with theirs, which prints the summaries and writes the HTML
report to `target/llvm-cov/html/` and the LCOV reports of the two sites to
`docs/coverage/lcov.info` and `docs/coverage/site-lcov.info`:

```sh
task coverage
```

A new rule comes with a test that breaks it in the fixture; a fix comes with
a test that reproduces the bug, and a change to a preset under
`src/docs/presets/` comes with an assertion on what it renders, in
`tests/render.rs`. When the specification's worked example changes, copy it
into `tests/fixtures/example/` again.

## The site `docs site` creates

`trlctl docs site` writes the Starlight project committed under
[`src/docs/site/`](src/docs/site/), embedded in the binary, next to the
`trlctl-site.json` it generates. A file the site's users have no reason to
edit belongs to trlctl: list it in `OWNED` in
[`src/docs/site.rs`](src/docs/site.rs), so `trlctl docs site --upgrade`
rewrites it.
[`tests/fixtures/site-1.0.1/`](tests/fixtures/site-1.0.1/) is a site 1.0.1
created, with a plugin and a page of its own, that a test upgrades. Renovate bumps
its dependencies with the documentation site's. After changing it, or a
dependency in it, refresh its lockfile and check that the project builds on
the worked example:

```sh
npm --prefix src/docs/site install
task site:test
```

`task site:test` runs the tests of the site's sidebar and links, in
[`tests/site/`](tests/site/), then, through
[`scripts/site-test.sh`](scripts/site-test.sh), creates the site for a copy of
[`tests/fixtures/example/`](tests/fixtures/example/), installs it with
`npm ci` and builds it, link validation included. It then runs
`trlctl docs serve`, edits the layout and waits for the edit to reach the
site, and stops it with `SIGTERM`. The `site-test` job of `quality.yaml` runs
it.

## Writing the documentation

The user documentation is a [Starlight](https://starlight.astro.build) site in
[`docs/`](docs), published to <https://trlctl.therealm.tech>. Pages are
Markdown under [`docs/src/content/docs/`](docs/src/content/docs); a new page
under `guides/` or `reference/` joins the sidebar by itself, placed by the
`sidebar.order` in its frontmatter. Link another page by its absolute path,
`/guides/validate/`: the build prefixes it with the version it is under, and a
relative link or a broken anchor fails the build. Link a repository file by
its `https://github.com/therealm-tech/trlctl/blob/main/…` URL, since the site
is served elsewhere.

The *Example layout* section is not committed: every build renders
[`tests/fixtures/example/`](tests/fixtures/example/) with
`trlctl docs render --preset starlight --route-base /example/`, built with
`cargo run`, into `docs/src/content/docs/example/`. The link validator then
checks every link the preset writes, so a preset change that breaks one fails
the site's build, and `astro-mermaid` draws its dependency graph. The
[templates reference](docs/src/content/docs/reference/templates.mdx)
imports the files of [`examples/templates/inventory/`](examples/templates/inventory/)
rather than copying them.

The site is versioned. The latest release is served at the root, `main` under
`/next/`, and each older minor release, at its last patch, under `/vX.Y/`;
before the first release that holds the site, `main` takes the root. Every
version is built from the current site (configuration, theme, components)
around the pages of its tag, so a fix to the site
reaches every version while the pages of a release stay as they were released.
A release's example layout is rendered by the trlctl of its tag, built from
the tag's sources, from the tag's fixture; `/next/` renders the working tree's.
A change to the pages, the presets or the fixture therefore shows under
`/next/` until the next release.

Preview it with live reload on <http://localhost:4321/>:

```sh
npm --prefix docs run dev
```

Build a single version, the working tree at the root, which also fails on a
broken internal link or anchor:

```sh
npm --prefix docs run build
```

Build every version as CI does, from the release tags you have fetched:

```sh
git fetch --tags
```

```sh
task docs
```

Run the site's own tests, for the version planning, the link rewriting and
the rendering of the example:

```sh
task docs:test
```

## Pre-commit hooks

The hooks in [`.pre-commit-config.yaml`](.pre-commit-config.yaml) must pass
before a change is pushed:

```sh
task lint
```

```sh
pre-commit run cargo-clippy --all-files
```

Most hooks fix the file or name the line at fault. Those worth a word:

| Hook | Checks | Fix |
| --- | --- | --- |
| `cargo-clippy` | Clippy with `pedantic`, warnings denied | Edit the code; a lint that must be allowed gets a scoped `#[allow]` with its reason |
| `mise-fmt` | Formatting of [`mise.toml`](mise.toml) | Rewrites the file; re-run |
| `biome` | Formatting and lint of the documentation site's code | `npm --prefix docs exec biome check --write .` |
| `biome-site-template` | Formatting and lint of the site template embedded in the binary (`src/docs/site/`) and of its tests (`tests/site/`), with the documentation site's configuration | `npm --prefix docs exec -- biome check --write --config-path=docs src/docs/site tests/site` |
| `astro-check` | Types of the site's code and the frontmatter of its pages | Edit the file it names |
| `zizmor` | Security of the workflows, offline audits | Edit the workflow |
| `renovate-config-validator` | [`renovate.json`](renovate.json), migrated keys included | `npx --package renovate renovate-config-validator --strict --migrate` |
| `no-co-authors` (commit-msg) | No `Co-Authored-By:` or `Generated with` line; `task lint` skips it | Rewrite the message |

A red hook is a real finding: `--no-verify` and `SKIP=` are not the fix. If a
rule is wrong for this repository, change its configuration in the same pull
request and say why. CI runs the same hooks.

## Continuous integration

| Workflow | Purpose | Reproduce locally |
| --- | --- | --- |
| [`quality`](.github/workflows/quality.yaml) | Quality gate: the pre-commit hooks, the tests on Linux, and on Windows on `main` only, the crate as crates.io receives it, the documentation site's tests and those of the site `docs site` creates | `task lint`, `task test`, `task package`, `task docs:test`, `task site:test` |
| [`coverage`](.github/workflows/coverage.yaml) | Test coverage report: the summary on the run's page, the HTML report as its `coverage-html` artifact | `task coverage` |
| [`security`](.github/workflows/security.yaml) | `trivy fs` on the lockfiles: fails on fixable `HIGH`/`CRITICAL` vulnerabilities, reports every finding to code scanning | `trivy fs --severity HIGH,CRITICAL --ignore-unfixed .` |
| [`build`](.github/workflows/build.yaml) | The six release archives on native runners, `.tar.gz` for macOS and Linux, `.zip` for Windows, and the Homebrew formula from the four macOS and Linux ones, checked with `brew style`; a pull request builds the `x86_64-unknown-linux-musl` archive only and skips the formula | `task build` builds the host's target only; the other targets and `brew style` run in CI |
| [`release`](.github/workflows/release.yaml) | Publishes a release, see [Releasing](#releasing) | none: it publishes |
| [`docs`](.github/workflows/docs.yaml) | Builds every version of the documentation site, with its link validation; deploys it to GitHub Pages from `main` | `task docs` |
| [`scorecard`](.github/workflows/scorecard.yaml) | Grades the repository's supply-chain practices with OpenSSF Scorecard, publishes the score behind the README badge and reports the findings to code scanning | none: it grades the repository on GitHub |

The jobs of `quality` and `security` are required to merge into `main`, except
`test-windows`, which a pull request skips.
`security` also runs daily, so it can go red on `main` when a new CVE lands
with no change of yours. `build` only runs when the code, the toolchain, the
packaging or the workflow changes, and `docs` when the site, the template
examples it shows, the code and fixture it renders the example with or the
workflow changes, which is why neither is required. None of
these needs a secret; the code-scanning upload uses the workflow's own token
and is skipped on pull requests from forks.

[Renovate](renovate.json) proposes the dependency updates, from the
[`renovate`](.github/workflows/renovate.yaml) workflow. It writes with the
`RENOVATE_TOKEN` secret, a token whose pull requests trigger CI, which
`GITHUB_TOKEN`'s do not. Its pull requests are read and merged by hand.
What it holds back, an update whose lookup failed or one it ignores, is in
its debug log: run the workflow by hand with `dryRun` ticked and `logLevel`
set to `debug`, and read the log of its `run Renovate` step.

## Submitting a change

- Commit subjects follow the style of `git log --oneline`: lowercase,
  imperative and short, with an `area:` prefix when it sharpens the scope.
  Explain the *why* in the body when the diff doesn't.
- A pull request needs green CI, and the README, the
  [documentation site](#writing-the-documentation), ARCHITECTURE.md or this
  file updated when it changes what they describe. Label it with one of the
  categories of [`.github/release.yaml`](.github/release.yaml) so it lands in
  the right section of the release notes.

## Releasing

[`scripts/release.sh`](scripts/release.sh), run through `task release`, is the
only supported way to cut a release. From a clean `main`, up to date with
`origin`:

```sh
task release -- app --minor
```

The first argument names the artefact, `app`; this repository has no chart.
Then comes either `--major`, `--minor` or `--patch`, which bump the version of
`Cargo.toml` and reset the lower components, or an explicit version such as
`0.3.0-rc.1`. A pre-release is always cut with an explicit version, and the
bump flags refuse to start from one.

The script sets the version, adds the release to the
[compatibility matrix](docs/src/content/docs/reference/compatibility.md) with the `SPEC_VERSION` of
[`src/lib.rs`](src/lib.rs), commits and tags, then asks before pushing;
`--dry-run` prints what it would do, the row included, and changes nothing. What
it checks first is in the script. The rows of the matrix are the script's to
add; a pre-release gets none.

Pushing the tag starts the [`release`](.github/workflows/release.yaml)
workflow, which publishes the GitHub release, the Homebrew formula to
[`therealm-tech/homebrew-tap`](https://github.com/therealm-tech/homebrew-tap)
and the crate on crates.io. What the release carries is listed in the
[installation guide](docs/src/content/docs/guides/installation.md); how each
job does it is in the workflow. Once the GitHub release exists, it rebuilds
the documentation site from `main`, whose root then serves the new release.

A pre-release version, such as `0.3.0-rc.1`, goes to crates.io only: it gets
no GitHub release and no Homebrew formula.

### Credentials

The workflow holds no long-lived token. Its publishing jobs:

- **GitHub release** uses the workflow's own `GITHUB_TOKEN`, with
  `contents: write`, and its OIDC token to sign the attestation.
- **Homebrew formula** mints a one-hour installation token of the release
  GitHub App, which is installed on `therealm-tech/homebrew-tap` only, with
  *Contents: read and write*. The token is restricted to that repository and
  to `contents: write`, and the formula commits are authored by the App's bot.
  The App's client ID is the Actions variable `RELEASE_APP_CLIENT_ID`; its
  private key is the Actions secret `RELEASE_APP_PRIVATE_KEY`.
- **crates.io** exchanges the workflow's OIDC token for a 30-minute crates.io
  token through
  [trusted publishing](https://crates.io/docs/trusted-publishing). The trusted
  publisher on crates.io is the repository `therealm-tech/trlctl`, the
  workflow `release.yaml` and the environment `release`.

Both publishing jobs run in the `release` GitHub environment, whose deployment
rule (*Settings → Environments → release*) accepts the tags matching `v*`
only.

### The Homebrew formula

The formula is rendered from
[`packaging/homebrew/trlctl.rb.in`](packaging/homebrew/trlctl.rb.in) by
[`scripts/homebrew-formula.sh`](scripts/homebrew-formula.sh), which reads the
checksum of each archive from a directory of `.sha256` files:

```sh
scripts/homebrew-formula.sh 0.2.0 dist
```

The `build` workflow renders it and runs `brew style` on it on every push to
`main` that changes what the workflow builds from, the template and the
script included, and at every release, which calls it; it uploads the result
as the `homebrew-formula` artifact of the run. A pull request skips this job;
a manual run of the workflow on its branch does not.
