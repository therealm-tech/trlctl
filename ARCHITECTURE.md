# Architecture

## Overview

`trlctl` is a one-shot command-line tool run on local checkouts of a layout
that follows the
[THEREALM GitOps layout specification](https://github.com/therealm-tech/layout-spec/blob/main/SPEC.md),
of which it implements the core and the Argo CD binding:
`init` writes a layout's skeleton, `validate` reads a layout and reports what
breaks the specification, the `docs` commands document it, `render`
writes the Kubernetes objects each instance deploys, and `sbom` inventories
the charts and container images among them. Every command but `render` and
`sbom` works offline and holds no state between runs. `render` and `sbom` run
`helm`, `kustomize`, `jsonnet` and `git`, fetch the charts and Git sources the
layout names, and keep them in a cache
([ADR 0001](docs/adr/0001-render-with-the-deploying-tools-and-fetch-sources.md)).
trlctl does not talk to Argo CD or a cluster, nor fetch the repositories a
`cluster.yaml` names. The commands and their flags are in the
[documentation](https://trlctl.therealm.tech).

`init` and `validate` read the layout through the modules of
[`src/validate/`](src/validate/) and a few shared helpers:

```mermaid
flowchart LR
  subgraph process["trlctl process"]
    main["main<br/>src/main.rs"]
    init["init<br/>src/init.rs"]
    validate["validate<br/>src/validate.rs"]
    config["validate/config<br/>src/validate/config.rs"]
    argocd["validate/argocd<br/>src/validate/argocd.rs"]
    dependencies["validate/dependencies<br/>src/validate/dependencies.rs"]
    source["validate/source<br/>src/validate/source.rs"]
    manifests["validate/manifests<br/>src/validate/manifests.rs"]
    helpers["urls, names<br/>src/urls.rs, src/names.rs"]
    git["git<br/>src/git.rs"]
  end
  gitbin["git binary"]
  main -->|"init::run(options, prompt)"| init
  main -->|"validate(catalog, platform)"| validate
  init -->|"origin URL"| git
  init -->|"to_https, is_git_url, is_valid_name"| helpers
  validate -->|"load, merge, field types"| config
  validate -->|"argocd.yaml checks"| argocd
  argocd -->|"field type checks"| config
  config -->|"binding field names"| argocd
  validate -->|"dependencies of one env on one cluster"| dependencies
  dependencies -->|"effective configuration"| config
  validate -->|"source without url"| source
  source -->|"load"| config
  validate -->|"plain manifests, resource conflicts"| manifests
  validate -->|"URL forms, is_valid_name"| helpers
  validate -->|"toplevel, origin URL"| git
  config -->|"is_git_url"| helpers
  git -->|"subprocess, git -C dir"| gitbin
```

The `docs` commands start from the model `docs export` resolves:

```mermaid
flowchart LR
  subgraph process["trlctl process"]
    main["main<br/>src/main.rs"]
    export["docs/export<br/>src/docs/export.rs"]
    validate["validate<br/>src/validate.rs, src/validate/"]
    documentation["docs/documentation<br/>src/docs/documentation.rs"]
    inventory["docs/inventory<br/>src/docs/inventory.rs"]
    site["docs/site<br/>src/docs/site.rs"]
    docsrender["docs/render<br/>src/docs/render.rs"]
    forge["docs/forge<br/>src/docs/forge.rs"]
    watch["docs/watch<br/>src/docs/watch.rs"]
    output["output<br/>src/output.rs"]
  end
  cdx[("sbom documents, one .cdx.json per cluster")]
  astro["astro dev"]
  main -->|"export(catalog, platforms)"| export
  export -->|"validate, load, resolve, dependencies"| validate
  export -->|"documentation of each place"| documentation
  main -->|"attach(model, dir), --sbom"| inventory
  inventory -->|"read"| cdx
  main -->|"scaffold, upgrade, load"| site
  main -->|"render(model, options)"| docsrender
  docsrender -->|"forge URL of a repository file"| forge
  docsrender -->|"check, one file per page"| output
  main -->|"watch(paths, ignored, render)"| watch
  main -->|"child process, SIGTERM"| astro
```

`render` and `sbom` read their instances from `docs export` too, and run the
deploying tools:

```mermaid
flowchart LR
  subgraph process["trlctl process"]
    main["main<br/>src/main.rs"]
    export["docs/export<br/>src/docs/export.rs"]
    render["render<br/>src/render.rs"]
    cache["render/cache<br/>src/render/cache.rs"]
    tools["render/tools<br/>src/render/tools.rs"]
    output["output<br/>src/output.rs"]
    sbom["sbom<br/>src/sbom.rs"]
  end
  gitbin["git binary"]
  renderers["helm, kustomize, jsonnet binaries"]
  remote["chart repositories, OCI registries, Git forges"]
  cachedir[("cache directory")]
  main -->|"export(catalog, platforms)"| export
  main -->|"render(model, options, Binaries)"| render
  main -->|"documents(model, rendered)"| sbom
  render -->|"chart, git tree"| cache
  cache -->|"helm pull, git fetch"| tools
  cache -->|"charts, commits"| cachedir
  render -->|"helm template, kustomize build, jsonnet"| tools
  render -->|"check, one file per object"| output
  sbom -->|"check, one file per cluster"| output
  tools -->|"subprocess"| renderers
  tools -->|"subprocess"| gitbin
  renderers -->|"pull, remote bases"| remote
  gitbin -->|"fetch"| remote
```

The crate is a library ([`src/lib.rs`](src/lib.rs)) and a binary
([`src/main.rs`](src/main.rs)) on top of it, so the integration tests call
`validate` directly and run the binary only where the command line is what
they test.

## Components

- **[`src/main.rs`](src/main.rs)** — the command line: flags and their
  environment variables, logging to stderr, the human and JSON output of the
  findings, and the exit status. It implements the `Prompt` that `init` asks
  missing values through, on the terminal, and fails when stdin is not one. It
  holds no rule of the specification.
- **[`src/init.rs`](src/init.rs)** — scaffolding. It resolves the cluster name
  and the two repository URLs from the options, the `origin` remote and the
  prompt, renders `cluster.yaml`, and creates `apps/`, `envs/`,
  `clusters/<cluster>/apps/` and `clusters/<cluster>/envs/` with a `.gitkeep`
  when they are empty. It returns the files it wrote; `main` prints them.
- **[`src/validate.rs`](src/validate.rs)** — the walk over both layout roots.
  It loads each configuration level, builds every instance's effective
  configuration, checks names, `cluster.yaml` and the instance directories, and
  collects the findings. A finding is a file, a severity, an optional section
  and a message; the findings are kept in a sorted set, so the output is
  deterministic and a problem reached from several instances is reported once.
- **[`src/validate/config.rs`](src/validate/config.rs)** — the configuration
  files: loading YAML (missing, unparsable or parsed), the single root key of
  an `app.yaml` or a binding file (§8.1, §10.5), the field types of an
  `app.yaml` (§8.1), the override of one level by the next (§10.2), and the
  repositories a `cluster.yaml` names (§9).
- **[`src/validate/argocd.rs`](src/validate/argocd.rs)** — the Argo CD
  binding: the field types of an `argocd.yaml` and what its effective
  configuration must hold (§12.3).
- **[`src/validate/dependencies.rs`](src/validate/dependencies.rs)** — the
  `dependencies` of the instances of one env on one cluster (§8.5): which
  instances each entry designates, and the groups of instances that depend on
  one another.
- **[`src/validate/source.rs`](src/validate/source.rs)** — the sources the
  repo catalogue holds: the form of a `path` without `url`, whether it exists,
  no `Chart.yaml` outside a chart (§8.3), a `*.jsonnet` file and no
  kustomization directly in `jsonnet/` (§6.6), and kustomization entries,
  `file://` chart dependencies and Jsonnet imports staying within what the
  source may read (§8.2). Imports are checked in Jsonnet sources only:
  `jsonnet/`, and a `manifests/` that is Jsonnet by its content (§8.3). They are
  followed from the `*.jsonnet` files directly in the source to every file they
  reach, each resolved to the first file that exists: next to the importing
  file, then, for `jsonnet/` only, in `lib/` and in `jsonnet/` (§6.7). A
  `jsonnet/` source may read its app directory and `lib/`, a Jsonnet
  `manifests/` its app directory alone. A Jsonnet file that is neither one of
  those entry points nor imported is not read.
- **[`src/validate/manifests.rs`](src/validate/manifests.rs)** — the plain
  manifests an instance deploys besides a rendered source: an app's
  `extra-manifests/` with no `kustomization.yaml` directly in it (§6.8) and an
  instance's `manifests/` (§7.3), with no kustomization file in either, and no
  resource declared twice by them and by the `.yaml` files of a catalogue
  source.
- **[`src/validate/extra_manifests.rs`](src/validate/extra_manifests.rs)** —
  an app's `extra-manifests/` that `kustomization.yaml` makes Kustomize
  (§6.8): no other kustomization file beside it, and, in it and every
  kustomization it reaches, references that exist under `extra-manifests/`
  and are not remote, no `namespace` nor `NamespaceTransformer`, no
  `helmCharts`, and built-in plugins only. Every file a kustomization lists
  is followed: a directory holding a kustomization is checked in turn, and
  the files a generator, transformer or validator entry names are read as
  plugin configurations.
- **[`src/docs/export.rs`](src/docs/export.rs)** — `docs export`: it runs
  `validate`, refuses a layout with a violation, then walks both layout roots
  again to resolve every instance into the model of
  [`src/docs/model.rs`](src/docs/model.rs). It reuses the level loading, the
  override of `config.rs`, which also records the file each value comes from,
  and the resolution of `dependencies.rs`.
- **[`src/docs/inventory.rs`](src/docs/inventory.rs)** — `--sbom` of the
  `docs` commands: it reads back the `<cluster>.cdx.json` documents of `sbom`
  into the `sbom` of each instance of the model.
- **[`src/docs/documentation.rs`](src/docs/documentation.rs)** — the
  documentation of one place (§11.1): its `README.md`, the Markdown documents
  under `docs/` with their content, and the other files of `docs/` a document
  references through a relative Markdown link, image or HTML `src`.
- **[`src/docs/forge.rs`](src/docs/forge.rs)** — the forge URL of a
  repository file: GitHub, GitLab, Gitea or Forgejo, from the repository and
  revision the clusters read the catalogue or their repo platform at,
  together or one by one, or a `--source-url` template.
- **[`src/docs/site.rs`](src/docs/site.rs)** — `docs site`: it writes the
  Starlight project committed under [`src/docs/site/`](src/docs/site/),
  embedded in the binary, and its `trlctl-site.json`: the title, URL and base,
  and the layout roots relative to the site, which `docs render --site` and
  `docs serve` read back. `docs site --upgrade` rewrites the files trlctl
  owns in an existing site.
- **[`src/docs/render.rs`](src/docs/render.rs)** — `docs render`: it plans
  the pages, renders each with the template of its kind through MiniJinja,
  rewrites the relative links of the documents it embeds, and copies the files
  they reference. The presets are templates under
  [`src/docs/presets/`](src/docs/presets/), embedded in the binary, each with
  the blocks its pages share in a `macros.j2`;
  [`src/docs/levels.rs`](src/docs/levels.rs) gives the templates the four
  level directories of an instance and the files of each that set something.
- **[`src/docs/watch.rs`](src/docs/watch.rs)** — `docs render --watch`: a
  debounced watcher on the layout roots and the template directory, which
  calls back on every change outside the output directory until `SIGINT` or
  `SIGTERM`.
- **[`src/render.rs`](src/render.rs)** — `render`: it takes the instances of
  `docs export`, renders the source of each by its type (§8.3) and reads the
  extra manifests of its app and the plain manifests of its `manifests/`, and returns, per instance, the objects
  it deploys, which another module can read without writing them. `write`
  puts one file per object under `<out>/<cluster>/<env>/<app>/<instance>/`.
  [`src/render/objects.rs`](src/render/objects.rs) reads the YAML documents
  and the JSON the binaries print into objects, and names their files.
- **[`src/render/tools.rs`](src/render/tools.rs)** — the `Tools` trait, one
  method per command `render` runs, and `Binaries`, which runs `helm`,
  `kustomize`, `jsonnet` and `git` from the `PATH`. The tests replace it with
  a mock where a binary would need the network.
- **[`src/render/cache.rs`](src/render/cache.rs)** — the cache of the charts
  and Git sources `render` fetches: a chart under its repository, name and
  version, a Git source under its repository and commit.
- **[`src/sbom.rs`](src/sbom.rs)** — `sbom`: from the model of `docs export`
  and the objects of `render`, a CycloneDX document per cluster.
  [`src/sbom/workloads.rs`](src/sbom/workloads.rs) reads the images of the
  pod spec of each workload kind,
  [`src/sbom/image.rs`](src/sbom/image.rs) parses an image reference as the
  container runtime does,
  [`src/sbom/declared.rs`](src/sbom/declared.rs) reads the charts and images
  an effective `app.yaml` declares in `sbom` (§8.6), and
  [`src/sbom/cyclonedx.rs`](src/sbom/cyclonedx.rs) holds the part of the
  CycloneDX 1.6 format written.
- **[`src/output.rs`](src/output.rs)** — the output directory `docs render`,
  `render` and `sbom` write into: which one they refuse, emptying it under
  `--clean`, and writing a file in it; and the cache directories `render`
  and `sbom` refuse.
- **[`src/urls.rs`](src/urls.rs)** — URL forms: a Git repository URL, a Helm
  chart repository or OCI registry, the `https://` form of a remote, and the
  normalised form two URLs of one repository share.
- **[`src/names.rs`](src/names.rs)** — the lowercase DNS label every app, env,
  cluster and instance name must be (§5), and the shortening of a name past
  53 characters (§8.4).
- **[`src/git.rs`](src/git.rs)** — two read-only queries, the `origin` URL and
  the top-level directory of the checkout holding a directory, through the
  `git` binary. Any failure, `git` missing included, is an absent answer.

## Data flow

### `init`

`init` resolves every value before it writes anything. The cluster name comes
from `--cluster` or the prompt, and must be a valid name. With both roles, the
catalogue URL comes from `--catalog-url`, else the `origin` remote, else the
prompt, and the platform URL defaults to the catalogue URL. With
`--platform-only`, the platform URL comes from `--platform-url`, else `origin`,
else the prompt, and the catalogue URL from `--catalog-url` or the prompt only:
the repository being initialised is not the catalogue. `origin` is converted
to its `https://` form, both URLs must be Git URLs, and an existing
`cluster.yaml` stops the command unless `--force` is set. Only then are the
directories and `cluster.yaml` written. `--catalog-only` asks for nothing and
creates `apps/` alone.

### `validate`

`validate` takes the layout root of the repo catalogue and that of the repo
platform, and reads them in this order:

1. **The catalogue**: each `apps/<app>/` holding an `app.yaml` is an app, whose
   `app.yaml` sets exactly one of `chart` and `path`, and whose
   `extra-manifests/` holds no kustomization file, or is Kustomize by a
   `kustomization.yaml` directly in it.
2. **The env level**: `envs/<env>/apps/<app>/`.
3. **Each cluster**, `clusters/<cluster>/`: its `cluster.yaml`, its cluster×app
   level `clusters/<cluster>/apps/<app>/`, then each instance
   `clusters/<cluster>/envs/<env>/apps/<app>/<instance>/`, which exists when it
   holds an `app.yaml`.

At every level, `app.yaml` and `argocd.yaml` are read from the level's
directory. At the env and cluster×app levels, neither needs the other.

Only `apps/` and `envs/` are read under `clusters/<cluster>/`, and only
`apps/` under `envs/<env>/` and `clusters/<cluster>/envs/<env>/`. Anything else
there is ignored, with a warning when it looks like a misplaced part of the
layout, since nothing in it gets deployed or applied:

- a directory of `clusters/<cluster>/` holding instances, or the cluster×app
  `app.yaml`, `values.yaml` or `argocd.yaml` of an app of the catalogue;
- a directory of `envs/<env>/` holding the env level of an app of the
  catalogue;
- a directory of `clusters/<cluster>/envs/<env>/` holding instances.

An `app.yaml`, `values.yaml` or `argocd.yaml` between the env and the instance, in
`clusters/<cluster>/envs/<env>/apps/<app>/` or in the directory of an app of
the catalogue directly under `clusters/<cluster>/envs/<env>/`, gets a warning
too: no configuration level sits there.

For each instance, the effective configuration is the catalogue `app.yaml`,
overridden by `envs/<env>/apps/<app>/app.yaml`, then by
`clusters/<cluster>/apps/<app>/app.yaml`, then by the instance's own
`app.yaml`; mappings combine key by key, recursively, and any other value
replaces the one below it. A null removes its key, and `app: null` discards
every less specific level, whereas an empty file or `app: {}` contributes
nothing.
The effective `argocd` configuration combines the `argocd.yaml` files of the
same levels by the same rules, apart from the `app.yaml` ones: a null root key
discards the less specific levels of its own file only. A `project` it sets
must not be empty; the other fields are checked for their type alone, since
Argo CD receives them as they are.
`check_effective` then checks the combination of `chart`, `path`, `url` and
`revision`. A source with `path` and no `url` lives in the repo catalogue, so
it is checked there by [`src/validate/source.rs`](src/validate/source.rs).

The plain manifests the instance deploys, the extra manifests of its app
unless its effective `extraManifests` is `false` and those of its own
`manifests/`, must declare no resource that the other set or the source
declares. A resource is its API group, kind, namespace and name: the version
of `apiVersion` does not count, and a manifest without a namespace lands in
the instance's effective one. `validate` renders nothing, so of the source it
knows only the `.yaml` files directly in a catalogue `manifests/` or
`jsonnet/` that is not Kustomize; a resource a chart, a Kustomization or a
Jsonnet file renders is not compared, nor are the extra manifests of a
Kustomize `extra-manifests/`: what `kustomize build` gives them, generated
objects and prefixed or suffixed names included, is only known to `render`.

Once every instance of an env on a cluster is known, each entry of an
instance's effective `dependencies` must designate at least one of them, and
no instance may reach itself by following them. Every instance of such a group
gets the error, so whichever file a reader opens names the whole cycle. An
entry set to null where no less specific level sets it removes nothing: it
gets a warning, since `<dep>:` is most likely meant as `<dep>: {}`.

`repo.platform` in each `cluster.yaml` must designate the checkout holding it.
That is checked only when the platform root is inside a Git checkout: the
declared path must be the layout root's path inside the checkout. The URL is
compared only when the checkout has an `origin` remote.

The sorted findings go back to `main`, which prints them and sets the exit
status.

### `docs export`

`export` first runs `validate` on the catalogue with each repo platform and
returns their errors, as `InvalidLayout`, when there are any. On a valid
layout, it reads the catalogue's apps and the env levels of each repo platform
once, then walks each cluster of each repo platform, refusing a cluster name
two of them hold: for every instance it collects the level
directories that exist, resolves the effective `app.yaml` and `argocd.yaml`
configurations with the history of each value, whose last step is its
provenance, derives the source from the effective configuration and the
cluster's `cluster.yaml`, and gathers the documentation of its four levels.
The env, cluster and instance levels all come from the cluster's own repo
platform. Once an env's instances on a cluster are known, their
`dependencies` resolve to instance ids; the dependents and the graph follow
from those. The catalogue, env and cluster indexes only list instance ids.

### `docs render`

`render` takes the model of `export`, then plans its output before writing
anything: the path of every page, and of every document and asset by its
place in the layout. The platforms' files keep their paths and the
catalogue's go under `catalog/`, so the relative links between a place's
`README.md` and its `docs/` stay valid; two files landing on one path fail the
render before anything is written. It then checks the output directory,
empties it when `--clean` is set, renders the pages and copies the assets.
The `markdown` filter rewrites a link of an embedded document by resolving it
in the layout, finding where that file landed, and linking there from the
current page; a link to a file outside the documentation stays as it is.

### `render`

`render` checks the output directory first, as `docs render` does, and that
the cache sits neither inside it nor where the layout reads, then runs
`docs export`, so a layout with a violation renders nothing. For each
instance, in the order of their ids, it renders the source:

- a chart with `chart` is pulled into the cache, then rendered like a chart
  of the repo catalogue;
- a chart of the repo catalogue is rendered with `helm template`, the
  `values.yaml` of the levels that have one in order, catalogue first, the
  release name Argo CD gives it, the effective `namespace`, or `default`
  without one, and the CRDs. A chart that lists dependencies, in its
  `Chart.yaml` or its `requirements.yaml`, is first copied, with its app directory, out of the
  checkout, where `helm dependency build` fetches them;
- a source with `path` and `url` is fetched into the cache at its revision,
  and its directory is Kustomize, Jsonnet or plain manifests by its content;
- a Kustomize directory is rendered with `kustomize build`;
- in a Jsonnet directory, each `*.jsonnet` file directly in it is evaluated
  with `jsonnet`, with `apps/<app>/jsonnet/` and `lib/` on the library search
  path for a source `apps/<app>/jsonnet`, and the `.yaml` files beside them
  are read as plain manifests;
- a plain-manifests directory is the `.yaml` files directly in it.

The extra manifests of its app, unless its effective `extraManifests` is
`false`, built with `kustomize build` when `kustomization.yaml` sits directly
in `extra-manifests/`, and the `.yaml` files of the instance's `manifests/`
are added to the source's objects. Every YAML document, and every element of a JSON array, is
an object; a `v1` list contributes its items and an empty document nothing.
An object without `kind`, `apiVersion` or `metadata.name` fails the instance,
and so does one declared twice: the same API group, kind, namespace and name,
an object without a namespace taking the instance's, as `validate` compares
them. Unlike `validate`, `render` sees what a chart, a Kustomization or a
Jsonnet file declares.

`write` then refuses two files whose names differ only by case, then writes
every object of every instance, keys sorted, to a file named after its kind,
group, namespace and name.

### `sbom`

`sbom` checks the output directory, runs `docs export`, and renders every
instance as `render` does, without writing the objects. Each instance becomes
a component of its cluster's document, holding:

- its chart, when its source is one: the name and the revision of a chart
  with `chart`, with the repository it is pulled from, or the `name` and
  `version` of the `Chart.yaml` of a chart of the repo catalogue;
- an image per distinct reference in the `initContainers`, `containers` and
  `ephemeralContainers` of the pod spec of its Pods, Deployments,
  StatefulSets, DaemonSets, ReplicaSets, Jobs and CronJobs, with the
  workloads that run it;
- the charts and images its effective configuration declares in `sbom`
  (§8.6), each with the level file that sets its version. A declared image
  the workloads also run is the same component, carrying both.

The `dependencies` of the document are the instances' resolved
`dependencies` of `docs export` (§8.5). `write` writes each document to
`<cluster>.cdx.json`. Given a cluster, `sbom` keeps only its instances in the
model before rendering, and checks and writes only its file, leaving the
rest of the directory: the credentials a cluster's sources need may exist
only in the job that inventories it.

## Design decisions

**Errors and warnings.** An error is a rule of the specification broken, and
always names its section. A warning is something the specification allows but
that is likely a mistake or that Argo CD will fail on: a source path that does
not exist, a misplaced directory, a `repo.platform.url` that is not `origin`.
Warnings never change the exit status, so a layout the specification accepts
never fails a pipeline on a heuristic.

A `project`, `syncOptions`, `managedNamespaceMetadata` or `ignoreDifferences`
key in an `app.yaml` is such a warning: the specification leaves a key it does
not list unread, so the layout conforms, while the setting its author wrote
does not apply. Other unknown keys are ignored in silence.

**Exit statuses.** `1` is reserved for a layout with violations; `2` means the
tool could not do its job — bad usage, an unreadable file or directory, `init`
refusing to write. A pipeline can tell "the change is wrong" from "the check did not run".

**Git as a subprocess, and optional.** Two read-only queries do not justify a
Git library in the dependency tree and in the static binaries, and the
subprocess sees the repository as the user's own `git` does. Without `git`, or
outside a checkout, `init` needs its URLs from the flags or the prompt, and
`validate` skips the `repo.platform` comparison; nothing else depends on it.

**Two layout roots.** The specification lets the repo catalogue and the repo
platform live in one repository or in two. `validate` takes both roots, which
default to the same directory, and `init` creates either role or both, so one
code path serves both arrangements.

**One product, several repo platforms.** Each `cluster.yaml` names its own
repo platform, so an organisation may keep some clusters in a repository of
their own, sharing the catalogue. The `docs` commands take every repo platform
and document them as one product: a cluster name is unique across them, as
its instance ids require; envs merge by name, as the clusters running `prod`
run one env whatever repository holds them; and an instance's env level comes
from its own cluster's repository, the one Argo CD reads for it. The model
names a repo platform by its index, the order the roots are given in: a
checkout path changes from one machine to the next, and a repository URL
neither exists for a repo platform without clusters nor tells apart two layout
roots in one repository. Two documentation files that would land on one page
are an error, since keeping either would silently drop the other.

**Normalised URLs, and which mismatch is an error.** URLs are compared once
reduced to host and path, lowercased, whatever the transport, credentials,
port or `.git` suffix: `git@host:org/repo.git` and `https://host/org/repo`
designate the same repository. A `repo.platform.url` that differs from
`origin` is only a warning, because a fork or a mirror validates with its own
`origin`. A `repo.platform.path` that differs from the layout root is an error:
the path inside the repository is the same in every clone.

**A malformed `sbom` is a warning.** §8.6 places no requirement on a
repository: a part of `sbom` that does not take its form is not read, as an
unknown key of `app` is not. `validate` names each such part, since what it
declares would silently be missing from the inventory, but it fails no
layout over it. For the same reason it warns about an entry set at a less
specific level than `chart`, `url`, `path` or `revision`: the versions an
operator runs usually follow its source's, and a level that changes one
without the other is the likeliest way for an inventory to lie.

**Offline, but for `render`.** `validate` and the `docs` commands read nothing
but the two checkouts, so they are deterministic, need no credentials and run
anywhere a pull request runs. The price is in [Limitations](#limitations).
`render` reads what a source names wherever it lives, since the objects of an
instance exist nowhere else before Argo CD renders them
([ADR 0001](docs/adr/0001-render-with-the-deploying-tools-and-fetch-sources.md)).
The `docs` commands show what instances run by reading the inventory a
`sbom` run wrote, never by rendering: the documentation still builds from
the checkouts alone, and the network run happens once, where its
credentials are. A cluster may have no inventory, since `sbom` runs a
cluster at a time where each cluster's credentials are, and its pages say so;
but they refuse a cluster's document that does not hold its instances
exactly, since a page would then show what another state of the layout
ran.

**The deploying system's binaries, run as subprocesses.** `render` runs the
`helm`, `kustomize` and `jsonnet` Argo CD runs, so its output is what they
render rather than what a reimplementation would. Each fetches with its own
configuration: `helm` with `helm registry login` and its repository
configuration, `git` with its credential helpers and `insteadOf` rewrites,
`kustomize` for its remote bases. The URLs trlctl passes have their
credentials removed, so it never reads nor logs a secret.

**A chart repository through Helm's own entry.** `helm pull --repo <url>`
sends no credentials, not even those of a `helm repo add` entry with the same
URL; only a reference through the entry, `<name>/<chart>`, does. So
[`render/cache.rs`](src/render/cache.rs) looks the URL up in
`helm repo list`, which shows names and URLs but no credential, and pulls
through the first entry that matches, after a `helm repo update` of that entry
once per run, since `<name>/<chart>` resolves versions from Helm's cached
index. A URL with no entry is pulled anonymously with `--repo`, so a public
repository needs no configuration. Pulling the archive's absolute URL would
also make Helm find the entry, but only by matching it against the cached
indexes, whose URLs trlctl cannot predict and which must all exist.

**Argo CD's choices, from the binding.** The layout leaves the Helm release
name and the cluster's capabilities to the deploying system (§8.4). `render`
takes the release name the binding's
[reference chart](https://github.com/therealm-tech/layout-spec/tree/main/charts/therealm-layout-argocd) gives a chart by default, the app's name shortened
as §8.4 says, and the namespace Argo CD's repository server passes Helm,
`default` when the instance has none. The capabilities come from
`--kube-version` and `--api-versions`, since trlctl does not talk to the
cluster; `lookup` returns nothing, as under `helm template`.

**A cache that never serves a moving revision.** A chart version is pulled
once: repositories treat a published version as immutable. A Git revision is
fetched on every run, since a branch or a tag may move, and resolved to its
commit, whose files are checked out once; a revision that is already a full
commit the cache holds is read without fetching. A Git revision is fetched
into a ref of the run's own, and a download lands in a temporary directory
renamed into place, so runs sharing a cache do not read each other's fetch
and an interrupted run leaves nothing half-written.

**One file per object, named by identity.** `<kind>[.<group>]_[<namespace>_]<name>.yaml`,
with any character a file name may not portably hold, `_` included, escaped
as `%XX`: two objects share a file only when they are the same object. A
name past the 255 bytes file systems allow keeps its first 241 and gets `-`
and 8 hexadecimal digits of its SHA-256. Keys are sorted and comments dropped, so two
renders of the same inputs are byte-identical and a diff shows only what
changed. An object keeps the namespace it carries: whether a kind is
namespaced is known to the cluster only, so the instance's namespace is not
written into objects that have none, and is given beside them to the code
that reads the objects.

**An inventory, not an image SBOM.** `sbom` lists which image runs where; what
an image holds is a scanner's job, which reads the registry. Images are named
as the container runtime resolves a reference, `nginx` as
`docker.io/library/nginx:latest`, so one image written two ways is one
component. A tag is not resolved to a digest: that needs the registries,
which the rest of `sbom` does not. Charts and images are nested in their
instance's component rather than listed once for the cluster, since the
question an inventory answers is where something runs. The documents carry
no timestamp and no serial number, so the same layout gives the same bytes,
as `render` does.

**`docs export` refuses a layout with a violation.** The model of a broken
layout has no defined meaning: an instance of an app missing from the
catalogue has no effective configuration, an entry of `dependencies`
designating no instance has no edge. Warnings do not stop it.

**Documentation content in the model.** Templates rendered from the model
cannot read files, and a documentation site can load the whole layout from
one JSON document. Only Markdown is embedded; the other files of `docs/` are
listed by path, for a renderer to copy.

**A Kustomize `extra-manifests/` is named, not built, in the model.** `docs
export` runs no binary, so it reads the objects of plain manifests from their
files, and gives a Kustomize `extra-manifests/` as its `kustomization.yaml`:
listing the files it names would leave out what its generators build and the
names its prefix, suffix and hashes give. `render` builds it.

**Links rewritten, not kept.** A page stacks the `README.md` of several
levels, written in as many directories: their relative links only work once
rewritten for the page that shows them. Links to pages follow `--link-style`,
since a site generator serves `envs/dev/index.md` at `envs/dev/`, and are
root-absolute under `--route-base` when one is given, since link validators
such as Starlight's reject relative routes; links to images stay relative to
the file, which is how site generators resolve them.

**A refused output rather than an overwritten one.** Rendering into a
directory that holds other files would mix stale pages with new ones, so a
non-empty output needs `--clean`, which empties it first. An output that holds
a layout root, or sits where the layout reads files, is refused even with
`--clean`: the first would delete the layout, the second would feed rendered
pages back into its documentation.

**The presets' pages planned around apps.** A reader looks for an app, and
most apps run once: a page per instance would mostly repeat its app's page.
With a preset, an app with one instance shows it on its own page, and the
links to that instance, or to the `README.md` of one of its level
directories, lead there; an app with several keeps a page per instance. An
env gets a page only when there are several or it is documented, since a lone
env's page would only repeat the clusters'. A template directory keeps a page
for every place: its templates may link any instance, and need not have an app
page to show it.

**Raw HTML in Markdown pages, not MDX.** The `starlight` preset writes its
nested levels and its tables grouped by kind, with spanning rows, as raw
HTML in `.md` pages, which Markdown tables and lists cannot express. MDX
would parse every embedded `README.md` as JSX, which ordinary Markdown breaks.
The site's Markdown processor keeps raw HTML as text, so the site's
`base-links.mjs` rewrites the root-absolute links in it as it does those of
Markdown, and the link validator still checks them.

**A sidebar rebuilt from routes.** A rendered page's path mirrors the layout,
which links and `--route-base` rely on, so a sidebar autogenerated from it
nests one group per directory, mostly around a single page. The site's route
middleware rebuilds the menu from the autogenerated links, by the place their
route names: apps, clusters with their bootstrap, envs when there are several,
the groups of `docs/`, the guides. It runs on every page, so pages added while
`astro dev` runs are listed, which a sidebar written in the configuration
would miss.

**A watch that outlives a broken layout.** Under `--watch`, a violation or a
failing template is reported and the watch goes on, since the next edit
usually fixes it. Only a directory the command rendered into, or was told to
clean, is emptied again: a first pass on a broken layout must not cost the
files of a directory that was not empty. `SIGINT` and `SIGTERM` let the
render under way finish, then exit with `0`. The watcher ignores the output
directory, which may sit inside a layout root, and file reads, which inotify
reports on Linux for every file a render opens, so a render never triggers
another.

**`docs serve` around `astro dev`, not instead of it.** `serve` renders the
site's pages, starts the site's own `astro dev` as a child, and runs the
watch of `render --watch` until a stop signal or the child's exit; on a
signal it sends the child `SIGTERM`, then kills it after five seconds. The
watch leaves out the whole site directory, not only the rendered pages:
Astro writes there continually, and the site often sits inside a layout
root, so a render would otherwise trigger the next. Astro 7 detaches
`astro dev` when it detects an AI agent, which would end the watch at once:
`serve` sets `ASTRO_DEV_BACKGROUND=0`, which turns that detection off without
marking the process as the detached server.

**A site project embedded, not generated.** `docs site` writes a project
committed in this repository, lockfile included, rather than one assembled at
run time: every site a release creates starts from the same files and the
same dependency versions, fixed in the binary rather than resolved on the
day, and creating a site needs no network. The project keeps its settings in
`trlctl-site.json`, so the files trlctl owns stay free of user values. It does not run `npm`:
installing dependencies is the user's step, with their registry and their
Node.js.

**Site files split between trlctl and the site.** The rendered pages change
with each release, and the `.mjs` scripts and `layout.css` under `src/` that
route, link and style them must follow: those belong to trlctl, and `--upgrade` rewrites
them wholesale, with no merge, since a site has no reason to edit them. The
rest becomes the site's own on creation: `package.json` and
`astro.config.mjs` are where a site adds a Starlight plugin, and the home page
and README are its content. Rewriting those would discard the site's changes,
and merging a JSON manifest and a lockfile is beyond what trlctl can do
safely, so `--upgrade` leaves them and names the wiring files that differ
from the running version's, for the user to compare.

**The site's scripts in plain JavaScript.** The modules that route and link
the pages, `sidebar.mjs`, `route-data.mjs`, `links.mjs` and `base-links.mjs`,
are JavaScript, so a created site builds and runs with npm and the
dependencies of its `package.json` alone, with no `typescript` package and no
`tsconfig.json`. Astro would load them as `.ts` all the same, stripping the
types without checking them: TypeScript only pays off with a type check, and
that check would be a dependency, a configuration and a step in every user's
site, for files the user does not edit and `--upgrade` overwrites. What is
given up is static types on these four modules.

**Repository files linked on their forge.** A relative link from a document
to a file that is not documentation has no target in the output. `render`
points it at the forge rather than copying the file, which would publish
configuration as documentation, or dropping the link. The forge comes from the
clusters' `cluster.yaml`, the only place the layout names its repositories:
one repository per role across the clusters is required to pick it, and the
revision is theirs when they agree, `HEAD` otherwise. A link to a file that
does not exist stays as written, so the site generator's link check catches
it.

**Provenance as JSON Pointers.** Label keys such as
`pod-security.kubernetes.io/enforce` hold dots and slashes, which a dotted
path cannot tell apart from nesting; RFC 6901 escapes them.

## Invariants

- **`validate` never writes**, to the layouts or anywhere else.
- **`render` and `sbom` write only under `--out` and their cache directory**, never into
  a checkout: a chart whose dependencies it builds is copied out first.
- **trlctl never reads a credential**: the URLs it passes to `helm` and `git`
  have none, and those binaries authenticate on their own.
- **`init` writes only under `--dir`**, resolves and checks every value before
  its first write, and refuses to overwrite an existing `cluster.yaml` without
  `--force`. A directory that already holds files gets no `.gitkeep`.
- **Every finding names a file relative to its layout root**, the catalogue's
  or the platform's, and **every error names a section** of the specification
  (`§8.2`). A warning names one only when it relates to one.
- **A file that does not parse is a finding; a file or directory that cannot be
  read is a failure** of the tool, with exit status `2`: it is never skipped as
  if it were absent.

## Limitations

- **The catalogue is read from the `--catalog` checkout**, whatever
  `repo.catalog.revision` each `cluster.yaml` names: `validate` is offline by
  design, so a cluster pinned to another revision is checked against the files
  at hand.
- **The content of `values.yaml` files is not analysed**: only where they sit.
- **`validate` does not check sources with a `url`**: the chart, the
  repository or the path they designate lives outside the checkouts.
  `render` fetches them, and fails on what Helm, Kustomize or Jsonnet would
  fail on.
- **`render` reads the catalogue from the `--catalog` checkout too**, not at
  each cluster's `repo.catalog.revision`.
- **`render` sees no cluster**: its capabilities are the flags', `lookup`
  returns nothing, and a chart that inspects the cluster renders as it would
  for an empty one.
- **`render` reproduces Argo CD's defaults only**: Kustomize build options,
  Helm parameters, or a release name the reference chart's
  `application.helm.releaseName` sets, are not read.
- **`sbom` sees only the images a workload's pod spec names, and those
  declared in `sbom`**: an image a custom resource names and an operator
  pulls, or one pulled at runtime, is listed only when an `app.yaml` declares
  it, and an image given by tag has no digest.
- **Kustomize remote bases are not cached**: `kustomize` fetches them on
  every run.
