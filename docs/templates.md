# Documentation templates

`trlctl docs render --templates <dir>` renders the documentation of a layout
with your own [MiniJinja](https://docs.rs/minijinja) templates, a dialect of
Jinja2, in place of a builtin preset. The two never mix: a template directory
replaces the presets entirely.

## Template files

A page template is named `<kind>.<extension>.j2`, directly in the directory.
The extension is that of the pages it renders: `instance.md.j2` writes
`index.md` files, `instance.mdx.j2` writes `index.mdx` files. One template per
kind; a kind without a template renders no page.

| Kind | One page per | Written to |
| --- | --- | --- |
| `index` | layout | `index.<ext>` |
| `app` | app of the catalogue | `catalog/apps/<app>/index.<ext>` |
| `env` | env that has an instance | `envs/<env>/index.<ext>` |
| `cluster` | cluster | `clusters/<cluster>/index.<ext>` |
| `instance` | instance | `clusters/<cluster>/envs/<env>/apps/<app>/<instance>/index.<ext>` |
| `doc` | Markdown document of a `docs/` directory | its path in the layout, the catalogue's under `catalog/`, with the template's extension |

Without a `doc` template, each document is written as it is, with its relative
links rewritten. The files of `docs/` that documents reference, such as
images, are copied next to them. Any other `*.j2` file, including in
subdirectories, can be included, imported or extended by its path relative to
the directory.

## Context

Every template receives:

- `model`: the whole model of `trlctl docs export`, described by
  [`schemas/docs-export.schema.json`](../schemas/docs-export.schema.json);
- `page`: `kind`, `title`, and `output`, the page's path relative to the
  output directory;
- the object of the page: `app`, `env` or `cluster` (the model's object, with
  its `name`), `instance` (the model's instance, with its `id`), or `doc`.

Every document of the model, a `README.md`, a `BOOTSTRAP.md` or a page of
`docs/`, also carries `role` (`catalog` or `platform`), `title` (its first
level-one heading, else its file name) and `output` (the path of its page,
`null` for a `README.md` or a `BOOTSTRAP.md`, which have none).

Printing an undefined variable, or reading an attribute of one, is an error
that names the template. Testing one with `if`, `or` or the `default` filter
is not, since the fields of an effective configuration are optional.

## Filters and functions

| Name | Use | Gives |
| --- | --- | --- |
| `markdown` | `{{ doc \| markdown }}` | the document's content, its relative links and images rewritten to work from the current page. `strip_title=true` drops its first level-one heading; `shift=2` lowers its headings by two levels. |
| `href` | `{{ doc \| href }}` | the link from the current page to the page of a `docs/` document |
| `link` | `{{ link("instance", id) }}` | the link from the current page to the page of an `app`, `env`, `cluster` or `instance` by name or id, or `link("index")` |
| `node_id` | `{{ id \| node_id }}` | the id with every character but letters and digits replaced by `_`, for a Mermaid node |
| `yaml` | `{{ instance.config.effective \| yaml }}` | the value as YAML |
| `tojson` | `{{ page.title \| tojson }}` | the value as JSON, which is also a valid YAML scalar for a frontmatter |

MiniJinja's builtin filters and tests are available as well.

## Link style

Links are written as relative paths to the rendered files by default
(`--link-style files`), which GitHub and most Markdown viewers follow. A site
generator that serves `envs/dev/index.md` at the route `envs/dev/`, such as
Starlight, needs `--link-style routes`: links to pages become relative routes,
in lowercase, with a trailing `/`. With `--route-base`, the route the output
directory is served at, they become root-absolute instead: `--route-base
/layout/` links `envs/dev/index.md` as `/layout/envs/dev/` and the index as
`/layout/`, which is what Starlight's link validator accepts. The route base
starts with `/`, and a missing trailing `/` is added; it needs the `routes`
style. Links to images and other files stay relative to the file in every
case, as site generators resolve them.

## Example

An `instance.md.j2` listing an instance's dependencies:

```jinja
# {{ page.title }}

{% for id in instance.dependencies %}
- [{{ id }}]({{ link("instance", id) }})
{% else %}
No dependency.
{% endfor %}
```

The builtin presets are templates of this kind:
[`src/docs/presets/`](../src/docs/presets/).
