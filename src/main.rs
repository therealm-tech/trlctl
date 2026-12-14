use std::io::{self, BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::LazyLock;

use anyhow::{Context, Result, bail};
use clap::builder::BoolishValueParser;
use clap::{Args, Parser, Subcommand, ValueEnum};
use tracing_subscriber::EnvFilter;

use trlctl::SPEC_VERSION;
use trlctl::docs::export::{InvalidLayout, export};
use trlctl::docs::inventory;
use trlctl::docs::model::Export;
use trlctl::docs::render::{self, LinkStyle, Preset, RouteBase, Templates};
use trlctl::docs::site;
use trlctl::docs::watch::watch;
use trlctl::init::{self, Prompt, Scope};
use trlctl::render as manifests;
use trlctl::sbom;
use trlctl::validate::{Finding, Severity, validate};

/// Exit status when a command fails: bad usage, unreadable files, refused write.
const EXIT_ERROR: u8 = 2;
/// Exit status of `validate` when the layout breaks the specification;
/// warnings alone leave the status at 0.
const EXIT_VIOLATIONS: u8 = 1;

static VERSION: LazyLock<String> = LazyLock::new(|| {
    format!(
        "{} (THEREALM GitOps layout {SPEC_VERSION})",
        env!("CARGO_PKG_VERSION")
    )
});

/// Scaffold and validate repositories that follow the THEREALM GitOps layout.
#[derive(Parser)]
#[command(version = VERSION.as_str(), about)]
struct Cli {
    #[command(subcommand)]
    command: Command,

    /// `tracing` filter directive for diagnostics on stderr (e.g. `warn`, `trlctl=debug`)
    ///
    /// Syntax: <https://docs.rs/tracing-subscriber/latest/tracing_subscriber/filter/struct.EnvFilter.html#directives>
    #[arg(long, env = "TRLCTL_LOG_FILTER", default_value = "warn", global = true)]
    log_filter: String,

    /// Format of the diagnostics on stderr
    #[arg(long, env = "TRLCTL_LOG_FORMAT", value_enum, default_value_t = LogFormat::Text, global = true)]
    log_format: LogFormat,
}

#[derive(Clone, Copy, ValueEnum)]
enum LogFormat {
    Text,
    Json,
}

#[derive(Subcommand)]
enum Command {
    /// Scaffold a layout: `apps/`, `envs/` and `clusters/<cluster>/{cluster.yaml,apps/,envs/}`
    Init(InitArgs),
    /// Check a layout against the specification
    Validate(ValidateArgs),
    /// Write the Kubernetes objects each instance deploys, one file per object
    Render(ManifestsArgs),
    /// Write a `CycloneDX` inventory of the charts and container images each cluster deploys
    Sbom(SbomArgs),
    /// Document a layout
    #[command(subcommand)]
    Docs(DocsCommand),
}

#[derive(Args)]
struct ManifestsArgs {
    #[command(flatten)]
    layout: LayoutArgs,

    /// Directory to write into, as `<cluster>/<env>/<app>/<instance>/`; must be empty unless `--clean` is set
    #[arg(long, env = "TRLCTL_RENDER_OUT")]
    out: PathBuf,

    /// Empty the output directory before writing into it
    #[arg(long, env = "TRLCTL_RENDER_CLEAN", value_parser = BoolishValueParser::new())]
    clean: bool,

    #[command(flatten)]
    rendering: RenderingArgs,
}

#[derive(Args)]
struct SbomArgs {
    #[command(flatten)]
    layout: LayoutArgs,

    /// Cluster to inventory alone; every cluster when unset
    ///
    /// Only its `<cluster>.cdx.json` is written: the other files of the
    /// output directory stay, so one run per cluster fills one directory.
    #[arg(env = "TRLCTL_SBOM_CLUSTER")]
    cluster: Option<String>,

    /// Directory to write `<cluster>.cdx.json` into; must be empty unless `--clean` is set, or with a
    /// cluster, must not hold its file
    #[arg(long, env = "TRLCTL_SBOM_OUT")]
    out: PathBuf,

    /// Empty the output directory before writing into it; with a cluster, replace its file only
    #[arg(long, env = "TRLCTL_SBOM_CLEAN", value_parser = BoolishValueParser::new())]
    clean: bool,

    #[command(flatten)]
    rendering: RenderingArgs,
}

/// What `render` and `sbom` render the layout with.
#[derive(Args)]
struct RenderingArgs {
    /// Directory the charts and Git sources fetched are kept in between runs
    ///
    /// Defaults to `trlctl` under `$XDG_CACHE_HOME`, or under `~/.cache`.
    #[arg(long, env = "TRLCTL_CACHE_DIR")]
    cache_dir: Option<PathBuf>,

    /// Kubernetes version Helm charts are rendered for, e.g. `1.34.0`; Helm's default when unset
    #[arg(long, env = "TRLCTL_KUBE_VERSION")]
    kube_version: Option<String>,

    /// API versions Helm charts see as available, besides Helm's defaults, e.g. `monitoring.coreos.com/v1`
    ///
    /// Comma-separated, or the flag repeated.
    #[arg(long, env = "TRLCTL_API_VERSIONS", value_delimiter = ',')]
    api_versions: Vec<String>,
}

#[derive(Subcommand)]
enum DocsCommand {
    /// Print the resolved layout as JSON, for documentation templates
    Export(ExportArgs),
    /// Render the layout's documentation into a directory, from a preset or your templates
    Render(RenderArgs),
    /// Create a Starlight site that renders the layout's documentation
    Site(SiteArgs),
    /// Serve a site `docs site` created, rendering its pages again on every change to the layout
    Serve(ServeArgs),
}

#[derive(Args)]
struct ServeArgs {
    /// Site `trlctl docs site` created, with its dependencies installed (`npm ci`)
    #[arg(env = "TRLCTL_DOCS_SERVE_DIR", default_value_os_t = PathBuf::from("."))]
    dir: PathBuf,

    #[command(flatten)]
    inventory: InventoryArgs,

    /// Arguments for `astro dev`, after `--`, e.g. `-- --port 4400`
    #[arg(
        last = true,
        env = "TRLCTL_DOCS_SERVE_ASTRO_ARGS",
        value_delimiter = ' '
    )]
    astro: Vec<String>,
}

#[derive(Args)]
struct SiteArgs {
    #[command(flatten)]
    layout: DocsLayoutArgs,

    /// Directory to create the site in, empty or missing; with `--upgrade`, the site to upgrade
    #[arg(env = "TRLCTL_DOCS_SITE_DIR")]
    dir: PathBuf,

    /// Rewrite the files trlctl owns in the site, leaving the site's own as they are
    ///
    /// Brings a site an older trlctl created to the running version: its
    /// scripts and styles under `src/`, which the rendered pages rely on.
    /// `trlctl-site.json`, `package.json`, `package-lock.json`,
    /// `astro.config.mjs`, `.gitignore`, `README.md` and the site's pages stay
    /// as they are.
    #[arg(
        long,
        env = "TRLCTL_DOCS_SITE_UPGRADE",
        value_parser = BoolishValueParser::new(),
        conflicts_with_all = ["title", "site", "base", "source_url", "catalog", "platform"]
    )]
    upgrade: bool,

    /// Title of the site
    #[arg(long, env = "TRLCTL_DOCS_SITE_TITLE", default_value = "GitOps layout")]
    title: String,

    /// Public URL the site is served at, e.g. `https://docs.example.com`
    #[arg(long, env = "TRLCTL_DOCS_SITE_URL")]
    site: Option<String>,

    /// Path the site is served under when not `/`, e.g. `/gitops/` on GitHub Pages
    #[arg(long, env = "TRLCTL_DOCS_SITE_BASE")]
    base: Option<String>,

    /// URL of a repository file, with `{path}` for its path, for a forge trlctl does not recognise
    #[arg(long, env = "TRLCTL_DOCS_SITE_SOURCE_URL", value_parser = source_url)]
    source_url: Option<String>,
}

#[derive(Args)]
struct ExportArgs {
    #[command(flatten)]
    layout: DocsLayoutArgs,

    #[command(flatten)]
    inventory: InventoryArgs,
}

/// The inventory `docs` commands add to the model.
#[derive(Args)]
struct InventoryArgs {
    /// Directory of the inventory `trlctl sbom` wrote, to show what each instance runs
    ///
    /// Reads `<cluster>.cdx.json` for every cluster with instances; a
    /// cluster without one shows no inventory. A document missing an
    /// instance of its cluster, or holding one the cluster has not, is an
    /// error: it describes another state of the layout.
    #[arg(long, env = "TRLCTL_DOCS_SBOM")]
    sbom: Option<PathBuf>,
}

#[derive(Args)]
struct RenderArgs {
    #[command(flatten)]
    layout: DocsLayoutArgs,

    #[command(flatten)]
    inventory: InventoryArgs,

    /// Directory to render into; must be empty unless `--clean` is set
    #[arg(long, env = "TRLCTL_DOCS_OUT", required_unless_present = "site")]
    out: Option<PathBuf>,

    /// Site `trlctl docs site` created, to render its pages as its `trlctl-site.json` says
    ///
    /// Renders with the `starlight` preset into the site's
    /// `src/content/docs/layout/`, at the route `/layout/`, emptying it first;
    /// the layout roots come from the settings.
    #[arg(
        long,
        env = "TRLCTL_DOCS_SITE",
        conflicts_with_all = ["out", "preset", "templates", "link_style", "route_base", "catalog", "platform"]
    )]
    site: Option<PathBuf>,

    /// Builtin templates to render with
    #[arg(long, env = "TRLCTL_DOCS_PRESET", value_enum, default_value_t = Preset::Markdown, conflicts_with = "templates")]
    preset: Preset,

    /// Directory of your own templates, `<kind>.<extension>.j2`, in place of a preset
    #[arg(long, env = "TRLCTL_DOCS_TEMPLATES")]
    templates: Option<PathBuf>,

    /// How links between pages are written; defaults to the preset's, `files` with `--templates`
    #[arg(long, env = "TRLCTL_DOCS_LINK_STYLE", value_enum)]
    link_style: Option<LinkStyle>,

    /// Route the output directory is served at, e.g. `/layout/`, to link pages by absolute routes
    ///
    /// Starts with `/`; a missing trailing `/` is added. Links between pages
    /// become this route followed by the page's, as Starlight's link
    /// validator requires; links to other files stay relative. Needs the
    /// `routes` link style.
    #[arg(long, env = "TRLCTL_DOCS_ROUTE_BASE")]
    route_base: Option<RouteBase>,

    /// Empty the output directory before rendering into it
    #[arg(long, env = "TRLCTL_DOCS_CLEAN", value_parser = BoolishValueParser::new())]
    clean: bool,

    /// Render again on every change to the layout or the templates, until Ctrl-C
    #[arg(long, env = "TRLCTL_DOCS_WATCH", value_parser = BoolishValueParser::new())]
    watch: bool,

    /// URL of a repository file, with `{path}` for its path in the repository
    ///
    /// Links from the documentation to repository files that are not
    /// documentation point there, e.g.
    /// `https://git.example.com/org/repo/src/branch/main/{path}`. Without it,
    /// they point at GitHub, GitLab, Gitea or Forgejo when every cluster reads
    /// the catalogue, or every cluster of a repo platform reads that platform,
    /// from one repository there.
    #[arg(long, env = "TRLCTL_DOCS_SOURCE_URL", value_parser = source_url, conflicts_with = "site")]
    source_url: Option<String>,
}

fn source_url(value: &str) -> Result<String, String> {
    if value.contains(trlctl::docs::forge::PATH) {
        Ok(value.to_owned())
    } else {
        Err(format!(
            "{value:?} has no `{}` for the file's path",
            trlctl::docs::forge::PATH
        ))
    }
}

#[derive(Args)]
struct InitArgs {
    /// Directory to initialise
    #[arg(long, env = "TRLCTL_DIR", default_value_os_t = PathBuf::from("."))]
    dir: PathBuf,

    /// Name of the cluster to create under `clusters/`; prompted for when missing
    #[arg(long, env = "TRLCTL_CLUSTER")]
    cluster: Option<String>,

    /// URL of the repository holding the repo catalogue; defaults to the
    /// `origin` remote of the directory's Git repository, in `https://` form
    #[arg(long, env = "TRLCTL_CATALOG_URL")]
    catalog_url: Option<String>,

    /// URL of the repository holding the repo platform; defaults to the
    /// catalogue URL (with `--platform-only`, to the `origin` remote)
    #[arg(long, env = "TRLCTL_PLATFORM_URL")]
    platform_url: Option<String>,

    /// Revision both repositories are read at
    #[arg(long, env = "TRLCTL_REVISION", default_value = "main")]
    revision: String,

    /// Initialise the repo catalogue only (`apps/`)
    #[arg(long, env = "TRLCTL_CATALOG_ONLY", value_parser = BoolishValueParser::new(), conflicts_with = "platform_only")]
    catalog_only: bool,

    /// Initialise the repo platform only (`envs/`, `clusters/<cluster>/`)
    #[arg(long, env = "TRLCTL_PLATFORM_ONLY", value_parser = BoolishValueParser::new())]
    platform_only: bool,

    /// Overwrite an existing `cluster.yaml`
    #[arg(long, env = "TRLCTL_FORCE", value_parser = BoolishValueParser::new())]
    force: bool,
}

#[derive(Args)]
struct LayoutArgs {
    /// Layout root of the repo catalogue (the directory holding `apps/`)
    #[arg(long, env = "TRLCTL_CATALOG", default_value_os_t = PathBuf::from("."))]
    catalog: PathBuf,

    /// Layout root of the repo platform (the directory holding `envs/` and `clusters/`)
    #[arg(long, env = "TRLCTL_PLATFORM", default_value_os_t = PathBuf::from("."))]
    platform: PathBuf,
}

/// The layout roots of a product whose clusters may live in several repo
/// platforms sharing one repo catalogue.
#[derive(Args)]
struct DocsLayoutArgs {
    /// Layout root of the repo catalogue (the directory holding `apps/`)
    #[arg(long, env = "TRLCTL_CATALOG", default_value_os_t = PathBuf::from("."))]
    catalog: PathBuf,

    /// Layout root of a repo platform (the directory holding `envs/` and `clusters/`)
    ///
    /// Repeat it, or separate the roots with `,`, to document the clusters of
    /// several repo platforms as one product: their envs merge by name, and a
    /// cluster name must be unique across them.
    #[arg(
        long,
        env = "TRLCTL_PLATFORM",
        default_values_os_t = vec![PathBuf::from(".")],
        value_delimiter = ','
    )]
    platform: Vec<PathBuf>,
}

#[derive(Args)]
struct ValidateArgs {
    #[command(flatten)]
    layout: LayoutArgs,

    /// Format of the findings on stdout
    #[arg(long, env = "TRLCTL_OUTPUT", value_enum, default_value_t = Output::Human)]
    output: Output,
}

#[derive(Clone, Copy, ValueEnum)]
enum Output {
    Human,
    Json,
}

fn main() -> ExitCode {
    let cli = Cli::parse();
    if let Err(error) = init_logging(&cli) {
        eprintln!("error: {error:#}");
        return ExitCode::from(EXIT_ERROR);
    }
    let result = match cli.command {
        Command::Init(args) => run_init(args),
        Command::Validate(args) => run_validate(&args),
        Command::Render(args) => run_render(&args),
        Command::Sbom(args) => run_sbom(&args),
        Command::Docs(DocsCommand::Export(args)) => run_docs_export(&args),
        Command::Docs(DocsCommand::Render(args)) => run_docs_render(&args),
        Command::Docs(DocsCommand::Site(args)) => run_docs_site(&args),
        Command::Docs(DocsCommand::Serve(args)) => run_docs_serve(&args),
    };
    result.unwrap_or_else(|error| {
        eprintln!("error: {error:#}");
        ExitCode::from(EXIT_ERROR)
    })
}

fn init_logging(cli: &Cli) -> Result<()> {
    let fmt = tracing_subscriber::fmt()
        .with_env_filter(EnvFilter::try_new(&cli.log_filter)?)
        .with_writer(io::stderr);
    match cli.log_format {
        LogFormat::Text => fmt.init(),
        LogFormat::Json => fmt.json().init(),
    }
    Ok(())
}

fn run_init(args: InitArgs) -> Result<ExitCode> {
    let scope = match (args.catalog_only, args.platform_only) {
        (true, _) => Scope::CatalogOnly,
        (_, true) => Scope::PlatformOnly,
        _ => Scope::Full,
    };
    let options = init::Options {
        dir: args.dir,
        cluster: args.cluster,
        catalog_url: args.catalog_url,
        platform_url: args.platform_url,
        revision: args.revision,
        scope,
        force: args.force,
    };
    for file in init::run(&options, &mut TerminalPrompt)? {
        println!("{}", file.display());
    }
    Ok(ExitCode::SUCCESS)
}

fn run_validate(args: &ValidateArgs) -> Result<ExitCode> {
    let findings = validate(&args.layout.catalog, &args.layout.platform)?;
    match args.output {
        Output::Human => print_human(&findings, &mut io::stdout()),
        Output::Json => println!("{}", serde_json::json!({ "findings": findings })),
    }
    Ok(if findings.iter().any(Finding::is_error) {
        ExitCode::from(EXIT_VIOLATIONS)
    } else {
        ExitCode::SUCCESS
    })
}

fn run_render(args: &ManifestsArgs) -> Result<ExitCode> {
    let (catalog, platform) = (&args.layout.catalog, &args.layout.platform);
    // Fails before any fetch, which may take long.
    trlctl::output::check(
        &args.out,
        &[catalog.as_path(), platform.as_path()],
        args.clean,
    )?;
    let cache = args.rendering.cache_dir()?;
    trlctl::output::check_cache(&cache, &args.out, catalog, platform)?;
    let options = args.rendering.options(&cache);
    with_model(catalog, std::slice::from_ref(platform), None, |model| {
        let rendered =
            manifests::render(&model, catalog, platform, &options, &manifests::Binaries)?;
        for file in manifests::write(&rendered, &args.out, args.clean, catalog, platform)? {
            println!("{}", args.out.join(file).display());
        }
        Ok(())
    })
}

fn run_sbom(args: &SbomArgs) -> Result<ExitCode> {
    let (catalog, platform) = (&args.layout.catalog, &args.layout.platform);
    let cluster = args.cluster.as_deref();
    // Fails before any fetch, which may take long.
    sbom::check(&args.out, cluster, args.clean, catalog, platform)?;
    let cache = args.rendering.cache_dir()?;
    trlctl::output::check_cache(&cache, &args.out, catalog, platform)?;
    let options = args.rendering.options(&cache);
    with_model(
        catalog,
        std::slice::from_ref(platform),
        None,
        |mut model| {
            if let Some(cluster) = cluster {
                if !model.platform.clusters.contains_key(cluster) {
                    bail!(
                        "{cluster} is no cluster of the layout: no `clusters/{cluster}/cluster.yaml`"
                    );
                }
                model
                    .instances
                    .retain(|_, instance| instance.cluster == cluster);
                if model.instances.is_empty() {
                    eprintln!("{cluster} has no instances: nothing to inventory");
                }
            }
            let rendered =
                manifests::render(&model, catalog, platform, &options, &manifests::Binaries)?;
            let documents = sbom::documents(&model, &rendered, catalog)?;
            for file in sbom::write(
                &documents, &args.out, cluster, args.clean, catalog, platform,
            )? {
                println!("{}", args.out.join(file).display());
            }
            Ok(())
        },
    )
}

impl RenderingArgs {
    /// `--cache-dir`, else `trlctl` under the XDG cache directory, `~/.cache`
    /// when it is unset.
    fn cache_dir(&self) -> Result<PathBuf> {
        if let Some(dir) = &self.cache_dir {
            return Ok(dir.clone());
        }
        let base = match std::env::var_os("XDG_CACHE_HOME").filter(|dir| !dir.is_empty()) {
            Some(dir) => PathBuf::from(dir),
            None => {
                PathBuf::from(std::env::var_os("HOME").context("HOME is unset: pass --cache-dir")?)
                    .join(".cache")
            }
        };
        Ok(base.join("trlctl"))
    }

    fn options<'a>(&self, cache: &'a Path) -> manifests::Options<'a> {
        manifests::Options {
            cache,
            capabilities: manifests::Capabilities {
                kube_version: self.kube_version.clone(),
                api_versions: self.api_versions.clone(),
            },
        }
    }
}

fn run_docs_export(args: &ExportArgs) -> Result<ExitCode> {
    let layout = &args.layout;
    with_model(
        &layout.catalog,
        &layout.platform,
        args.inventory.sbom.as_deref(),
        |model| {
            println!("{}", serde_json::to_string_pretty(&model)?);
            Ok(())
        },
    )
}

fn run_docs_site(args: &SiteArgs) -> Result<ExitCode> {
    if args.upgrade {
        return run_docs_site_upgrade(&args.dir);
    }
    let written = site::scaffold(&site::Options {
        dir: &args.dir,
        title: &args.title,
        site: args.site.as_deref(),
        base: args.base.as_deref(),
        source_url: args.source_url.as_deref(),
        catalog: &args.layout.catalog,
        platforms: &args.layout.platform,
    })?;
    for file in written {
        println!("{}", args.dir.join(file).display());
    }
    eprintln!(
        "next: cd {} && npm ci && trlctl docs serve (needs Node.js and trlctl on the PATH)",
        args.dir.display()
    );
    Ok(ExitCode::SUCCESS)
}

fn run_docs_site_upgrade(dir: &Path) -> Result<ExitCode> {
    let upgrade = site::upgrade(dir)?;
    for file in &upgrade.written {
        println!("{}", dir.join(file).display());
    }
    if upgrade.written.is_empty() {
        eprintln!("{}: the files trlctl owns are up to date", dir.display());
    }
    if !upgrade.differing.is_empty() {
        let files: Vec<String> = upgrade
            .differing
            .iter()
            .map(|file| file.display().to_string())
            .collect();
        eprintln!(
            "note: {} differ from what trlctl {} creates and were left as they are; \
             create a site in another directory with `trlctl docs site` to compare them",
            files.join(", "),
            env!("CARGO_PKG_VERSION")
        );
    }
    Ok(ExitCode::SUCCESS)
}

/// What a `docs render` run renders, once its options and a site's settings
/// are resolved.
struct Plan {
    catalog: PathBuf,
    platforms: Vec<PathBuf>,
    out: PathBuf,
    templates: Option<PathBuf>,
    preset: Preset,
    link_style: LinkStyle,
    route_base: Option<RouteBase>,
    clean: bool,
    watch: bool,
    source_url: Option<String>,
    sbom: Option<PathBuf>,
    /// What the watch leaves out: the output, or the whole site, where Astro
    /// writes too.
    ignored: PathBuf,
}

impl Plan {
    fn from_args(args: &RenderArgs) -> Result<Self> {
        if let Some(dir) = &args.site {
            return Self::for_site(dir, args.watch, args.inventory.sbom.clone());
        }
        let link_style = args.link_style.unwrap_or(match args.templates {
            Some(_) => LinkStyle::Files,
            None => args.preset.link_style(),
        });
        if args.route_base.is_some() && link_style == LinkStyle::Files {
            bail!("--route-base needs the routes link style: links to files have no route");
        }
        Ok(Self {
            catalog: args.layout.catalog.clone(),
            platforms: args.layout.platform.clone(),
            out: args.out.clone().context("--out is required")?,
            templates: args.templates.clone(),
            preset: args.preset,
            link_style,
            route_base: args.route_base.clone(),
            clean: args.clean,
            watch: args.watch,
            source_url: args.source_url.clone(),
            sbom: args.inventory.sbom.clone(),
            ignored: args.out.clone().context("--out is required")?,
        })
    }

    /// The pages of the site in `dir`, as `npm run render` and `docs serve` render them.
    fn for_site(dir: &Path, watch: bool, sbom: Option<PathBuf>) -> Result<Self> {
        let site = site::load(dir)?;
        Ok(Self {
            catalog: site.catalog,
            platforms: site.platforms,
            out: site.out,
            templates: None,
            preset: Preset::Starlight,
            link_style: LinkStyle::Routes,
            route_base: Some(site::LAYOUT_ROUTE.parse().map_err(anyhow::Error::msg)?),
            clean: true,
            watch,
            source_url: site.source_url,
            sbom,
            ignored: dir.to_owned(),
        })
    }

    fn render(&self, model: &Export, clean: bool) -> Result<Vec<PathBuf>> {
        let templates = match &self.templates {
            Some(dir) => Templates::Dir(dir.clone()),
            None => Templates::Preset(self.preset),
        };
        render::render(
            model,
            &render::Options {
                catalog: &self.catalog,
                platforms: &self.platforms,
                templates,
                link_style: self.link_style,
                route_base: self.route_base.clone(),
                out: &self.out,
                clean,
                source_url: self.source_url.as_deref(),
            },
        )
    }

    /// Exports the layout and renders it, reporting the result on stderr; a
    /// violation is reported and leaves `owned` as it was.
    fn pass(&self, owned: &mut bool) -> Result<()> {
        match model(&self.catalog, &self.platforms, self.sbom.as_deref())
            .and_then(|model| self.render(&model, *owned))
        {
            Ok(files) => {
                *owned = true;
                eprintln!("rendered {} files into {}", files.len(), self.out.display());
                Ok(())
            }
            Err(error) => match error.downcast::<InvalidLayout>() {
                Ok(InvalidLayout(findings)) => {
                    print_human(&findings, &mut io::stderr());
                    Ok(())
                }
                Err(error) => Err(error),
            },
        }
    }

    fn watched(&self) -> Vec<&Path> {
        let mut paths = vec![self.catalog.as_path()];
        paths.extend(self.platforms.iter().map(PathBuf::as_path));
        if let Some(templates) = &self.templates {
            paths.push(templates);
        }
        if let Some(sbom) = &self.sbom {
            paths.push(sbom);
        }
        paths
    }
}

/// Renders the site's pages, starts `astro dev` in it, and renders again on
/// every change to the layout until Ctrl-C or until Astro exits.
fn run_docs_serve(args: &ServeArgs) -> Result<ExitCode> {
    let plan = Plan::for_site(&args.dir, true, args.inventory.sbom.clone())?;
    // npm installs a `.cmd` shim on Windows; the extensionless file beside it
    // is a shell script Windows cannot start.
    let astro = args.dir.join(if cfg!(windows) {
        "node_modules/.bin/astro.cmd"
    } else {
        "node_modules/.bin/astro"
    });
    if !astro.exists() {
        bail!(
            "{} has no dependencies installed: run `npm ci` in it first",
            args.dir.display()
        );
    }
    let mut owned = true;
    plan.pass(&mut owned)?;
    let mut child = std::process::Command::new(&astro)
        .arg("dev")
        .args(&args.astro)
        .current_dir(&args.dir)
        // Astro 7 detaches `astro dev` and returns at once when it detects an
        // AI agent, which would end the watch with it. Any value of this
        // variable turns that detection off; only `1` marks the process as
        // the detached server itself (astro/dist/cli/dev/index.js, server.js).
        .env("ASTRO_DEV_BACKGROUND", "0")
        .spawn()
        .with_context(|| format!("cannot start {}", astro.display()))?;
    eprintln!("serving {}; Ctrl-C to stop", args.dir.display());
    let mut exited = None;
    let watched = watch(
        &plan.watched(),
        &[plan.ignored.as_path()],
        || {
            if let Err(error) = plan.pass(&mut owned) {
                eprintln!("error: {error:#}");
            }
            Ok(())
        },
        || match child.try_wait() {
            Ok(None) => true,
            Ok(Some(status)) => {
                exited = Some(status);
                false
            }
            Err(_) => false,
        },
    );
    let status = match exited {
        Some(status) => status,
        None => stop(&mut child)?,
    };
    watched?;
    if exited.is_some() && !status.success() {
        bail!("astro dev exited with {status}");
    }
    Ok(ExitCode::SUCCESS)
}

/// Asks `child` to stop with `SIGTERM`, and kills it if it has not within
/// five seconds; on Windows, which has no `SIGTERM`, kills it at once.
fn stop(child: &mut std::process::Child) -> Result<std::process::ExitStatus> {
    #[cfg(unix)]
    {
        // std only sends SIGKILL, and this crate forbids the unsafe a direct
        // kill(2) needs: `kill` gives Astro the chance to close its server.
        let _ = std::process::Command::new("kill")
            .args(["-TERM", &child.id().to_string()])
            .status();
        for _ in 0..50 {
            if let Some(status) = child.try_wait()? {
                return Ok(status);
            }
            std::thread::sleep(std::time::Duration::from_millis(100));
        }
    }
    child.kill()?;
    Ok(child.wait()?)
}

fn run_docs_render(args: &RenderArgs) -> Result<ExitCode> {
    let plan = Plan::from_args(args)?;
    if plan.watch {
        return run_docs_watch(&plan);
    }
    with_model(
        &plan.catalog,
        &plan.platforms,
        plan.sbom.as_deref(),
        |model| {
            for file in plan.render(&model, plan.clean)? {
                println!("{}", plan.out.join(file).display());
            }
            Ok(())
        },
    )
}

/// Renders once, then again on every change, reporting each render on
/// stderr. A violation or a failed render is reported and waited out.
fn run_docs_watch(plan: &Plan) -> Result<ExitCode> {
    // Only a directory this command rendered into, or was told to clean, is
    // emptied again: a layout broken on the first pass must not cost the
    // files of a directory that was not empty.
    let mut owned = plan.clean;
    plan.pass(&mut owned)?;
    eprintln!("watching for changes; Ctrl-C to stop");
    watch(
        &plan.watched(),
        &[plan.ignored.as_path()],
        || {
            if let Err(error) = plan.pass(&mut owned) {
                eprintln!("error: {error:#}");
            }
            Ok(())
        },
        || true,
    )?;
    Ok(ExitCode::SUCCESS)
}

/// Runs `f` on the layout's model, or prints its violations on stderr and
/// exits with `EXIT_VIOLATIONS` when it has none.
fn with_model(
    catalog: &Path,
    platforms: &[PathBuf],
    sbom: Option<&Path>,
    f: impl FnOnce(Export) -> Result<()>,
) -> Result<ExitCode> {
    match model(catalog, platforms, sbom) {
        Ok(model) => f(model).map(|()| ExitCode::SUCCESS),
        Err(error) => match error.downcast::<InvalidLayout>() {
            Ok(InvalidLayout(findings)) => {
                print_human(&findings, &mut io::stderr());
                Ok(ExitCode::from(EXIT_VIOLATIONS))
            }
            Err(error) => Err(error),
        },
    }
}

/// The layout's model, with the inventory in `sbom` when one is given.
fn model(catalog: &Path, platforms: &[PathBuf], sbom: Option<&Path>) -> Result<Export> {
    let mut model = export(catalog, platforms)?;
    if let Some(dir) = sbom {
        inventory::attach(&mut model, dir)?;
    }
    Ok(model)
}

/// Prints the findings to `out`, one per line, then their count to stderr.
fn print_human(findings: &[Finding], out: &mut impl Write) {
    for finding in findings {
        let severity = match finding.severity {
            Severity::Error => "",
            Severity::Warning => "warning: ",
        };
        // A closed pipe must not turn into a panic; the exit status still says it all.
        let _ = match &finding.section {
            Some(section) => writeln!(
                out,
                "{}: {severity}{section}: {}",
                finding.file, finding.message
            ),
            None => writeln!(out, "{}: {severity}{}", finding.file, finding.message),
        };
    }
    let errors = findings.iter().filter(|f| f.is_error()).count();
    let warnings = findings.len() - errors;
    let summary = match errors {
        0 => "the layout follows the specification".to_owned(),
        1 => "1 violation".to_owned(),
        count => format!("{count} violations"),
    };
    match warnings {
        0 => eprintln!("{summary}"),
        1 => eprintln!("{summary}, 1 warning"),
        count => eprintln!("{summary}, {count} warnings"),
    }
}

struct TerminalPrompt;

impl Prompt for TerminalPrompt {
    fn ask(&mut self, question: &str, missing_flag: &str) -> Result<String> {
        if !io::stdin().is_terminal() {
            bail!("{missing_flag} is required when stdin is not a terminal");
        }
        loop {
            eprint!("{question}: ");
            io::stderr().flush()?;
            let mut answer = String::new();
            if io::stdin().lock().read_line(&mut answer)? == 0 {
                bail!("{missing_flag} is required: no answer on stdin");
            }
            let answer = answer.trim();
            if !answer.is_empty() {
                return Ok(answer.to_owned());
            }
        }
    }
}
