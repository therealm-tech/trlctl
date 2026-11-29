use std::io::{self, BufRead, IsTerminal, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::LazyLock;

use anyhow::{Result, bail};
use clap::builder::BoolishValueParser;
use clap::{Args, Parser, Subcommand, ValueEnum};
use tracing_subscriber::EnvFilter;

use trlctl::SPEC_VERSION;
use trlctl::docs::export::{InvalidLayout, export};
use trlctl::docs::model::Export;
use trlctl::docs::render::{self, LinkStyle, Preset, RouteBase, Templates};
use trlctl::docs::site;
use trlctl::docs::watch::watch;
use trlctl::init::{self, Prompt, Scope};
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
    /// Document a layout
    #[command(subcommand)]
    Docs(DocsCommand),
}

#[derive(Subcommand)]
enum DocsCommand {
    /// Print the resolved layout as JSON, for documentation templates
    Export(LayoutArgs),
    /// Render the layout's documentation into a directory, from a preset or your templates
    Render(RenderArgs),
    /// Create a Starlight site that renders the layout's documentation
    Site(SiteArgs),
}

#[derive(Args)]
struct SiteArgs {
    #[command(flatten)]
    layout: LayoutArgs,

    /// Directory to create the site in; must be empty or missing
    #[arg(env = "TRLCTL_DOCS_SITE_DIR")]
    dir: PathBuf,

    /// Title of the site
    #[arg(long, env = "TRLCTL_DOCS_SITE_TITLE", default_value = "GitOps layout")]
    title: String,

    /// Public URL the site is served at, e.g. `https://docs.example.com`
    #[arg(long, env = "TRLCTL_DOCS_SITE_URL")]
    site: Option<String>,

    /// Path the site is served under when not `/`, e.g. `/gitops/` on GitHub Pages
    #[arg(long, env = "TRLCTL_DOCS_SITE_BASE")]
    base: Option<String>,
}

#[derive(Args)]
struct RenderArgs {
    #[command(flatten)]
    layout: LayoutArgs,

    /// Directory to render into; must be empty unless `--clean` is set
    #[arg(long, env = "TRLCTL_DOCS_OUT")]
    out: PathBuf,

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
}

#[derive(Args)]
struct InitArgs {
    /// Directory to initialise
    #[arg(long, env = "TRLCTL_DIR", default_value = ".")]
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
    #[arg(long, env = "TRLCTL_CATALOG", default_value = ".")]
    catalog: PathBuf,

    /// Layout root of the repo platform (the directory holding `envs/` and `clusters/`)
    #[arg(long, env = "TRLCTL_PLATFORM", default_value = ".")]
    platform: PathBuf,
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
        Command::Docs(DocsCommand::Export(args)) => run_docs_export(&args),
        Command::Docs(DocsCommand::Render(args)) => run_docs_render(&args),
        Command::Docs(DocsCommand::Site(args)) => run_docs_site(&args),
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

fn run_docs_export(args: &LayoutArgs) -> Result<ExitCode> {
    with_model(args, |model| {
        println!("{}", serde_json::to_string_pretty(&model)?);
        Ok(())
    })
}

fn run_docs_site(args: &SiteArgs) -> Result<ExitCode> {
    let written = site::scaffold(&site::Options {
        dir: &args.dir,
        title: &args.title,
        site: args.site.as_deref(),
        base: args.base.as_deref(),
        catalog: &args.layout.catalog,
        platform: &args.layout.platform,
    })?;
    for file in written {
        println!("{}", args.dir.join(file).display());
    }
    eprintln!(
        "next: cd {} && npm ci && npm run dev (needs Node.js and trlctl on the PATH)",
        args.dir.display()
    );
    Ok(ExitCode::SUCCESS)
}

fn run_docs_render(args: &RenderArgs) -> Result<ExitCode> {
    if args.route_base.is_some() && link_style(args) == LinkStyle::Files {
        bail!("--route-base needs the routes link style: links to files have no route");
    }
    if args.watch {
        return run_docs_watch(args);
    }
    with_model(&args.layout, |model| {
        for file in render_pass(args, &model, args.clean)? {
            println!("{}", args.out.join(file).display());
        }
        Ok(())
    })
}

/// Renders once, then again on every change, reporting each render on
/// stderr. A violation or a failed render is reported and waited out.
fn run_docs_watch(args: &RenderArgs) -> Result<ExitCode> {
    // Only a directory this command rendered into, or was told to clean, is
    // emptied again: a layout broken on the first pass must not cost the
    // files of a directory that was not empty.
    let mut owned = args.clean;
    let pass = |owned: &mut bool| match export(&args.layout.catalog, &args.layout.platform)
        .and_then(|model| render_pass(args, &model, *owned))
    {
        Ok(files) => {
            *owned = true;
            eprintln!("rendered {} files into {}", files.len(), args.out.display());
            Ok(())
        }
        Err(error) => match error.downcast::<InvalidLayout>() {
            Ok(InvalidLayout(findings)) => {
                print_human(&findings, &mut io::stderr());
                Ok(())
            }
            Err(error) => Err(error),
        },
    };
    pass(&mut owned)?;
    let mut paths = vec![
        args.layout.catalog.as_path(),
        args.layout.platform.as_path(),
    ];
    if let Some(templates) = &args.templates {
        paths.push(templates);
    }
    eprintln!("watching for changes; Ctrl-C to stop");
    watch(&paths, &args.out, || {
        if let Err(error) = pass(&mut owned) {
            eprintln!("error: {error:#}");
        }
        Ok(())
    })?;
    Ok(ExitCode::SUCCESS)
}

/// The link style asked for, else that of the templates: the preset's, or
/// `files` for a template directory.
fn link_style(args: &RenderArgs) -> LinkStyle {
    args.link_style.unwrap_or(match args.templates {
        Some(_) => LinkStyle::Files,
        None => args.preset.link_style(),
    })
}

fn render_pass(args: &RenderArgs, model: &Export, clean: bool) -> Result<Vec<PathBuf>> {
    let templates = match &args.templates {
        Some(dir) => Templates::Dir(dir.clone()),
        None => Templates::Preset(args.preset),
    };
    render::render(
        model,
        &render::Options {
            catalog: &args.layout.catalog,
            platform: &args.layout.platform,
            templates,
            link_style: link_style(args),
            route_base: args.route_base.clone(),
            out: &args.out,
            clean,
        },
    )
}

/// Runs `f` on the layout's model, or prints its violations on stderr and
/// exits with `EXIT_VIOLATIONS` when it has none.
fn with_model(args: &LayoutArgs, f: impl FnOnce(Export) -> Result<()>) -> Result<ExitCode> {
    match export(&args.catalog, &args.platform) {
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
