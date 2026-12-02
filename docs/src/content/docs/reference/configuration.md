---
title: Configuration
description: Every flag and environment variable of trlctl, and its exit statuses.
sidebar:
  order: 1
---

Every option is also read from an environment variable; a command-line flag
takes precedence over the variable. A boolean variable takes `true` or
`false`, as well as `yes`/`no`, `on`/`off` and `1`/`0`.

## Every command

| Variable | Flag | Default | Description |
| --- | --- | --- | --- |
| `TRLCTL_LOG_FILTER` | `--log-filter` | `warn` | Filter of the diagnostics on stderr, e.g. `trlctl=debug` |
| `TRLCTL_LOG_FORMAT` | `--log-format` | `text` | Format of the diagnostics: `text` or `json` |

## `init`

| Variable | Flag | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `TRLCTL_DIR` | `--dir` | no | `.` | Directory to initialise |
| `TRLCTL_CLUSTER` | `--cluster` | when stdin is not a terminal, except with `--catalog-only` | prompted | Name of the cluster to create |
| `TRLCTL_CATALOG_URL` | `--catalog-url` | no | `origin` remote, else prompted; with `--platform-only`, prompted | URL of the repository holding the repo catalogue |
| `TRLCTL_PLATFORM_URL` | `--platform-url` | no | the catalogue URL; with `--platform-only`, `origin` remote, else prompted | URL of the repository holding the repo platform |
| `TRLCTL_REVISION` | `--revision` | no | `main` | Revision both repositories are read at |
| `TRLCTL_CATALOG_ONLY` | `--catalog-only` | no | `false` | Create the repo catalogue only (`apps/`) |
| `TRLCTL_PLATFORM_ONLY` | `--platform-only` | no | `false` | Create the repo platform only (`envs/`, `clusters/`) |
| `TRLCTL_FORCE` | `--force` | no | `false` | Overwrite an existing `cluster.yaml` |

A *prompted* value is asked for when stdin is a terminal; otherwise, without
its flag or variable, `trlctl init` fails.

## `validate`, `render`, `sbom`, `docs export` and `docs render`

| Variable | Flag | Default | Description |
| --- | --- | --- | --- |
| `TRLCTL_CATALOG` | `--catalog` | `.` | Layout root of the repo catalogue, the directory holding `apps/` |
| `TRLCTL_PLATFORM` | `--platform` | `.` | Layout root of the repo platform, the directory holding `envs/` and `clusters/`; the `docs` commands take several, the flag repeated or the roots separated by `,` |

## `validate`

| Variable | Flag | Default | Description |
| --- | --- | --- | --- |
| `TRLCTL_OUTPUT` | `--output` | `human` | Format of the findings: `human` or `json` |

## `render`

| Variable | Flag | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `TRLCTL_RENDER_OUT` | `--out` | yes | — | Directory to write into, as `<cluster>/<env>/<app>/<instance>/`; must be empty unless `--clean` is set |
| `TRLCTL_RENDER_CLEAN` | `--clean` | no | `false` | Empty the output directory before writing into it |

## `render` and `sbom`

| Variable | Flag | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `TRLCTL_CACHE_DIR` | `--cache-dir` | no | `$XDG_CACHE_HOME/trlctl`, else `~/.cache/trlctl` | Directory the charts and Git sources fetched are kept in between runs |
| `TRLCTL_KUBE_VERSION` | `--kube-version` | no | Helm's | Kubernetes version Helm charts are rendered for, e.g. `1.34.0` |
| `TRLCTL_API_VERSIONS` | `--api-versions` | no | Helm's | API versions Helm charts see as available besides Helm's, comma-separated, e.g. `monitoring.coreos.com/v1` |

## `sbom`

| Variable | Flag | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `TRLCTL_SBOM_CLUSTER` | `<CLUSTER>` | no | every cluster | Cluster to inventory alone, writing only its `<cluster>.cdx.json` |
| `TRLCTL_SBOM_OUT` | `--out` | yes | — | Directory to write `<cluster>.cdx.json` into; must be empty unless `--clean` is set, or with a cluster, must not hold its file |
| `TRLCTL_SBOM_CLEAN` | `--clean` | no | `false` | Empty the output directory before writing into it; with a cluster, replace its file only |

## `docs export`, `docs render` and `docs serve`

| Variable | Flag | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `TRLCTL_DOCS_SBOM` | `--sbom` | no | — | Directory of the inventory `trlctl sbom` wrote, to show what each instance runs; a cluster's document must hold all its instances and no other, and a cluster without one shows no inventory |

## `docs render`

| Variable | Flag | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `TRLCTL_DOCS_OUT` | `--out` | yes | — | Directory to render into; must be empty unless `--clean` is set |
| `TRLCTL_DOCS_PRESET` | `--preset` | no | `markdown` | Builtin templates to render with: `markdown` or `starlight` |
| `TRLCTL_DOCS_TEMPLATES` | `--templates` | no | — | Directory of your own [templates](/reference/templates/), in place of a preset |
| `TRLCTL_DOCS_LINK_STYLE` | `--link-style` | no | the preset's; `files` with `--templates` | How links between pages are written: `files` or `routes` |
| `TRLCTL_DOCS_ROUTE_BASE` | `--route-base` | no | — | Route the output directory is served at, e.g. `/layout/`; makes `routes` links root-absolute |
| `TRLCTL_DOCS_CLEAN` | `--clean` | no | `false` | Empty the output directory before rendering into it |
| `TRLCTL_DOCS_WATCH` | `--watch` | no | `false` | Render again on every change to the layout or the templates, until Ctrl-C |
| `TRLCTL_DOCS_SOURCE_URL` | `--source-url` | no | derived from GitHub, GitLab, Gitea or Forgejo | URL of a repository file, with `{path}` for its path, for links to files that are not documentation |
| `TRLCTL_DOCS_SITE` | `--site` | no | — | Site `docs site` created, to render its pages as its `trlctl-site.json` says; replaces `--out`, the template and link options, and the layout roots |

## `docs site`

| Variable | Flag | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `TRLCTL_DOCS_SITE_DIR` | `<DIR>` | yes | — | Directory to create the site in, empty or missing; with `--upgrade`, the site to upgrade |
| `TRLCTL_DOCS_SITE_UPGRADE` | `--upgrade` | no | `false` | Rewrite the files trlctl owns in the site, leaving the site's own as they are; takes none of the options below, nor the layout roots |
| `TRLCTL_DOCS_SITE_TITLE` | `--title` | no | `GitOps layout` | Title of the site |
| `TRLCTL_DOCS_SITE_URL` | `--site` | no | — | Public URL the site is served at |
| `TRLCTL_DOCS_SITE_BASE` | `--base` | no | — | Path the site is served under when not `/` |
| `TRLCTL_DOCS_SITE_SOURCE_URL` | `--source-url` | no | — | URL of a repository file, with `{path}` for its path, recorded as the site's `sourceUrl` |

## `docs serve`

| Variable | Flag | Required | Default | Description |
| --- | --- | --- | --- | --- |
| `TRLCTL_DOCS_SERVE_DIR` | `<DIR>` | no | `.` | Site `docs site` created, with its dependencies installed |
| `TRLCTL_DOCS_SERVE_ASTRO_ARGS` | after `--` | no | — | Arguments for `astro dev`, separated by spaces |

## Exit status

| Status | Meaning |
| --- | --- |
| `0` | Success; for `validate`, the layout follows the specification, warnings or not |
| `1` | `validate`, `render`, `sbom`, `docs export` or `docs render` found at least one violation |
| `2` | Usage error, unreadable file or directory, `init` refused to write, or `render` or `sbom` could not fetch or render a source |
