---
title: Render the manifests
description: Write the Kubernetes objects each instance deploys with trlctl render.
sidebar:
  order: 4
---

`trlctl render` writes, for every instance of a layout, the Kubernetes objects
it deploys: its source rendered by its type, the extra manifests of its app
unless it sets `extraManifests` to `false`, built with `kustomize build` when
a `kustomization.yaml` sits directly in `extra-manifests/`, and the plain
manifests of its
`manifests/`. A pull request can then show what it changes in each cluster,
and a scanner or an inventory reads the objects deployed rather than their
templates.

## Run it

Render a repository holding both roles into `manifests/`:

```sh
trlctl render --out manifests
```

It takes the same `--catalog` and `--platform` as
[`validate`](/guides/validate/), and renders nothing when the layout has a
violation: it lists the violations on stderr and exits with `1`. It prints
every file it writes, and refuses a directory that is not empty unless
`--clean` is set.

Show what a branch changes, from a checkout of each revision:

```sh
trlctl render --platform ../gitops-main --catalog ../gitops-main --out /tmp/before
trlctl render --out /tmp/after
diff -r /tmp/before /tmp/after
```

## What it writes

Each instance gets a directory, `<cluster>/<env>/<app>/<instance>/`, holding
one file per object:

```text
prod-eu-1/prod/whoami/default/Deployment.apps_whoami.yaml
prod-eu-1/prod/whoami/default/HorizontalPodAutoscaler.autoscaling_whoami.yaml
mgmt-1/prod/argocd/default/ConfigMap_argocd_argocd-cm.yaml
mgmt-1/prod/argocd/default/ClusterRole.rbac.authorization.k8s.io_argocd-server.yaml
```

A file is named `<kind>[.<group>]_[<namespace>_]<name>.yaml`, with any
character outside letters, digits, `.` and `-` written `%XX`; past 255
bytes, it is cut and ends with a digest. Its keys are
sorted and its comments dropped, so the same layout rendered twice gives the
same bytes. An object keeps the namespace it carries; one that carries none
deploys into the instance's `namespace`, which `render` does not write into
it.

An instance that declares one object twice, in its source, the extra
manifests of its app or its `manifests/`, fails, as the specification forbids
it: an object without a namespace counts as one in the instance's. Unlike
`validate`, `render` sees the objects a chart, a Kustomization or a Jsonnet
file declares, a Kustomize `extra-manifests/` included, under the names
Kustomize gives them.

## How each source renders

| Source | Rendered with |
| --- | --- |
| A Helm chart, held by the repo catalogue or named by `chart` | `helm template`, with the `values.yaml` of the levels in order and the CRDs |
| Kustomize | `kustomize build` |
| Jsonnet | `jsonnet` on each `*.jsonnet` file of the directory, with `lib/` for `apps/<app>/jsonnet`, plus the `.yaml` files beside them |
| Plain manifests | The `.yaml` files directly in the directory |

The binaries are those on the `PATH`; install the versions your Argo CD runs.
A chart of the repo catalogue that lists dependencies gets them
through `helm dependency build`, on a copy outside the checkout.

What Argo CD decides that the layout does not comes from the Argo CD
binding: the Helm release name is the one its
[reference chart](https://github.com/therealm-tech/layout-spec/tree/main/charts/therealm-layout-argocd) gives by default, the app's name, shortened past 53
characters as the specification says, and the Helm namespace is the
instance's, `default` without one. Helm does not see the cluster: set
`--kube-version` and `--api-versions` to what it runs, and expect `lookup` to
return nothing.

## Fetching and credentials

A chart named by `chart` is pulled with `helm pull`, and a source with `path`
and `url` fetched with `git`, into the cache, `$XDG_CACHE_HOME/trlctl` or
`~/.cache/trlctl` unless `--cache-dir` says otherwise. A chart version is
pulled once; a Git revision is fetched on every run, unless it is a full
commit the cache holds, which renders without a network. Kustomize fetches
its remote bases itself, on every run. The cache may not sit inside `--out`,
which `--clean` empties, nor where the layout reads files.

`trlctl` reads no credential: Helm and Git authenticate as they do on their
own, with `helm registry login`, Helm's repository configuration, Git's
credential helpers or SSH agent, and Git's `url.<base>.insteadOf` to read a
repository from a mirror.

A chart repository listed by `helm repo add` is pulled through that entry,
which carries its credentials and TLS settings: `trlctl` matches the app's
`url` against `helm repo list`, trailing slash aside, and refreshes the entry's
index with `helm repo update <name>` once per run before pulling from it. A
repository with no entry is pulled anonymously. To render from a protected
repository, register it once:

```sh
helm repo add private https://charts.example.com/helm --username me --password-stdin
```
