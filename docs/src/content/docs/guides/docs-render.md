---
title: Render the documentation
description: Turn a layout into a documentation site with trlctl docs render.
sidebar:
  order: 5
---

`trlctl docs render` turns a layout into documentation pages: Markdown to
browse on GitHub, pages for a Starlight site, or pages of your own templates.

## What it writes

`render` writes one page for the layout, each app, env and cluster, and each
instance, which stacks the `README.md` of its four levels and shows its source,
its effective configuration and where each value is set, and its dependencies.
The pages of the `docs/` directories and the files they reference come along,
their relative links rewritten.

It takes the same `--catalog` and `--platform` as
[`validate`](/guides/validate/), and refuses a layout with a violation like
[`docs export`](/guides/docs-export/). The [example layout](/example/) is
the specification's worked example, rendered with the `starlight` preset.

## Presets

Render the documentation as Markdown to commit and browse on GitHub, which
draws the dependency graph from its Mermaid diagram:

```sh
trlctl docs render --out docs/layout
```

Or as the pages of a [Starlight](https://starlight.astro.build) site, with
their frontmatter and links to its routes. The frontmatter holds each page's
title and, but for the `docs/` documents, a short `sidebar.label`: the name of
the app, env or cluster, the app of an instance, followed by `/<instance>` when
it is not named `default`, and *Overview* for the layout's page. The Mermaid
diagram needs a Mermaid integration in the site, such as
[astro-mermaid](https://github.com/joesaby/astro-mermaid), which
[`docs site`](/guides/docs-site/) sets up. `--route-base` names the route the output directory is
served at, so that links between pages are root-absolute, `/layout/envs/dev/`,
as Starlight's link validator requires, and the site adds its own `base`:

```sh
trlctl docs render --preset starlight --route-base /layout/ --out site/src/content/docs/layout --clean
```

With `--templates <dir>`, your own templates render the pages instead of a
preset; the [templates reference](/reference/templates/) describes what they
receive.

## Link style

Links are written as relative paths to the rendered files by default
(`--link-style files`), which GitHub and most Markdown viewers follow. A site
generator that serves `envs/dev/index.md` at the route `envs/dev/`, such as
Starlight, needs `--link-style routes`: links to pages become relative routes,
in lowercase, with a trailing `/`. The `starlight` preset defaults to it.

With `--route-base`, the route the output directory is served at, they become
root-absolute instead: `--route-base /layout/` links `envs/dev/index.md` as
`/layout/envs/dev/` and the index as `/layout/`, which is what Starlight's
link validator accepts. The route base starts with `/`, and a missing
trailing `/` is added; it needs the `routes` style. Links to images and other
files stay relative to the file in every case, as site generators resolve
them.

## Links to repository files

A `README.md` or a page of `docs/` often links to files of the repository
that are not documentation: `ARCHITECTURE.md`, a `root.yaml`, a manifest.
They have no page in the output, so `render` points them at the repository's
forge, at the revision the clusters read the layout at, or `HEAD` when the
clusters read different revisions:

| Forge | A file | A directory |
| --- | --- | --- |
| GitHub | `https://github.com/<org>/<repo>/blob/<revision>/<path>` | `…/tree/<revision>/<path>` |
| GitLab | `https://<host>/<group>/<repo>/-/blob/<revision>/<path>` | `…/-/tree/<revision>/<path>` |
| Gitea, Forgejo | `https://<host>/<org>/<repo>/src/<revision>/<path>` | the same |

The forge is read from the clusters' `cluster.yaml`, for each role: when every
cluster reads the role from one repository on `github.com`, or on a host whose
name contains `gitlab`, `gitea` or `forgejo`. Any other forge, or clusters that read a role from different
repositories, needs `--source-url`, a URL with `{path}` for the file's path in
the repository:

```sh
trlctl docs render --out docs/layout --source-url 'https://git.example.com/org/gitops/src/branch/main/{path}'
```

A link to `clusters/<cluster>/BOOTSTRAP.md` points at the cluster's page,
which shows it. A link to a file that does not exist stays as it is, so a
site generator's link check reports it.

## The output directory

`render` refuses an output directory that is not empty, which would mix
stale pages with new ones. `--clean` empties it first:

```sh
trlctl docs render --out docs/layout --clean
```

It refuses an output directory that holds a layout root or sits in a
directory the layout reads even with `--clean`, which would delete the layout
or feed the rendered pages back into its documentation.

## Watch

While writing documentation, keep the output current: with `--watch`, `render`
renders again on every change to the layout or to the templates, reports
each render or the violations that stop it on stderr, and runs until Ctrl-C.

```sh
trlctl docs render --preset starlight --route-base /layout/ --out site/src/content/docs/layout --clean --watch
```
