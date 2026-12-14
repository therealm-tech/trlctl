---
title: trlctl
description: Scaffold, validate, document and render Git repositories that follow the THEREALM GitOps layout.
---

`trlctl`, the THEREALM Layout Controller, scaffolds, validates, documents and
renders Git repositories that follow the
[THEREALM GitOps layout specification](https://github.com/therealm-tech/layout-spec/blob/main/SPEC.md),
which says where the files describing deployments to Kubernetes clusters live.
It implements the specification's core and its Argo CD binding.

## Commands

- [`trlctl init`](/guides/init/) creates a layout's skeleton, with a
  cluster's `cluster.yaml`;
- [`trlctl validate`](/guides/validate/) checks a layout against every rule
  of the specification that can be checked on files, and warns about what
  Argo CD would fail on;
- [`trlctl render`](/guides/render/) writes the Kubernetes objects every
  instance deploys, one file per object, rendered by the `helm`, `kustomize`
  and `jsonnet` Argo CD runs, so a pull request can be diffed, scanned and
  inventoried before it reaches a cluster;
- [`trlctl sbom`](/guides/sbom/) writes a CycloneDX inventory per cluster
  from those objects: every instance with its chart, the container images its
  workloads run and those its `app.yaml` declares, and the dependencies
  between instances;
- [`trlctl docs export`](/guides/docs-export/) prints the resolved layout as
  JSON, for documentation templates: every instance with its effective
  configuration, where each value comes from, the plain manifests it deploys,
  its dependencies, and the documentation files of every level;
- [`trlctl docs render`](/guides/docs-render/) turns it into a documentation
  site: Markdown to browse on GitHub, pages for Starlight, or your own
  [templates](/reference/templates/);
- [`trlctl docs site`](/guides/docs-site/) creates a Starlight site that
  renders the layout's pages on every run, and upgrades it to a new release
  with `--upgrade`; [`trlctl docs serve`](/guides/docs-site/#run-it) serves
  it, rendering the layout again on every change.

The [example layout](/example/) is the specification's worked example,
rendered by `trlctl docs render`.

## What it does not do

It works on local checkouts and does not talk to Argo CD or a cluster. Every
command but `render` and `sbom` works offline; they fetch the charts and Git
sources the layout names, with the credentials Helm and Git already hold.

## Start here

[Install trlctl](/guides/installation/), then
[initialise](/guides/init/) or [validate](/guides/validate/) a layout. Every
flag and environment variable is in the
[configuration reference](/reference/configuration/).

The design and the reasoning behind it are in
[ARCHITECTURE.md](https://github.com/therealm-tech/trlctl/blob/main/ARCHITECTURE.md),
and how to contribute in
[CONTRIBUTING.md](https://github.com/therealm-tech/trlctl/blob/main/CONTRIBUTING.md).
For a language model, [`/llms.txt`](https://trlctl.therealm.tech/llms.txt)
describes the latest release.
