# GitOps layout documentation

A [Starlight](https://starlight.astro.build) site that documents the GitOps
layout of this repository. `trlctl docs render` renders the layout's pages
into `src/content/docs/layout/` before each run, so they always match the
layout; they are not committed.

## Run it

It needs [Node.js](https://nodejs.org) 22.23.4 or later, the version Astro
requires, and `trlctl` on the `PATH`.

```sh
npm ci
npm run serve
```

`npm run serve` runs `trlctl docs serve`: it renders the layout, serves the
site with live reload, and renders the layout again on every change to it,
until Ctrl-C. `npm run dev` renders the layout once, then serves the site.

```sh
npm run build
```

`npm run build` renders the layout and builds the static site into `dist/`,
failing on a broken internal link. Once `trlctl-site.json` holds the public
URL, it also writes `llms.txt`, `llms-full.txt` and `llms-small.txt`, the
site's pages for a language model to read.

## Configure it

`trlctl-site.json` holds the site's title, the layout roots (`catalog`, and
`platform`, a list when the clusters live in several repo platforms, relative
to this directory), and its public URL (`site`) and base
path (`base`) once it is served somewhere. `trlctl docs render --site .`,
which `npm run render` runs, and `trlctl docs serve` read it.

Your own pages go in `src/content/docs/`, next to `index.md`; link pages by
their root-absolute route, such as `/layout/envs/dev/`.

## Upgrade it

The `.mjs` scripts and `layout.css` under `src/` belong to trlctl. After upgrading
trlctl, bring them to its version:

```sh
trlctl docs site --upgrade .
```

The other files are the site's own, and stay as they are.
