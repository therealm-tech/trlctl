---
title: Create a documentation site
description: Create a Starlight site that documents a layout with trlctl docs site.
sidebar:
  order: 8
---

`trlctl docs site` creates a [Starlight](https://starlight.astro.build) site
that documents a layout: each run renders the layout's pages with
`trlctl docs render`, so the site always matches the layout's files.

## Create it

From the layout root of a repository holding both roles:

```sh
trlctl docs site site
```

It creates `site/` and prints the files it wrote. The directory must be
missing or empty. `--catalog` and `--platform` name the layout roots when they
are not the current directory, as for [`docs export`](/guides/docs-export/),
`--platform` repeated for the
[clusters of several repo platforms](/guides/docs-export/#several-repo-platforms);
the site records them relative to itself, so it works from any clone.

`--title` sets the site's title. Once the site is served somewhere, `--site`
records its public URL and `--base` the path it is served under, such as
`/gitops/` for a repository's GitHub Pages without a custom domain. They land
in `trlctl-site.json` with the layout roots, relative to the site, and can be
edited later.

## Run it

The site needs [Node.js](https://nodejs.org), at the version its `README.md`
names, and `trlctl` on the `PATH`:

```sh
cd site
npm ci
trlctl docs serve
```

`trlctl docs serve` renders the layout into `src/content/docs/layout/`,
starts `astro dev`, and renders the layout again on every change to it, so
an edit to a `README.md` or an `app.yaml` shows in the browser within a
second; Astro reloads the site's own pages itself. Arguments after `--` go to
`astro dev`, such as `trlctl docs serve -- --port 4400`. It stops on Ctrl-C
or `SIGTERM`, stopping Astro with it, and exits when Astro does. `npm run
serve` runs it too.

`npm run build` renders the layout and builds the static site into `dist/`,
and fails on a broken internal link. Both run `npm run render`, that is
`trlctl docs render --site .`: it renders with the `starlight` preset into
`src/content/docs/layout/`, at the route `/layout/`, with the layout roots
`trlctl-site.json` names. To show each instance's
[SBOM](/guides/docs-render/#the-sbom), set `TRLCTL_DOCS_SBOM` to the
directory of an inventory `trlctl sbom` wrote, for `npm run build` and
`trlctl docs serve` alike.

## What it holds

- `package.json` and `package-lock.json`, which pin Astro, Starlight, the
  link validator, the [`llms.txt`](#llmstxt) plugin and the Mermaid
  integration that draws the dependency graph, at versions trlctl's own tests
  build with;
- `astro.config.mjs`, which reads `trlctl-site.json`, and a route
  middleware that builds the [sidebar](#the-sidebar) of the rendered pages;
- `src/layout.css`, the styles of the rendered pages: the colours of the
  levels, the table of a configuration, its overrides and manifests;
- `src/content/docs/index.md`, the home page, next to which your own pages go;
- a `.gitignore` that leaves out the dependencies, the build, and the rendered
  pages, which come from the layout.

The `.mjs` scripts under `src/`, which build the sidebar and rewrite links,
and `src/layout.css` belong to trlctl: the pages
`trlctl docs render` writes rely on them, and an upgrade rewrites them. Every
other file is the site's own once created, to edit as it needs.

## `llms.txt`

When `trlctl-site.json` holds the site's public URL, `npm run build` also
writes [`llms.txt`](https://llmstxt.org), with `llms-full.txt` and
`llms-small.txt`, at the root of the site: the site's pages as plain Markdown,
for a language model to read. They link the pages by absolute URL, so a site
with no `site` builds without them.

## Upgrade it

The pages a release of trlctl renders can use classes or routes that the
files of a site an older release created do not handle. After upgrading
trlctl, bring the site to its version:

```sh
trlctl docs site --upgrade site
```

It rewrites the files trlctl owns that differ from the running version's, and
prints them. `trlctl-site.json`, `package.json`, `package-lock.json`,
`astro.config.mjs`, `.gitignore`, `README.md` and your pages stay as they are,
so a Starlight plugin added to the site survives it. When `package.json`,
`package-lock.json` or `astro.config.mjs` differ from what the running
version creates, it names them: create a site in another directory with
`trlctl docs site` and compare them, to take a dependency bump the new files
need.

## The sidebar

The sidebar lists the rendered pages in this order:

- *Overview*, the layout's page;
- *Apps*, one link per app, or a group when the app has documents of its own;
  an instance page is left out, and its app is marked as the current page on
  it;
- *Clusters*, each followed by its *Bootstrap* and its documents, set in;
- *Envs*, only when there are several;
- a group per subdirectory of a root `docs/`, named after the title of its
  `README.md`, which opens it; the documents directly in `docs/` follow as
  links;
- the *Repository guide*, the root `README.md` in full, and the *Catalogue
  guide* when the catalogue has a root of its own.

A label too long for the sidebar ends with an ellipsis and shows in full on
hover.

`src/sidebar.mjs` builds it from the pages' routes under `/layout/`.

The rendered pages link each other by root-absolute routes, `/layout/…`, which
the site prefixes with its base. Link your own pages the same way.
