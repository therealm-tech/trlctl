# GitOps layout documentation

A [Starlight](https://starlight.astro.build) site that documents the GitOps
layout of this repository. `trlctl docs render` renders the layout's pages
into `src/content/docs/layout/` before each run, so they always match the
layout; they are not committed.

## Run it

It needs [Node.js](https://nodejs.org) 22.23 or later, and `trlctl` on the
`PATH`.

```sh
npm ci
npm run dev
```

`npm run dev` renders the layout, then serves the site with live reload. In
another terminal, `trlctl docs render --watch` with the arguments of the
`render` script in `package.json` keeps the pages current as the layout
changes.

```sh
npm run build
```

`npm run build` renders the layout and builds the static site into `dist/`,
failing on a broken internal link.

## Configure it

`trlctl-site.json` holds the site's title, and its public URL (`site`) and
base path (`base`) once it is served somewhere. The `render` script in
`package.json` names the layout roots, relative to this directory.

Your own pages go in `src/content/docs/`, next to `index.md`; link pages by
their root-absolute route, such as `/layout/envs/dev/`.
