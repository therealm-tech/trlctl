---
title: Export the layout
description: Print the resolved layout as JSON with trlctl docs export.
sidebar:
  order: 6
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

## Several repo platforms

Each `cluster.yaml` names its own repo platform, so the clusters of one
product may live in several repositories sharing one repo catalogue. Repeat
`--platform`, or separate the layout roots with `,`, to export them as one
layout:

```sh
trlctl docs export --catalog ../catalogue --platform ../platform --platform ../edge > layout.json
```

- The model holds the clusters of every repo platform. Two clusters of the
  same name, in two repo platforms, are an error that names both.
- Envs merge by name: an env lists its instances on every cluster, and the
  documentation of its `envs/<env>/` in each repo platform that has one.
- An instance resolves its env level from the repo platform of its own
  cluster, never from another one.
- `platform.documentation` lists the documentation at the layout root of each
  repo platform, in the order they are given. A repo platform is known by its
  index in that list: a cluster's `repository` and a documentation's
  `repository` give it, and the paths of a documentation are relative to that
  repository's layout root. The `repository` of the catalogue's documentation
  is `null`.

## The model

The model is keyed by instance id, `<cluster>/<env>/<app>/<instance>`, and
holds:

- each instance's source, effective `app.yaml` and `argocd.yaml`
  configuration, with the level file every value comes from as a JSON Pointer,
  its Helm values files and the values they set, merged the same way, the
  extra manifests of its app it deploys and the plain manifests of its
  `manifests/`, with the kind and name of each object they declare, the
  instances it depends on and those depending on it, and its `sbom`: `null`,
  unless `--sbom` gives the directory of an inventory
  [`trlctl sbom`](/guides/sbom/) wrote, whose charts and images it then
  holds, as [`docs render`](/guides/docs-render/#the-sbom) reads it, for
  each cluster `inventoriedClusters` lists, whose `sbom` then holds every
  chart and image of its instances, each once, with the instances running
  it;
- each app's extra manifests, with the kind and name of each object they
  declare, which every instance deploys unless its effective configuration
  sets `extraManifests` to `false`, or, for a Kustomize `extra-manifests/`,
  its `kustomization.yaml` in `extraManifestsKustomization`, since only
  `kustomize build` knows the objects it declares;
- the documentation files of every place the specification lets one
  document, with the content of each Markdown document, and the other files of
  `docs/` they reference;
- the dependency graph, as nodes and edges;
- `schemaVersion`, raised on every change that could break a consumer, and
  `specVersion`, the version of the specification it follows.

The effective configuration of an instance comes with its provenance, the file
of the level that sets each value, and its history, every level file that sets
it, least specific first:

```json
{
  "effective": {
    "namespace": "whoami-dev",
    "path": "apps/whoami/charts/whoami"
  },
  "provenance": {
    "/namespace": "envs/dev/apps/whoami/app.yaml",
    "/path": "apps/whoami/app.yaml"
  },
  "history": {
    "/namespace": [
      { "file": "apps/whoami/app.yaml", "level": "catalogue", "value": "whoami" },
      { "file": "envs/dev/apps/whoami/app.yaml", "level": "env", "value": "whoami-dev" }
    ],
    "/path": [
      { "file": "apps/whoami/app.yaml", "level": "catalogue", "value": "apps/whoami/charts/whoami" }
    ]
  }
}
```

Both are keyed by the JSON Pointer of each leaf: a scalar, a sequence, which
a level replaces whole, or an empty mapping. The last step of a history holds
the effective value, set by the file `provenance` names. A `null` that removes
a value, or a level that discards the less specific ones, starts its history
over: the history only holds the steps since then.

Repository URLs come without their credentials.

## The JSON Schema

The model is described by a JSON Schema, generated from the types `trlctl`
writes it with:
[`schemas/docs-export.schema.json`](https://github.com/therealm-tech/trlctl/blob/main/schemas/docs-export.schema.json),
the schema of the default branch; the one of a release is in its tag.
Check a consumer against it rather than against one export: a field that is
optional in the schema is missing from an export whose layout does not set
it.
