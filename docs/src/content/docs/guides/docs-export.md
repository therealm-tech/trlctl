---
title: Export the layout
description: Print the resolved layout as JSON with trlctl docs export.
sidebar:
  order: 4
---

`trlctl docs export` prints the resolved layout as one JSON document: what a
documentation site, a template or a script needs to know about a layout,
without reimplementing how the specification resolves it.

## Run it

Export the resolved layout of a repository holding both roles:

```sh
trlctl docs export > layout.json
```

It takes the same `--catalog` and `--platform` as
[`validate`](/guides/validate/), and prints nothing when the layout has a
violation: it lists the violations on stderr and exits with `1`.

## The model

The model is keyed by instance id, `<cluster>/<env>/<app>/<instance>`, and
holds:

- each instance's source, effective `app.yaml` and `argocd.yaml`
  configuration, with the level file every value comes from as a JSON Pointer,
  its Helm values files and plain manifests, the instances it depends on and
  those depending on it;
- the documentation files of every place the specification lets one
  document, with the content of each Markdown document, and the other files of
  `docs/` they reference;
- the dependency graph, as nodes and edges;
- `schemaVersion`, raised on every change that could break a consumer, and
  `specVersion`, the version of the specification it follows.

The effective configuration of an instance comes with its provenance, the file
of the level that sets each value:

```json
{
  "effective": {
    "chart": "argo-cd",
    "namespace": "argocd",
    "revision": "10.11.6",
    "url": "ghcr.io/argoproj/argo-helm"
  },
  "provenance": {
    "/chart": "clusters/mgmt-1/envs/prod/apps/argocd/default/app.yaml",
    "/namespace": "clusters/mgmt-1/envs/prod/apps/argocd/default/app.yaml",
    "/revision": "clusters/mgmt-1/envs/prod/apps/argocd/default/app.yaml",
    "/url": "clusters/mgmt-1/envs/prod/apps/argocd/default/app.yaml"
  }
}
```

Repository URLs come without their credentials.

## The JSON Schema

The model is described by a JSON Schema, generated from the types `trlctl`
writes it with:
[`schemas/docs-export.schema.json`](https://github.com/therealm-tech/trlctl/blob/main/schemas/docs-export.schema.json),
the schema of the default branch; the one of a release is in its tag.
Check a consumer against it rather than against one export: a field that is
optional in the schema is missing from an export whose layout does not set
it.
