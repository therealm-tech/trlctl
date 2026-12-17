---
title: Render the documentation
description: Turn a layout into a documentation site with trlctl docs render.
sidebar:
  order: 7
---

`trlctl docs render` turns a layout into documentation pages: Markdown to
browse on GitHub, pages for a Starlight site, or pages of your own templates.

## What it writes

The presets write their pages around apps:

- **the layout's page**: the lead of the root `README.md`, links to the
  clusters, their bootstrap, the groups of `docs/` and the repository guide,
  then every app with its chart, type, version and where it runs. A version
  shows when the app has a chart or a revision other than `HEAD`;
- **an app's page**: its `README.md` and documents, then
  - for an app with one instance, the instance itself: its chart, version
    and namespace; its configuration, a table of its files with a column per
    level, in the order the levels apply; its overrides, the keys of
    `app.yaml`, the binding files and the Helm values set at more than one
    level, file by file, each with the value that wins and the ones it
    overrides, a list compared item by item with the one it replaces, and a
    file with more than 8 such keys folded; its plain manifests, those of its
    `manifests/` and the extra manifests of the app it deploys, as the
    objects they declare, by kind, with their name, file and level, the
    `kustomization.yaml` that builds a Kustomize `extra-manifests/`, or the
    file that leaves the extra manifests out; its SBOM, with
    [`--sbom`](#the-sbom); the `README.md` of the levels below the catalogue;
    its dependencies;
  - for an app with several, a table of its instances, their version and the
    files set below the catalogue, then the catalogue level once, and its
    extra manifests with the instances that leave them out;
- **an instance's page**, only for an app with several instances: the same as
  the page of an app with one, under a reminder of its app and its other
  instances;
- **a cluster's page**: its `README.md`, its repositories, bootstrap and
  [SBOM](#the-sbom), then a table of the apps of each env, with what is set
  for this cluster and env;
- **a cluster's SBOM page**, with `--sbom`: every chart and image the
  cluster runs, each once, with the instances running it;
- **an env's page**, only when there are several envs or the env is
  documented: its `README.md`, then its apps on every cluster;
- **a page per document**: each page of the `docs/` directories, each
  cluster's `BOOTSTRAP.md`, and the root `README.md` in full, as the
  repository guide. The files the documents reference come along, and their
  relative links are rewritten.

A link to an instance with no page of its own leads to its app's page, and
so does a link to the `README.md` of one of its level directories; a link to
an env with no page leads to the layout's page.

With `--templates`, the pages are those of the
[templates reference](/reference/templates/#template-files): one per place and
per document, every instance and env included.

It takes the same `--catalog` and `--platform` as
[`docs export`](/guides/docs-export/), `--platform` repeated for the
[clusters of several repo platforms](/guides/docs-export/#several-repo-platforms),
and refuses a layout with a violation like it. Several repo platforms render as
one site: an env's page holds the `README.md` of its `envs/<env>/` in each of
them, and the root `README.md` of each repo platform after the first gets a
guide page of its own, `guide-2`, `guide-3` and so on. Two documentation files
that would land on the same page, such as a `docs/upgrades.md` in two repo
platforms, are an error rather than one overwriting the other. The [example layout](/example/) is
the specification's worked example, rendered with the `starlight` preset.

## The SBOM

With `--sbom`, each instance's page also lists what it runs, from the
inventory [`trlctl sbom`](/guides/sbom/) wrote:

```sh
trlctl sbom --out sbom
trlctl docs render --out docs --sbom sbom
```

Its charts, the source's first, then its images, each with its version, the
workloads running it, and the `app.yaml` that
[declares it](/guides/sbom/#declare-what-it-cannot-see) when one does. An
image given by digest shows the first 12 characters of it. Each cluster also
gets an SBOM page, linked from its own, listing every chart and image it
runs once, with the instances running it: the page to read when a
vulnerability names an image.

`docs render` stays offline: it reads the `<cluster>.cdx.json` files, it does
not render the layout again. A cluster may be missing, as when each is
[inventoried by a job of its own](/guides/sbom/#run-it): the pages of its
instances say that it has no inventory. A cluster's document must hold all
its instances and no other, though: one that lacks an instance, or holds
one the cluster no longer has, is an error rather than a page showing what
another state of the layout ran, so inventory a cluster again after changing
it. With `--watch`, a change to the inventory renders the pages again too.

## Presets

Render the documentation as Markdown to commit and browse on GitHub, which
draws the dependency graph from its Mermaid diagram:

```sh
trlctl docs render --out docs/layout
```

Or as the pages of a [Starlight](https://starlight.astro.build) site, with
their frontmatter and links to its routes. The frontmatter holds each page's
title and a short `sidebar.label` for the pages of places: the name of the
app, env or cluster, where an instance runs, and *Overview* for the layout's
page; *Bootstrap* and *Repository guide* for those documents. Its pages hold
raw HTML that the `layout.css` of a [`docs site`](/guides/docs-site/) styles.
The Mermaid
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

The forge is read from the clusters' `cluster.yaml`, for the repo catalogue
and for each repo platform: when every cluster reads the catalogue, or every
cluster of a repo platform reads that platform, from one repository on
`github.com`, or on a host whose name contains `gitlab`, `gitea` or
`forgejo`. A link from a document goes to the forge of the repository holding
the file it links to. Any other forge, or clusters that read a role from
different repositories, needs `--source-url`, a URL with `{path}` for the
file's path in the repository, which then serves every repository:

```sh
trlctl docs render --out docs/layout --source-url 'https://git.example.com/org/gitops/src/branch/main/{path}'
```

A relative link whose text is its own target, such as
``[`../values.yaml`](../values.yaml)``, shows the file's name alone,
`values.yaml`: the path is relative to the document, not to the page it lands
on.

A link to a file that does not exist stays as it is, so a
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
