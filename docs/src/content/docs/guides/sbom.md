---
title: Inventory the images
description: List the charts and container images each cluster deploys, as CycloneDX, with trlctl sbom.
sidebar:
  order: 5
---

`trlctl sbom` writes, for every cluster of a layout, a
[CycloneDX 1.6](https://cyclonedx.org/docs/1.6/json/) JSON document listing
what each instance deploys: its chart, and the container images its
workloads run. "Where does this vulnerable image run?" is then a search
through a few files rather than through every Application on every cluster.

## Run it

Inventory a repository holding both roles into `sbom/`:

```sh
trlctl sbom --out sbom
```

It renders the layout as [`trlctl render`](/guides/render/) does, with the
same `--catalog`, `--platform`, `--cache-dir`, `--kube-version` and
`--api-versions`, the same binaries and the same credentials, and writes
`<cluster>.cdx.json` for each cluster instead of the objects. It inventories
nothing when the layout has a violation: it lists the violations on stderr
and exits with `1`. It prints every file it writes, and refuses a directory
that is not empty unless `--clean` is set.

Name a cluster to inventory it alone:

```sh
trlctl sbom prod-eu-1 --out sbom
```

It renders that cluster's instances only, and writes only its
`prod-eu-1.cdx.json`: the other files of `sbom/` stay, so one job per
cluster, each with the credentials its cluster's charts and images need,
fills the same directory. It refuses a cluster the layout has not, and a
`prod-eu-1.cdx.json` already there unless `--clean` is set, which then
replaces that file alone.

Find the instances running an image, here with `jq`:

```sh
jq -r '.components[] | select(any(.components[]?; .name == "docker.io/library/mysql"))
  | ."bom-ref"' sbom/*.cdx.json
```

The same layout inventoried twice gives the same bytes: the documents carry
no timestamp and no serial number, so a pull request shows the images it
changes with `diff`.

[`trlctl docs render --sbom sbom`](/guides/docs-render/#the-sbom) shows the
inventory on each instance's page.

## What a document holds

The document of a cluster describes the cluster, its `metadata.component`,
and holds one component per instance:

- its `bom-ref` is the instance's id, `<cluster>/<env>/<app>/<instance>`, its
  `group` the env and its `name` `<app>/<instance>`;
- its properties are its `trlctl:namespace` and its source:
  `trlctl:source:type`, `trlctl:source:path` and `trlctl:source:revision`;
- a source that is no chart gives the component a `vcs` reference to the
  repository holding it.

Inside it, its own components:

- **its chart**, `<id>#chart`, when its source is a Helm chart: the name and
  version, and a `distribution` reference to the chart repository or OCI
  registry it is pulled from, or a `vcs` reference to the repo catalogue that
  holds it;
- **an image per distinct reference** of the `containers`, `initContainers`
  and `ephemeralContainers` of its Pods, Deployments, StatefulSets,
  DaemonSets, ReplicaSets, Jobs and CronJobs, `<id>#<reference>`, typed
  `container`, with a `trlctl:workload` property per workload running it, as
  `<kind>/<name>`;
- **the charts and images it declares** in `sbom` (see below): a chart as
  `<id>#chart:<name>`, with a `distribution` reference, an image as any
  other, each with a `trlctl:declared` property naming the `app.yaml` that
  sets its version. An image both declared and run by a workload is one
  component, with both properties.

An image is named as the container runtime pulls it: `nginx` is
`docker.io/library/nginx`, at version `latest`. Its version is its tag, else
its digest. An image given by digest also gets the digest as a hash and a
`pkg:oci` package URL; one given by tag only has neither, since what a tag
points at is up to the registry when the image is pulled.

The document's `dependencies` hold the instances' `dependencies` (layout
specification §8.5): one entry per instance, listing the instances it depends
on.

## Declare what it cannot see

An operator often runs images that no manifest names: Katib starts the
suggestion images its KatibConfig lists, an operator installs a chart of its
own. Declare them in the `sbom` of the app's `app.yaml` (layout specification
§8.6), keyed by name:

```yaml
app:
  path: apps/katib/manifests
  sbom:
    images:
      ghcr.io/kubeflow/katib/suggestion-optuna: v0.19.0
      ghcr.io/kubeflow/katib/file-metrics-collector: v0.19.0
    charts:
      cilium:
        url: https://helm.cilium.io
        version: "1.16.1"
```

An image's value is its tag, its digest (`sha256:…`), or both as
`<tag>@<digest>`; a chart's `url` is written as in `app.yaml`'s own `url`.
`sbom` merges across levels like the rest of `app.yaml`: a cluster or an
instance that runs another version sets that one image again, and removes
one with a null, without repeating the others. It changes nothing the
instance deploys.

A part of `sbom` that does not take this form is not read, which
[`trlctl validate`](/guides/validate/) reports as a warning: a version YAML
reads as a number, `1.10`, is the usual one, and is quoted. It also warns
about an entry set at a less specific level than the source: a cluster that
pins another chart version, or another `path`, while the images it declares
still come from the catalogue, may list versions it does not run.

## What it does not see

It is an inventory of what the layout deploys, not of what the images hold:
scan an image with `trivy image` for that. Nor does it list, unless `sbom`
declares them:

- the images named in a custom resource, which an operator pulls once it
  reads it;
- the images a workload pulls at runtime, such as a CI runner's job images.
