# 0001. Render instances with the deploying system's binaries, fetching their sources

- **Status**: accepted
- **Date**: 2026-11-30

## Context

trlctl reads two local checkouts and nothing else: `init`, `validate` and the
`docs` commands are offline, deterministic, need no credentials and depend on
`git` alone, for two optional read-only queries. What an instance deploys
(layout specification §10.4) is therefore only known once Argo CD has
rendered it, on the cluster side. A pull request cannot show what it changes
in a cluster, a configuration scanner such as `trivy config` sees templates
rather than the objects deployed, and nothing downstream, an SBOM or a policy
check, has those objects to read.

Rendering an instance needs what the deploying system has: Helm, Kustomize
and Jsonnet, the charts of Helm and OCI repositories, and the Git
repositories a source with `url` names. None of those renderers exists as a
Rust library that behaves as the original does.

## Decision

We add `trlctl render`, which writes the objects every instance deploys. It
runs the `helm`, `kustomize`, `jsonnet` and `git` binaries found on the
`PATH` as subprocesses, the ones the deploying system runs, and never embeds
them. It fetches the charts and Git sources that a source names, by `url` and
`revision`, into a local cache, through those same binaries: credentials stay
in their own configuration (`helm registry login`, Helm's repository
configuration, Git's credential helpers), and trlctl never reads a secret.

`render` is the only command that reaches the network; `validate` and `docs`
stay offline.

## Consequences

- An instance's objects are known before the merge, rendered as Argo CD's
  own binaries would render them, so they can be diffed, scanned and
  inventoried.
- trlctl gains external components: four binaries whose versions the user
  installs and whose output it depends on, the network, the registries and
  forges it fetches from, and a cache directory it writes to outside the
  checkouts.
- `render` is neither offline nor fully deterministic over time: a branch
  revision fetched on another day, a Kustomize remote base or a chart
  published again under the same version can change its output. It is
  deterministic for a given state of its inputs.
- What Argo CD decides that the layout does not, the Helm release name and
  the cluster's capabilities, has to be reproduced: the names come from the
  Argo CD binding, the capabilities from flags, since trlctl does not talk to
  a cluster.
- The tests of `render` need the binaries, and the test of the worked example
  needs the network to fetch its OCI chart and its Kustomize remote base.

## Alternatives considered

- **Embedding the renderers**: Helm and Kustomize are Go libraries with no
  Rust equivalent, and a Rust Jsonnet implementation differs from go-jsonnet,
  which Argo CD embeds; the output would drift from what is deployed.
- **Asking Argo CD to render (`argocd app manifests`, the repo server)**:
  needs a running Argo CD, credentials to it and an existing Application,
  none of which a pull request has.
- **Rendering only the sources the checkouts hold**: keeps trlctl offline, but
  leaves out every chart of a Helm or OCI repository and every Git source,
  which is most of what a platform deploys.
