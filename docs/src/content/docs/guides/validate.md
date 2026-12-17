---
title: Validate a layout
description: Check a layout against the THEREALM GitOps layout specification with trlctl validate.
sidebar:
  order: 3
---

`trlctl validate` checks a layout against every rule of the
[specification](https://github.com/therealm-tech/layout-spec/blob/main/SPEC.md)
that can be checked on files, and warns about what Argo CD would fail on.

## Run it

Validate a repository holding both roles:

```sh
trlctl validate
```

Validate a repo catalogue and a repo platform checked out side by side, with
JSON output for CI:

```sh
trlctl validate --catalog ../catalogue --platform . --output json
```

It exits with `1` when it finds a violation, so it fails a pull-request
pipeline on its own; see the [exit statuses](/reference/configuration/#exit-status).

## Findings

Each finding names the file at fault, relative to its layout root, and the
section of the specification it breaks. A warning is marked as such, and names
a section only when it relates to one:

```text
clusters/nonprod-1/envs/dev/apps/whoami/default/app.yaml: §8.2: effective configuration: `revision` must not be set when `url` is not set
clusters/nonprod-1/envs/dev/apps/whoami/default/app.yaml: warning: `apps/whoami/charts/whoami` does not exist in the repo catalogue: Argo CD will fail to render this source
```

In JSON, each finding carries `file`, `severity` (`error` or `warning`),
`message`, and `section` when it has one.

## Plain manifests

The extra manifests of an app, under `apps/<app>/extra-manifests/`, are plain
manifests, unless a `kustomization.yaml` directly in that directory makes it
Kustomize. Plain extra manifests and the plain manifests of an instance's
`manifests/` must hold no kustomization file and declare no resource twice:
neither one that the other declares, for an instance that deploys both, nor
one that the source declares. `validate` renders no chart, Kustomization or
Jsonnet, so of the source it compares only the `.yaml` files directly in a
catalogue `manifests/` or `jsonnet/`. A `.yml` file in either directory gets
a warning: only `.yaml` files are deployed.

A Kustomize `extra-manifests/` holds no `kustomization.yml` or
`Kustomization` beside its `kustomization.yaml`. That kustomization, and
every one it reaches through its resources, components, generators,
transformers and validators, must:

- reference only files and directories that exist under
  `apps/<app>/extra-manifests/`, and no remote resource;
- set neither `namespace` nor a `NamespaceTransformer`: a resource may carry
  its own namespace, in its manifest or through a generator's `namespace`;
- build with the default options of `kustomize build`: no `helmCharts`, and
  no plugin other than a built-in one, `apiVersion: builtin`.

`validate` does not run `kustomize build`, so it compares none of the
resources a Kustomize `extra-manifests/` renders:
[`render`](/guides/render/) does.

## Argo CD settings

The Argo CD settings of an instance, `project`, `syncOptions`,
`managedNamespaceMetadata` and `ignoreDifferences`, live in `argocd.yaml`
files. `validate` warns about one of those keys in an `app.yaml`, where
nothing reads it.

What `validate` reads, how it builds each instance's effective
configuration, and which checks depend on Git are described in
[ARCHITECTURE.md](https://github.com/therealm-tech/trlctl/blob/main/ARCHITECTURE.md#validate).
