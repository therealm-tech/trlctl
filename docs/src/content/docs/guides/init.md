---
title: Initialise a layout
description: Create a layout's skeleton and a cluster's cluster.yaml with trlctl init.
sidebar:
  order: 2
---

`trlctl init` writes the skeleton of a layout: the repo catalogue's `apps/`,
the repo platform's `envs/` and `clusters/`, and a cluster's `cluster.yaml`
naming the repositories both are read from.

## One repository

Initialise a layout in the current Git repository, for the cluster
`prod-eu-1`:

```sh
trlctl init --cluster prod-eu-1
```

The repository URL comes from the `origin` remote, converted to `https://`
(`git@github.com:org/gitops.git` becomes `https://github.com/org/gitops.git`),
and is prompted for without one. An existing `cluster.yaml` is never
overwritten without `--force`.

## Separate repositories

When the repo catalogue and the repo platform live in separate repositories,
initialise each one on its own. With `--platform-only`, `origin` gives the
platform URL only: the catalogue URL comes from `--catalog-url` or the prompt.

```sh
trlctl init --catalog-only
```

```sh
trlctl init --platform-only --cluster prod-eu-1 --catalog-url https://github.com/org/catalogue.git
```

## Without a terminal

A value `init` would prompt for is required when stdin is not a terminal, as
in a script or CI: pass its flag or its environment variable. The
[configuration reference](/reference/configuration/#init) lists them with
their defaults.
