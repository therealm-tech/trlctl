use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::path::{Component, Path, PathBuf};
use std::str::FromStr;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock};

use anyhow::{Context, Result, bail};
use minijinja::syntax::SyntaxConfig;
use minijinja::value::{Kwargs, Serde, Value as Template};
use minijinja::{Environment, Error, ErrorKind, State, UndefinedBehavior};
use regex::{Captures, Regex};
use serde_json::{Map, Value};
use tracing::{debug, warn};

use super::documentation::REFERENCE;
use super::forge::{Forge, Forges, cluster_forges, forges};
use super::levels::levels;
use super::model::Export;
use crate::output::{self, unwritable};
use crate::validate::config::pointer_token;
use crate::validate::source::normalise;
use crate::validate::{entries, is_dir, relative, unreadable};

/// The page kinds a template set may define, as `<kind>.<extension>.j2`.
const KINDS: [&str; 7] = ["index", "app", "env", "cluster", "instance", "sbom", "doc"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum Preset {
    /// Markdown to browse on GitHub, with Mermaid diagrams
    Markdown,
    /// Markdown pages with Starlight frontmatter
    Starlight,
}

/// How links between rendered files are written.
#[derive(Debug, Clone, Copy, PartialEq, Eq, clap::ValueEnum)]
pub enum LinkStyle {
    /// Relative paths to the rendered files, as GitHub and most viewers resolve them
    Files,
    /// Routes, `../envs/dev/` for `envs/dev/index.md`, as a site generator such as Starlight serves them
    Routes,
}

/// The route the output directory is served at, starting and ending with `/`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RouteBase(String);

impl FromStr for RouteBase {
    type Err = String;

    /// Accepts a path starting with `/`, and ends it with a single `/`.
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        if !value.starts_with('/') {
            return Err(format!("{value:?} does not start with `/`"));
        }
        Ok(Self(format!("{}/", value.trim_end_matches('/'))))
    }
}

impl fmt::Display for RouteBase {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

impl Preset {
    /// The link style the preset's target resolves.
    #[must_use]
    pub fn link_style(self) -> LinkStyle {
        match self {
            Self::Markdown => LinkStyle::Files,
            Self::Starlight => LinkStyle::Routes,
        }
    }
}

/// Where the templates come from: a builtin preset, or a directory of
/// `<kind>.<extension>.j2` files.
pub enum Templates {
    Preset(Preset),
    Dir(PathBuf),
}

/// Which pages a template set gets.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Planning {
    /// The presets' pages: an app with one instance shows it on its own
    /// page, an env gets a page only when there are several or it is
    /// documented, and the root `README.md` gets a guide page of its own.
    Compact,
    /// A page for every place, as a template directory expects.
    Every,
}

impl Planning {
    fn of(templates: &Templates) -> Self {
        match templates {
            Templates::Preset(_) => Self::Compact,
            Templates::Dir(_) => Self::Every,
        }
    }
}

/// Where the guide page of a root `README.md` lands, without its extension.
const GUIDE: &str = "guide";

pub struct Options<'a> {
    pub catalog: &'a Path,
    /// The layout roots of the repo platforms, in the model's order.
    pub platforms: &'a [PathBuf],
    pub templates: Templates,
    pub link_style: LinkStyle,
    /// With the `routes` style, links between pages are absolute routes under
    /// it instead of relative ones; the `files` style ignores it.
    pub route_base: Option<RouteBase>,
    pub out: &'a Path,
    /// Empty `out` before rendering into it.
    pub clean: bool,
    /// Where a repository file a document links to is read, as a URL with
    /// `{path}` in it; derived from the clusters' repositories when `None`.
    pub source_url: Option<&'a str>,
}

/// The repository a layout path is relative to: the repo catalogue, or a
/// repo platform by its index in the model.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Role {
    Catalog,
    Platform(usize),
}

impl Role {
    /// The role of the place a `Documentation` of the model documents.
    fn of(documentation: &Value) -> Self {
        documentation
            .get("repository")
            .and_then(Value::as_u64)
            .and_then(|index| usize::try_from(index).ok())
            .map_or(Self::Catalog, Self::Platform)
    }
}

/// What rendering needs to place pages and rewrite links, shared with the
/// template filters.
struct Site {
    style: LinkStyle,
    route_base: Option<RouteBase>,
    /// Page output paths, by kind and name.
    pages: BTreeMap<(String, String), String>,
    /// Output paths of the places that have a page, by role and layout directory.
    place_pages: BTreeMap<(Role, String), String>,
    /// Output paths of the `docs/` documents, by role and layout path.
    docs: BTreeMap<(Role, String), String>,
    /// Output paths of the `docs/` assets, by role and layout path.
    assets: BTreeMap<(Role, String), String>,
    /// Which layout file each planned output comes from, to refuse two
    /// files landing on one output.
    sources: BTreeMap<String, (Role, String)>,
    /// The outputs two layout files would land on.
    collisions: Vec<String>,
    /// The layout roots, to tell a repository file from a broken link.
    catalog: PathBuf,
    platforms: Vec<PathBuf>,
    /// Where each repository's files are read on their forge.
    forges: Forges,
    /// The same for each cluster on its own, by cluster name.
    cluster_forges: BTreeMap<String, (Option<Forge>, Option<Forge>)>,
    /// Links to repository files left relative for want of a forge.
    unlinked: AtomicUsize,
}

struct Page {
    kind: &'static str,
    output: String,
    context: Map<String, Value>,
}

/// Renders the documentation of `model` into `options.out`, and returns the
/// files written, relative to it.
///
/// # Errors
///
/// When `out` is not empty and `clean` is not set, when it holds a layout
/// root or sits where the layout reads files, when two documentation files
/// would render to one output, when a template is invalid or fails to
/// render, or when a file cannot be read or written.
pub fn render(model: &Export, options: &Options) -> Result<Vec<PathBuf>> {
    let sources = template_sources(&options.templates)?;
    let extensions = extensions(&sources)?;
    let roots: Vec<&Path> = std::iter::once(options.catalog)
        .chain(options.platforms.iter().map(PathBuf::as_path))
        .collect();
    output::check(options.out, &roots, options.clean)?;
    let mut json = serde_json::to_value(model)?;
    let mut site = Site {
        style: options.link_style,
        route_base: options.route_base.clone(),
        pages: BTreeMap::new(),
        place_pages: BTreeMap::new(),
        docs: BTreeMap::new(),
        assets: BTreeMap::new(),
        sources: BTreeMap::new(),
        collisions: Vec::new(),
        catalog: options.catalog.to_owned(),
        platforms: options.platforms.to_owned(),
        forges: forges(model, options.source_url),
        cluster_forges: cluster_forges(model, options.source_url),
        unlinked: AtomicUsize::new(0),
    };
    let planning = Planning::of(&options.templates);
    plan_documentation(&mut json, &extensions, planning, &mut site);
    if !site.collisions.is_empty() {
        bail!(
            "two documentation files would render to one output: {}",
            site.collisions.join("; ")
        );
    }
    let pages = plan_pages(&json, &extensions, planning, &mut site);
    let site = Arc::new(site);
    let env = environment(&sources, &site, &json)?;
    output::prepare(options.out, options.clean)?;
    let mut written = Vec::new();
    let model = Template::from(Serde(&json));
    for page in pages {
        let name = sources.page_template(page.kind);
        let content = match name {
            Some(name) => {
                let page_context = Template::from(Serde(&page.context));
                let ctx = minijinja::context! { model => model.clone(), ..page_context };
                env.get_template(&name)?
                    .render(ctx)
                    .with_context(|| format!("cannot render {} with {name}", page.output))?
            }
            None if page.kind == "doc" => passthrough(&page, &site)?,
            None => continue,
        };
        output::write(options.out, &page.output, &content)?;
        written.push(PathBuf::from(&page.output));
    }
    for ((role, path), output) in &site.assets {
        let root = site.root(*role);
        let target = options.out.join(output);
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).with_context(|| unwritable(parent))?;
        }
        fs::copy(root.join(path), &target).with_context(|| unwritable(&target))?;
        written.push(PathBuf::from(output));
    }
    let unlinked = site.unlinked.load(Ordering::Relaxed);
    if unlinked > 0 {
        warn!(
            unlinked,
            "links to repository files left relative: no forge for their repository; pass --source-url"
        );
    }
    written.sort();
    debug!(count = written.len(), out = %options.out.display(), "documentation rendered");
    Ok(written)
}

/// The template sources, by name, and which one renders each kind of page.
struct Sources {
    templates: Vec<(String, String)>,
    /// The template of each kind, by kind.
    kinds: BTreeMap<String, String>,
}

impl Sources {
    fn page_template(&self, kind: &str) -> Option<String> {
        self.kinds.get(kind).cloned()
    }
}

fn template_sources(templates: &Templates) -> Result<Sources> {
    match templates {
        Templates::Preset(preset) => Ok(preset_sources(*preset)),
        Templates::Dir(dir) => dir_sources(dir),
    }
}

fn preset_sources(preset: Preset) -> Sources {
    macro_rules! embedded {
        ($($path:literal),* $(,)?) => {
            vec![$(($path.to_owned(), include_str!(concat!("presets/", $path)).to_owned())),*]
        };
    }
    let templates = embedded![
        "markdown/index.md.j2",
        "markdown/app.md.j2",
        "markdown/env.md.j2",
        "markdown/cluster.md.j2",
        "markdown/instance.md.j2",
        "markdown/sbom.md.j2",
        "markdown/macros.j2",
        "starlight/index.md.j2",
        "starlight/app.md.j2",
        "starlight/env.md.j2",
        "starlight/cluster.md.j2",
        "starlight/instance.md.j2",
        "starlight/sbom.md.j2",
        "starlight/doc.md.j2",
        "starlight/macros.j2",
    ];
    let prefix = match preset {
        Preset::Markdown => "markdown/",
        Preset::Starlight => "starlight/",
    };
    let kinds = templates
        .iter()
        .filter_map(|(name, _)| {
            let kind = name.strip_prefix(prefix)?.split('.').next()?;
            KINDS
                .contains(&kind)
                .then(|| (kind.to_owned(), name.clone()))
        })
        .collect();
    Sources { templates, kinds }
}

/// Every `*.j2` file under `dir`, named by its path relative to it, so that
/// templates can include and extend one another. Only those directly in
/// `dir` and named after a kind render pages.
fn dir_sources(dir: &Path) -> Result<Sources> {
    if !is_dir(dir)? {
        bail!("{} is not a directory", dir.display());
    }
    let mut templates = Vec::new();
    collect_templates(dir, dir, &mut templates)?;
    let mut kinds = BTreeMap::new();
    for (name, _) in &templates {
        if name.contains('/') {
            continue;
        }
        let kind = name.split('.').next().unwrap_or_default();
        if KINDS.contains(&kind)
            && let Some(previous) = kinds.insert(kind.to_owned(), name.clone())
        {
            bail!("two templates render the {kind} pages: {previous} and {name}");
        }
    }
    if kinds.is_empty() {
        bail!(
            "{} holds no page template: expected one of {}, as `<kind>.<extension>.j2`",
            dir.display(),
            KINDS.join(", ")
        );
    }
    Ok(Sources { templates, kinds })
}

fn collect_templates(root: &Path, dir: &Path, out: &mut Vec<(String, String)>) -> Result<()> {
    for entry in entries(dir)? {
        let path = entry.path();
        if is_dir(&path)? {
            collect_templates(root, &path, out)?;
        } else if path.extension().is_some_and(|ext| ext == "j2") {
            let source = fs::read_to_string(&path).with_context(|| unreadable(&path))?;
            out.push((relative(root, &path), source));
        }
    }
    out.sort();
    Ok(())
}

/// The output extension of each kind: the part of its template name
/// between the kind and `.j2`. Documents without a template stay `.md`.
fn extensions(sources: &Sources) -> Result<BTreeMap<String, String>> {
    let mut extensions = BTreeMap::new();
    for (kind, name) in &sources.kinds {
        let file = name.rsplit('/').next().unwrap_or(name);
        let ext = file
            .strip_prefix(&format!("{kind}."))
            .and_then(|rest| rest.strip_suffix(".j2"))
            .filter(|ext| !ext.is_empty() && !ext.contains('/'))
            .with_context(|| format!("template {name} has no output extension, as {kind}.md.j2"))?;
        extensions.insert(kind.clone(), ext.to_owned());
    }
    extensions
        .entry("doc".to_owned())
        .or_insert_with(|| "md".to_owned());
    Ok(extensions)
}

/// Where a file of the layout lands in the output: a platform's as it is,
/// the catalogue's under `catalog/`.
fn mirror(role: Role, path: &str) -> String {
    match role {
        Role::Catalog => format!("catalog/{path}"),
        Role::Platform(_) => path.to_owned(),
    }
}

/// Where the guide page of a layout root's `README.md` lands: the first
/// repo platform's at `guide`, the next ones' numbered from 2.
fn guide_output(role: Role, doc_ext: &str) -> String {
    match role {
        Role::Platform(index) if index > 0 => format!("{GUIDE}-{}.{doc_ext}", index + 1),
        _ => mirror(role, &format!("{GUIDE}.{doc_ext}")),
    }
}

fn with_extension(path: &str, ext: &str) -> String {
    match path.rsplit_once('.') {
        Some((stem, _)) if !stem.ends_with('/') => format!("{stem}.{ext}"),
        _ => format!("{path}.{ext}"),
    }
}

/// Annotates every document of the model with its `role`, `repository`,
/// `title`, `source` and the `output` path of its page, and records the
/// documents and assets.
fn plan_documentation(
    json: &mut Value,
    extensions: &BTreeMap<String, String>,
    planning: Planning,
    site: &mut Site,
) {
    let doc_ext = &extensions["doc"];
    let mut places: Vec<&mut Value> = Vec::new();
    collect_documentation(json, &mut places);
    for documentation in places {
        annotate_documentation(documentation, doc_ext, site);
    }
    for cluster in members(json, "/platform/clusters") {
        let role = Role::of(cluster);
        if let Some(bootstrap) = cluster.get_mut("bootstrap").filter(|b| b.is_object()) {
            let output = document_output(bootstrap, role, doc_ext);
            plan_document(bootstrap, role, &output, site);
        }
    }
    if planning == Planning::Compact {
        let Some(object) = json.as_object_mut() else {
            return;
        };
        let mut roots: Vec<&mut Value> = Vec::new();
        for (key, value) in object.iter_mut() {
            match (key.as_str(), value.get_mut("documentation")) {
                ("platform", Some(Value::Array(items))) => roots.extend(items.iter_mut()),
                ("catalog", Some(documentation)) if documentation.is_object() => {
                    roots.push(documentation);
                }
                _ => {}
            }
        }
        for documentation in roots {
            let role = Role::of(documentation);
            if let Some(readme) = documentation.get_mut("readme").filter(|r| r.is_object()) {
                plan_document(readme, role, &guide_output(role, doc_ext), site);
            }
        }
    }
}

/// Every `Documentation` of the model: an object with `readme`, `docs` and
/// `assets`.
fn collect_documentation<'a>(value: &'a mut Value, out: &mut Vec<&'a mut Value>) {
    match value {
        Value::Object(object)
            if ["readme", "docs", "assets"]
                .iter()
                .all(|key| object.contains_key(*key)) =>
        {
            out.push(value);
        }
        Value::Object(object) => {
            for child in object.values_mut() {
                collect_documentation(child, out);
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_documentation(item, out);
            }
        }
        _ => {}
    }
}

fn members<'a>(json: &'a mut Value, pointer: &str) -> impl Iterator<Item = &'a mut Value> {
    members_of(json.pointer_mut(pointer))
}

fn members_of(value: Option<&mut Value>) -> impl Iterator<Item = &mut Value> {
    value
        .and_then(Value::as_object_mut)
        .into_iter()
        .flat_map(|object| object.values_mut())
}

fn annotate_documentation(documentation: &mut Value, doc_ext: &str, site: &mut Site) {
    let role = Role::of(documentation);
    if let Some(readme) = documentation.get_mut("readme") {
        annotate_document(readme, role, None, site);
    }
    for doc in documentation
        .get_mut("docs")
        .and_then(Value::as_array_mut)
        .into_iter()
        .flatten()
    {
        let output = document_output(doc, role, doc_ext);
        plan_document(doc, role, &output, site);
    }
    for asset in documentation
        .get("assets")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
    {
        let output = mirror(role, asset);
        site.claim(role, asset, &output);
        site.assets.insert((role, asset.to_owned()), output);
    }
}

/// The output path of a document with a page of its own: its layout path,
/// mirrored, with the documents' extension.
fn document_output(doc: &Value, role: Role, doc_ext: &str) -> String {
    let path = doc.get("path").and_then(Value::as_str).unwrap_or_default();
    with_extension(&mirror(role, path), doc_ext)
}

/// Gives the document a page at `output`, where links to its file lead.
fn plan_document(doc: &mut Value, role: Role, output: &str, site: &mut Site) {
    if let Some(path) = doc.get("path").and_then(Value::as_str) {
        site.claim(role, path, output);
        site.docs.insert((role, path.to_owned()), output.to_owned());
    }
    annotate_document(doc, role, Some(output.to_owned()), site);
}

fn annotate_document(doc: &mut Value, role: Role, output: Option<String>, site: &Site) {
    let Some(object) = doc.as_object_mut() else {
        return;
    };
    let content = object
        .get("content")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let title = first_heading(content).or_else(|| {
        object
            .get("path")
            .and_then(Value::as_str)
            .and_then(|path| Path::new(path).file_stem())
            .map(|stem| stem.to_string_lossy().into_owned())
    });
    let source = object
        .get("path")
        .and_then(Value::as_str)
        .and_then(|path| Some(site.forge(role)?.link(path, false)));
    let (name, repository) = match role {
        Role::Catalog => ("catalog", Value::Null),
        Role::Platform(index) => ("platform", Value::from(index)),
    };
    object.insert("role".to_owned(), Value::from(name));
    object.insert("repository".to_owned(), repository);
    object.insert("source".to_owned(), source.map_or(Value::Null, Value::from));
    object.insert("title".to_owned(), title.map_or(Value::Null, Value::from));
    object.insert("output".to_owned(), output.map_or(Value::Null, Value::from));
}

/// The text of the first level-one ATX heading outside code fences.
fn first_heading(content: &str) -> Option<String> {
    let mut fenced = false;
    for line in content.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fenced = !fenced;
        } else if !fenced && let Some(title) = trimmed.strip_prefix("# ") {
            return Some(title.trim().to_owned());
        }
    }
    None
}

/// Collects the pages to render and records where each lands.
struct Planner<'a> {
    extensions: &'a BTreeMap<String, String>,
    site: &'a mut Site,
    pages: Vec<Page>,
}

impl Planner<'_> {
    /// Plans the page of `kind` named `name` at `dir`, unless no template
    /// renders that kind; `places` are the layout directories it documents.
    fn add(
        &mut self,
        kind: &'static str,
        name: &str,
        dir: &str,
        places: Vec<(Role, String)>,
        title: String,
        object: Option<(&str, Value)>,
    ) {
        let Some(ext) = self.extensions.get(kind) else {
            return;
        };
        let output = if dir.is_empty() {
            format!("index.{ext}")
        } else {
            format!("{dir}/index.{ext}")
        };
        self.site
            .pages
            .insert((kind.to_owned(), name.to_owned()), output.clone());
        for place in places {
            self.site.place_pages.insert(place, output.clone());
        }
        let mut context = page_context(kind, &output, Value::from(title));
        if let Some((key, value)) = object {
            context.insert(key.to_owned(), value);
        }
        self.pages.push(Page {
            kind,
            output,
            context,
        });
    }
}

impl Planner<'_> {
    /// Sends the links to the `kind` page `name`, and to the layout
    /// directories `places`, to the page of `target` named `target_name`,
    /// which shows it; nothing when that page is not rendered.
    fn alias(
        &mut self,
        kind: &str,
        name: &str,
        target: &str,
        target_name: &str,
        places: &[(Role, String)],
    ) {
        let Some(output) = self
            .site
            .pages
            .get(&(target.to_owned(), target_name.to_owned()))
            .cloned()
        else {
            return;
        };
        for place in places {
            self.site.place_pages.insert(place.clone(), output.clone());
        }
        self.site
            .pages
            .insert((kind.to_owned(), name.to_owned()), output);
    }
}

fn page_context(kind: &str, output: &str, title: Value) -> Map<String, Value> {
    let mut page = Map::new();
    page.insert("kind".to_owned(), Value::from(kind));
    page.insert("output".to_owned(), Value::from(output));
    page.insert("title".to_owned(), title);
    let mut context = Map::new();
    context.insert("page".to_owned(), Value::Object(page));
    context
}

/// The `Documentation` objects of a place: one, or one per repo platform.
fn documentations(documentation: Option<&Value>) -> Vec<&Value> {
    match documentation {
        Some(Value::Array(items)) => items.iter().collect(),
        Some(documentation) => vec![documentation],
        None => Vec::new(),
    }
}

/// Whether a place has a `README.md` or a `docs/` document.
fn documented(documentation: Option<&Value>) -> bool {
    documentations(documentation).into_iter().any(|d| {
        d.get("readme").is_some_and(|r| !r.is_null())
            || d.get("docs")
                .and_then(Value::as_array)
                .is_some_and(|docs| !docs.is_empty())
    })
}

fn instance_count(json: &Value, app: &str) -> usize {
    json.pointer(&format!("/catalog/apps/{}/instances", pointer_token(app)))
        .and_then(Value::as_array)
        .map_or(0, Vec::len)
}

/// The title of a place's page: the first heading of its first `README.md`
/// that has one, if any.
fn readme_title(documentation: Option<&Value>) -> Option<String> {
    documentations(documentation)
        .into_iter()
        .find_map(|d| d.pointer("/readme/title").and_then(Value::as_str))
        .map(ToOwned::to_owned)
}

fn plan_pages(
    json: &Value,
    extensions: &BTreeMap<String, String>,
    planning: Planning,
    site: &mut Site,
) -> Vec<Page> {
    let mut planner = Planner {
        extensions,
        site,
        pages: Vec::new(),
    };
    let platforms: Vec<Role> = (0..json
        .pointer("/platform/documentation")
        .and_then(Value::as_array)
        .map_or(0, Vec::len))
        .map(Role::Platform)
        .collect();
    let index_title = readme_title(json.pointer("/platform/documentation"))
        .unwrap_or_else(|| "GitOps layout".to_owned());
    planner.add(
        "index",
        "",
        "",
        platforms
            .iter()
            .map(|role| (*role, String::new()))
            .collect(),
        index_title,
        None,
    );
    for (kind, pointer, prefix, layout_prefix) in [
        ("app", "/catalog/apps", "catalog/apps", "apps"),
        ("env", "/platform/envs", "envs", "envs"),
        ("cluster", "/platform/clusters", "clusters", "clusters"),
    ] {
        let entries = object_entries(json, pointer);
        let several = entries.len() > 1;
        for (name, value) in entries {
            if kind == "env"
                && planning == Planning::Compact
                && !several
                && !documented(value.get("documentation"))
            {
                planner.alias("env", &name, "index", "", &[]);
                continue;
            }
            let title = readme_title(value.get("documentation")).unwrap_or_else(|| name.clone());
            let place = format!("{layout_prefix}/{name}");
            let places = match kind {
                "app" => vec![(Role::Catalog, place)],
                "env" => platforms
                    .iter()
                    .map(|role| (*role, place.clone()))
                    .collect(),
                _ => vec![(Role::of(&value), place)],
            };
            planner.add(
                kind,
                &name,
                &format!("{prefix}/{name}"),
                places,
                title,
                Some((kind, named(&value, "name", &name))),
            );
        }
    }
    plan_sbom_pages(&mut planner, json);
    for (id, instance) in object_entries(json, "/instances") {
        let field = |key: &str| {
            instance
                .get(key)
                .and_then(Value::as_str)
                .unwrap_or_default()
        };
        let (cluster, env, app) = (field("cluster"), field("env"), field("app"));
        let role = json
            .pointer(&format!("/platform/clusters/{}", pointer_token(cluster)))
            .map_or(Role::Catalog, Role::of);
        let instances = format!("clusters/{cluster}/envs/{env}/apps/{app}");
        let dir = format!("{instances}/{}", field("instance"));
        if planning == Planning::Compact && instance_count(json, app) == 1 {
            // Its only instance is all the app runs: every level directory
            // of it documents the app.
            let places = [
                format!("envs/{env}/apps/{app}"),
                format!("clusters/{cluster}/apps/{app}"),
                instances,
                dir,
            ]
            .map(|place| (role, place));
            planner.alias("instance", &id, "app", app, &places);
            continue;
        }
        planner.add(
            "instance",
            &id,
            &dir,
            vec![(role, dir.clone())],
            id.clone(),
            Some(("instance", named(&instance, "id", &id))),
        );
    }
    let mut pages = planner.pages;
    pages.extend(doc_pages(json));
    pages
}

/// A page per document planned one, once each, at the output path it was
/// annotated with.
fn doc_pages(json: &Value) -> Vec<Page> {
    let docs: BTreeMap<String, Value> = all_documents(json)
        .into_iter()
        .filter_map(|doc| Some((doc.get("output")?.as_str()?.to_owned(), doc)))
        .collect();
    docs.into_iter()
        .map(|(output, doc)| {
            let title = doc.get("title").cloned().unwrap_or(Value::Null);
            let mut context = page_context("doc", &output, title);
            context.insert("doc".to_owned(), doc);
            Page {
                kind: "doc",
                output,
                context,
            }
        })
        .collect()
}

/// The SBOM page of each cluster the inventory holds.
fn plan_sbom_pages(planner: &mut Planner, json: &Value) {
    for (name, cluster) in object_entries(json, "/platform/clusters") {
        if cluster.get("sbom").is_none_or(Value::is_null) {
            continue;
        }
        planner.add(
            "sbom",
            &name,
            &format!("clusters/{name}/sbom"),
            Vec::new(),
            format!("SBOM of {name}"),
            Some(("cluster", named(&cluster, "name", &name))),
        );
    }
}

fn object_entries(json: &Value, pointer: &str) -> Vec<(String, Value)> {
    json.pointer(pointer)
        .and_then(Value::as_object)
        .map(|object| object.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
        .unwrap_or_default()
}

fn named(value: &Value, key: &str, name: &str) -> Value {
    let mut value = value.clone();
    if let Some(object) = value.as_object_mut() {
        object.insert(key.to_owned(), Value::from(name));
    }
    value
}

/// Every `docs/` document of the model, once annotated.
fn all_documents(json: &Value) -> Vec<Value> {
    let mut documents = Vec::new();
    collect_documents(json, &mut documents);
    documents
}

fn collect_documents(value: &Value, out: &mut Vec<Value>) {
    match value {
        Value::Object(object) => {
            if object.get("output").is_some_and(Value::is_string) && object.contains_key("content")
            {
                out.push(value.clone());
                return;
            }
            for child in object.values() {
                collect_documents(child, out);
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_documents(item, out);
            }
        }
        _ => {}
    }
}

fn environment(sources: &Sources, site: &Arc<Site>, json: &Value) -> Result<Environment<'static>> {
    let mut env = Environment::new();
    env.set_undefined_behavior(UndefinedBehavior::SemiStrict);
    env.set_syntax(
        SyntaxConfig::builder()
            .trim_blocks(true)
            .lstrip_blocks(true)
            .keep_trailing_newline(true)
            .build()?,
    );
    for (name, source) in &sources.templates {
        env.add_template_owned(name.clone(), source.clone())
            .with_context(|| format!("invalid template {name}"))?;
    }
    let markdown_site = Arc::clone(site);
    env.add_filter(
        "markdown",
        move |state: &State, doc: Template, kwargs: Kwargs| -> Result<String, Error> {
            markdown_filter(state, &doc, &kwargs, &markdown_site)
        },
    );
    let link_site = Arc::clone(site);
    env.add_function(
        "link",
        move |state: &State, kind: String, name: Option<String>| -> Result<String, Error> {
            let name = name.unwrap_or_default();
            let target = link_site
                .pages
                .get(&(kind.clone(), name.clone()))
                .ok_or_else(|| {
                    Error::new(
                        ErrorKind::InvalidOperation,
                        format!("no {kind} page named {name:?}"),
                    )
                })?;
            Ok(link_site.link(&current_output(state)?, target, true))
        },
    );
    let href_site = Arc::clone(site);
    env.add_filter(
        "href",
        move |state: &State, doc: Template| -> Result<String, Error> {
            let target = doc
                .get_attr("output")?
                .as_str()
                .map(ToOwned::to_owned)
                .ok_or_else(|| {
                    Error::new(
                        ErrorKind::InvalidOperation,
                        "this document has no page of its own",
                    )
                })?;
            Ok(href_site.link(&current_output(state)?, &target, true))
        },
    );
    let source_site = Arc::clone(site);
    env.add_function(
        "source_url",
        move |cluster: String, role: String, path: String| -> Result<Template, Error> {
            Ok(source_site
                .source_url(&cluster, &role, &path)?
                .map_or_else(|| Template::from(()), Template::from))
        },
    );
    let instances = Arc::new(json.get("instances").cloned().unwrap_or_default());
    let apps = Arc::new(json.pointer("/catalog/apps").cloned().unwrap_or_default());
    env.add_function("levels", move |id: String| -> Result<Template, Error> {
        let instance = instances.get(&id).ok_or_else(|| {
            Error::new(
                ErrorKind::InvalidOperation,
                format!("no instance named {id:?}"),
            )
        })?;
        let app = instance
            .get("app")
            .and_then(Value::as_str)
            .and_then(|app| apps.get(app))
            .unwrap_or(&Value::Null);
        Ok(Template::from(Serde(levels(instance, app))))
    });
    env.add_filter("node_id", |id: String| -> String {
        id.chars()
            .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
            .collect()
    });
    env.add_filter("yaml", |value: Template| -> Result<String, Error> {
        serde_yaml_ng::to_string(&value)
            .map(|yaml| yaml.trim_end().to_owned())
            .map_err(|error| Error::new(ErrorKind::InvalidOperation, error.to_string()))
    });
    Ok(env)
}

fn current_output(state: &State) -> Result<String, Error> {
    state
        .lookup("page")
        .and_then(|page| page.get_attr("output").ok())
        .and_then(|output| output.as_str().map(ToOwned::to_owned))
        .ok_or_else(|| Error::new(ErrorKind::InvalidOperation, "no current page"))
}

/// The content of a document, its relative links rewritten for the current
/// page; with `strip_title`, without its first level-one heading; with
/// `shift`, its headings that many levels lower; with `lead`, only the text
/// before its first remaining heading.
fn markdown_filter(
    state: &State,
    doc: &Template,
    kwargs: &Kwargs,
    site: &Site,
) -> Result<String, Error> {
    let strip_title: bool = kwargs.get::<Option<bool>>("strip_title")?.unwrap_or(false);
    let shift: usize = kwargs.get::<Option<usize>>("shift")?.unwrap_or(0);
    let lead: bool = kwargs.get::<Option<bool>>("lead")?.unwrap_or(false);
    kwargs.assert_all_used()?;
    let text = |key: &str| -> Result<String, Error> {
        Ok(doc
            .get_attr(key)?
            .as_str()
            .map(ToOwned::to_owned)
            .unwrap_or_default())
    };
    let (content, path) = (text("content")?, text("path")?);
    let role = match doc.get_attr("repository")?.as_usize() {
        Some(index) => Role::Platform(index),
        None => Role::Catalog,
    };
    let page = current_output(state)?;
    let content = rewrite_links(&content, &path, role, &page, site);
    let content = headings(&content, strip_title, shift);
    Ok(if lead {
        before_heading(&content)
    } else {
        content
    })
}

/// A Markdown link whose text, in backticks or not, may be its own target.
static SELF_LINK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\[(`?)([^\[\]`\n]+)(`?)\]\(\s*<?([^)\s>]+)>?\s*\)").expect("valid regex")
});

/// Shortens to the file name the text of the relative links that spell out
/// their own target: the path, relative to the document, means nothing on
/// the page it is rendered into.
fn name_self_links(content: &str) -> String {
    SELF_LINK
        .replace_all(content, |captures: &Captures| {
            let whole = captures.get(0).expect("match").as_str();
            let (open, text, close, target) =
                (&captures[1], &captures[2], &captures[3], &captures[4]);
            if open != close || text != target || !is_relative(target) {
                return whole.to_owned();
            }
            let file = target.split(['#', '?']).next().unwrap_or_default();
            let name = file
                .trim_end_matches('/')
                .rsplit('/')
                .next()
                .unwrap_or(file);
            if name.is_empty() || name == "." || name == ".." {
                return whole.to_owned();
            }
            let slash = if file.ends_with('/') { "/" } else { "" };
            format!(
                "[{open}{name}{slash}{close}]{}",
                &whole[1 + open.len() + text.len() + close.len() + 1..]
            )
        })
        .into_owned()
}

fn is_relative(target: &str) -> bool {
    !target.is_empty() && !target.starts_with(['/', '#']) && !target.contains(':')
}

fn rewrite_links(content: &str, path: &str, role: Role, page: &str, site: &Site) -> String {
    let base = Path::new(path).parent().unwrap_or(Path::new(""));
    let content = name_self_links(content);
    REFERENCE
        .replace_all(&content, |captures: &Captures| {
            let whole = captures.get(0).expect("match");
            let Some(target) = captures.get(1).or_else(|| captures.get(2)) else {
                return whole.as_str().to_owned();
            };
            let raw = target.as_str();
            let (file, suffix) = raw
                .find(['#', '?'])
                .map_or((raw, ""), |index| raw.split_at(index));
            if file.is_empty() || file.starts_with('/') || file.contains(':') {
                return whole.as_str().to_owned();
            }
            let layout = layout_path(&base.join(file));
            let link = if let Some((output, is_page)) = output_of(site, role, &layout) {
                format!("{}{suffix}", site.link(page, &output, is_page))
            } else if let Some(url) = site.source_link(role, &layout) {
                format!("{url}{suffix}")
            } else {
                return whole.as_str().to_owned();
            };
            let start = target.start() - whole.start();
            let end = target.end() - whole.start();
            let text = whole.as_str();
            format!("{}{link}{}", &text[..start], &text[end..])
        })
        .into_owned()
}

fn layout_path(path: &Path) -> String {
    normalise(path)
        .components()
        .filter_map(|c| match c {
            Component::Normal(part) => Some(part.to_string_lossy().into_owned()),
            _ => None,
        })
        .collect::<Vec<_>>()
        .join("/")
}

/// Where the layout file `path` of `role` lands in the output, if anywhere,
/// and whether it is a page.
fn output_of(site: &Site, role: Role, path: &str) -> Option<(String, bool)> {
    if let Some(output) = site.docs.get(&(role, path.to_owned())) {
        return Some((output.clone(), true));
    }
    if let Some(output) = site.assets.get(&(role, path.to_owned())) {
        return Some((output.clone(), false));
    }
    let dir = path.strip_suffix("README.md")?.trim_end_matches('/');
    site.place_pages
        .get(&(role, dir.to_owned()))
        .map(|output| (output.clone(), true))
}

impl Site {
    /// The forge URL of the file or directory `path` of the layout of
    /// `role`, when it exists there; `None` for a broken link, or a file of a
    /// repository with no forge known.
    fn source_link(&self, role: Role, path: &str) -> Option<String> {
        let target = self.root(role).join(path);
        if path.is_empty() || !target.exists() {
            return None;
        }
        let Some(forge) = self.forge(role) else {
            self.unlinked.fetch_add(1, Ordering::Relaxed);
            return None;
        };
        Some(forge.link(path, target.is_dir()))
    }

    /// The layout root of `role`.
    fn root(&self, role: Role) -> &Path {
        match role {
            Role::Catalog => &self.catalog,
            Role::Platform(index) => self
                .platforms
                .get(index)
                .map_or(Path::new(""), PathBuf::as_path),
        }
    }

    /// Where the files of `role` are read on their forge.
    fn forge(&self, role: Role) -> Option<&Forge> {
        match role {
            Role::Catalog => self.forges.catalog.as_ref(),
            Role::Platform(index) => self.forges.platforms.get(index)?.as_ref(),
        }
    }

    /// Records that the layout file `path` of `role` lands on `output`, and
    /// a collision when another one already does.
    fn claim(&mut self, role: Role, path: &str, output: &str) {
        match self.sources.get(output) {
            Some(claimed) if *claimed != (role, path.to_owned()) => {
                let (other_role, other_path) = claimed.clone();
                self.collisions.push(format!(
                    "{} and {} to {output}",
                    self.root(other_role).join(other_path).display(),
                    self.root(role).join(path).display()
                ));
            }
            Some(_) => {}
            None => {
                self.sources
                    .insert(output.to_owned(), (role, path.to_owned()));
            }
        }
    }

    /// The forge URL of `path`, a directory when it ends with `/` or is the
    /// layout root, in the repository `cluster` reads `role` from; `None`
    /// when that repository has no known forge.
    fn source_url(&self, cluster: &str, role: &str, path: &str) -> Result<Option<String>, Error> {
        let invalid = |message| Error::new(ErrorKind::InvalidOperation, message);
        let (catalog, platform) = self
            .cluster_forges
            .get(cluster)
            .ok_or_else(|| invalid(format!("no cluster named {cluster:?}")))?;
        let forge = match role {
            "catalog" => catalog,
            "platform" => platform,
            _ => {
                return Err(invalid(format!(
                    "no repository role named {role:?}: expected \"catalog\" or \"platform\""
                )));
            }
        };
        let directory = path.is_empty() || path.ends_with('/');
        Ok(forge
            .as_ref()
            .map(|forge| forge.link(path.trim_end_matches('/'), directory)))
    }

    /// The link from the page at `from` to the output file `to`, both
    /// relative to the output directory, in the site's link style.
    fn link(&self, from: &str, to: &str, to_page: bool) -> String {
        if self.style == LinkStyle::Routes && to_page {
            return match &self.route_base {
                Some(RouteBase(base)) => route(to)
                    .iter()
                    .fold(base.clone(), |link, part| format!("{link}{part}/")),
                None => relative_path(&route(from), &route(to), "/"),
            };
        }
        // Site generators resolve images from the Markdown file, not its route.
        let from = segments(from);
        relative_path(&from[..from.len().saturating_sub(1)], &segments(to), "")
    }
}

fn segments(path: &str) -> Vec<String> {
    path.split('/')
        .filter(|s| !s.is_empty())
        .map(ToOwned::to_owned)
        .collect()
}

/// The route a site generator serves a page at: its path without the
/// extension, without a final `index`, in lowercase.
fn route(page: &str) -> Vec<String> {
    let mut parts = segments(page);
    if let Some(last) = parts.pop() {
        let stem = last
            .rsplit_once('.')
            .map_or(last.as_str(), |(stem, _)| stem);
        if stem != "index" {
            parts.push(stem.to_owned());
        }
    }
    parts
        .iter()
        .map(|part| part.to_lowercase().replace(' ', "-"))
        .collect()
}

/// The relative path from the directory `from` to `to`, followed by `trail`.
fn relative_path(from: &[String], to: &[String], trail: &str) -> String {
    let common = from.iter().zip(to).take_while(|(a, b)| a == b).count();
    let mut parts: Vec<&str> = vec![".."; from.len() - common];
    parts.extend(to[common..].iter().map(String::as_str));
    if parts.is_empty() {
        return "./".to_owned();
    }
    format!("{}{trail}", parts.join("/"))
}

/// The text before the first ATX heading, outside code fences.
fn before_heading(content: &str) -> String {
    let mut fenced = false;
    let mut lines = Vec::new();
    for line in content.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fenced = !fenced;
        } else if !fenced && trimmed.starts_with('#') {
            break;
        }
        lines.push(line);
    }
    lines.join("\n").trim_matches('\n').to_owned()
}

/// Drops the first level-one heading when `strip_title`, and lowers every
/// ATX heading by `shift` levels, outside code fences.
fn headings(content: &str, strip_title: bool, shift: usize) -> String {
    let mut fenced = false;
    let mut stripped = !strip_title;
    let mut lines = Vec::new();
    for line in content.lines() {
        let trimmed = line.trim_start();
        if trimmed.starts_with("```") || trimmed.starts_with("~~~") {
            fenced = !fenced;
            lines.push(line.to_owned());
            continue;
        }
        if !fenced && !stripped && trimmed.starts_with("# ") {
            stripped = true;
            continue;
        }
        if !fenced && shift > 0 && trimmed.starts_with('#') {
            let level = trimmed.chars().take_while(|c| *c == '#').count();
            if trimmed[level..].starts_with(' ') {
                lines.push(format!(
                    "{}{trimmed}",
                    "#".repeat(shift.min(6 - level.min(6)))
                ));
                continue;
            }
        }
        lines.push(line.to_owned());
    }
    let text = lines.join("\n");
    text.trim_matches('\n').to_owned()
}

/// A document page without a template: its content, links rewritten.
fn passthrough(page: &Page, site: &Site) -> Result<String> {
    let doc = page
        .context
        .get("doc")
        .context("document page without document")?;
    let text = |key: &str| doc.get(key).and_then(Value::as_str).unwrap_or_default();
    Ok(rewrite_links(
        text("content"),
        text("path"),
        Role::of(doc),
        &page.output,
        site,
    ))
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use super::{
        Forge, Forges, LinkStyle, RouteBase, Site, before_heading, first_heading, headings,
        name_self_links,
    };
    use crate::docs::model::Repo;

    fn site(style: LinkStyle) -> Site {
        Site {
            style,
            route_base: None,
            pages: BTreeMap::new(),
            place_pages: BTreeMap::new(),
            docs: BTreeMap::new(),
            assets: BTreeMap::new(),
            sources: BTreeMap::new(),
            collisions: Vec::new(),
            catalog: std::path::PathBuf::new(),
            platforms: Vec::new(),
            forges: Forges::default(),
            cluster_forges: BTreeMap::new(),
            unlinked: std::sync::atomic::AtomicUsize::new(0),
        }
    }

    fn site_with_a_cluster(url: &str, path: &str) -> Site {
        let repo = Repo {
            url: url.to_owned(),
            revision: "HEAD".to_owned(),
            path: path.to_owned(),
        };
        let mut site = site(LinkStyle::Files);
        site.cluster_forges
            .insert("lab".to_owned(), (None, Forge::from_clusters([&repo])));
        site
    }

    #[test]
    fn names_by_its_file_a_link_that_spells_out_its_own_path() {
        for (from, to) in [
            ("[`../a/b.yaml`](../a/b.yaml)", "[`b.yaml`](../a/b.yaml)"),
            (
                "[../a/b.yaml]( <../a/b.yaml> )",
                "[b.yaml]( <../a/b.yaml> )",
            ),
            ("[`../../apps/x/`](../../apps/x/)", "[`x/`](../../apps/x/)"),
            ("[`b.md#c`](b.md#c)", "[`b.md`](b.md#c)"),
            ("[the file](../a/b.yaml)", "[the file](../a/b.yaml)"),
            ("[`a/`](../../a/)", "[`a/`](../../a/)"),
            (
                "[https://x.io/a](https://x.io/a)",
                "[https://x.io/a](https://x.io/a)",
            ),
            ("[`..`](..)", "[`..`](..)"),
        ] {
            assert_eq!(name_self_links(from), to, "{from}");
        }
    }

    #[test]
    fn links_a_source_file_or_directory_under_the_layout_root() {
        let site = site_with_a_cluster("git@github.com:org/repo.git", "gitops");
        for (path, url) in [
            (
                "clusters/lab/cluster.yaml",
                "https://github.com/org/repo/blob/HEAD/gitops/clusters/lab/cluster.yaml",
            ),
            (
                "clusters/lab/",
                "https://github.com/org/repo/tree/HEAD/gitops/clusters/lab",
            ),
            ("", "https://github.com/org/repo/tree/HEAD/gitops"),
            ("/", "https://github.com/org/repo/tree/HEAD/gitops"),
        ] {
            let found = site.source_url("lab", "platform", path).unwrap();
            assert_eq!(found.as_deref(), Some(url), "{path:?}");
        }
    }

    #[test]
    fn links_the_root_of_a_repository_that_is_the_layout_root() {
        let site = site_with_a_cluster("https://github.com/org/repo", "");
        assert_eq!(
            site.source_url("lab", "platform", "").unwrap().as_deref(),
            Some("https://github.com/org/repo/tree/HEAD/")
        );
    }

    #[test]
    fn gives_no_source_url_without_a_known_forge() {
        let site = site_with_a_cluster("https://git.example.com/org/repo", "");
        assert_eq!(site.source_url("lab", "platform", "a.md").unwrap(), None);
    }

    #[test]
    fn names_an_unknown_cluster_or_role() {
        let site = site_with_a_cluster("https://github.com/org/repo", "");
        for (cluster, role, name) in [("edge", "platform", "edge"), ("lab", "infra", "infra")] {
            let error = site.source_url(cluster, role, "a.md").unwrap_err();
            assert!(error.to_string().contains(name), "{error}");
        }
    }

    #[test]
    fn links_to_files() {
        let site = site(LinkStyle::Files);
        assert_eq!(
            site.link("index.md", "envs/dev/index.md", true),
            "envs/dev/index.md"
        );
        assert_eq!(
            site.link(
                "clusters/a/envs/dev/apps/x/i/index.md",
                "catalog/apps/x/index.md",
                true
            ),
            "../../../../../../../catalog/apps/x/index.md"
        );
        assert_eq!(
            site.link(
                "catalog/apps/x/index.md",
                "catalog/apps/x/docs/a.png",
                false
            ),
            "docs/a.png"
        );
    }

    #[test]
    fn links_to_routes() {
        let site = site(LinkStyle::Routes);
        assert_eq!(
            site.link("index.md", "envs/dev/index.md", true),
            "envs/dev/"
        );
        assert_eq!(
            site.link(
                "catalog/apps/x/docs/Guide.md",
                "catalog/apps/x/index.md",
                true
            ),
            "../../"
        );
        assert_eq!(
            site.link(
                "catalog/apps/x/docs/Guide.md",
                "catalog/apps/x/docs/img/a.png",
                false
            ),
            "img/a.png"
        );
        assert_eq!(
            site.link("envs/dev/index.md", "envs/dev/index.md", true),
            "./"
        );
    }

    #[test]
    fn links_to_routes_under_a_route_base() {
        let site = Site {
            route_base: Some("/layout/".parse().unwrap()),
            ..site(LinkStyle::Routes)
        };
        assert_eq!(
            site.link(
                "clusters/a/envs/dev/apps/x/i/index.md",
                "envs/Dev/index.md",
                true
            ),
            "/layout/envs/dev/"
        );
        assert_eq!(site.link("envs/dev/index.md", "index.md", true), "/layout/");
        assert_eq!(
            site.link(
                "catalog/apps/x/docs/Guide.md",
                "catalog/apps/x/docs/img/a.png",
                false
            ),
            "img/a.png"
        );
    }

    #[test]
    fn ends_a_route_base_with_one_slash() {
        let parse = |value: &str| value.parse::<RouteBase>().map(|base| base.to_string());
        assert_eq!(parse("/layout"), Ok("/layout/".to_owned()));
        assert_eq!(parse("/layout/"), Ok("/layout/".to_owned()));
        assert_eq!(parse("/docs/layout//"), Ok("/docs/layout/".to_owned()));
        assert_eq!(parse("/"), Ok("/".to_owned()));
        assert!(parse("layout/").is_err());
        assert!(parse("").is_err());
    }

    #[test]
    fn finds_the_title_outside_code_fences() {
        assert_eq!(
            first_heading("```\n# no\n```\n# Yes\n"),
            Some("Yes".to_owned())
        );
        assert_eq!(first_heading("## Not a title\n"), None);
    }

    #[test]
    fn keeps_the_lead_before_the_first_heading() {
        assert_eq!(
            before_heading("Intro.\n\n```\n# code\n```\n\n## Part\n\nMore.\n"),
            "Intro.\n\n```\n# code\n```"
        );
    }

    #[test]
    fn strips_the_title_and_shifts_headings() {
        assert_eq!(
            headings("# Title\n\n## Part\n```\n# code\n```\n", true, 2),
            "#### Part\n```\n# code\n```"
        );
    }
}
