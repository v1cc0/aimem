use std::fmt::Write as _;
use std::path::{Path, PathBuf};
#[cfg(feature = "rag")]
use std::sync::Arc;

use aimem_core::{
    AimemDb, Drawer, Miner, Searcher,
    config::Config,
    convo::ConvoMiner,
    layers::{l0_render, l1_generate},
};
#[cfg(feature = "rag")]
use aimem_core::{Embedder, Gemini2Embedder, HybridSearchResult, LocalEmbedder};
use anyhow::{Context, Result, bail};
use clap::{ArgAction, Args, CommandFactory, Parser, Subcommand, ValueEnum, error::ErrorKind};
use tracing_subscriber::EnvFilter;

mod codes;
mod mcp;
mod session;

#[derive(Debug, Parser)]
#[command(
    name = "aimem",
    version,
    about = "AiMem — give your AI a memory.",
    arg_required_else_help = true,
    subcommand_negates_reqs = true
)]
struct Cli {
    #[arg(
        long,
        global = true,
        value_name = "FILE",
        help = "Explicit path to the Turso DB file."
    )]
    db_path: Option<PathBuf>,

    #[arg(
        long,
        global = true,
        help = "Use the isolated portable Pi coding-memory database."
    )]
    codes: bool,

    #[arg(
        short,
        long,
        global = true,
        action = ArgAction::Count,
        help = "Increase log verbosity (-v, -vv)."
    )]
    verbose: u8,

    /// Start the MCP server over stdio (plain mode by default).
    #[arg(long, required = true)]
    mcp: bool,

    /// Use keyword search and text-only writes in MCP.
    #[arg(long, requires = "mcp", conflicts_with = "rag")]
    plain: bool,

    /// Enable model-backed hybrid search and embeddings in MCP (requires `--features rag`).
    #[arg(long, requires = "mcp")]
    rag: bool,

    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Debug, Subcommand)]
enum Command {
    /// Mine project files or conversation exports into AiMem.
    Mine(MineArgs),
    /// Search by keyword, with hybrid search in RAG builds.
    Search(SearchArgs),
    /// Render L0 + L1 wake-up context.
    #[command(name = "wake-up", alias = "wakeup")]
    WakeUp(WakeUpArgs),
    /// Show AiMem overview.
    Status,
    /// Transfer portable Pi coding memories between Codes databases.
    Codes(CodesArgs),
    /// Read one JSON request to manage archived project sessions.
    Session(SessionArgs),
}

#[derive(Debug, Args)]
struct SessionArgs {
    #[arg(long, value_name = "UUID")]
    project: Option<String>,
}

#[derive(Debug, Args)]
struct CodesArgs {
    #[command(subcommand)]
    command: CodesCommand,
}

#[derive(Debug, Subcommand)]
enum CodesCommand {
    Merge {
        #[arg(long)]
        output: PathBuf,
        #[arg(required = true)]
        input: Vec<PathBuf>,
    },
    Split {
        #[arg(long)]
        input: PathBuf,
        #[arg(long)]
        project: String,
        #[arg(long)]
        output: PathBuf,
    },
    Projects {
        #[arg(long)]
        input: PathBuf,
    },
}

#[derive(Debug, Clone, Copy, Eq, PartialEq, ValueEnum)]
enum MineMode {
    Projects,
    Convos,
}

#[derive(Debug, Args)]
struct MineArgs {
    /// Directory to mine.
    dir: PathBuf,

    #[arg(long, value_enum, default_value_t = MineMode::Projects)]
    mode: MineMode,

    #[arg(
        long,
        help = "Override wing name. Projects mode otherwise uses aimem.yaml."
    )]
    wing: Option<String>,

    #[arg(long, default_value = "conversations", help = "Room for convos mode.")]
    room: String,

    #[arg(long, default_value = "aimem")]
    agent: String,

    #[arg(long, default_value_t = 0, help = "Max files to process (0 = all).")]
    limit: usize,

    #[arg(long, help = "Preview without writing drawers.")]
    dry_run: bool,

    #[arg(long, help = "Store text only without generating embeddings.")]
    no_embed: bool,

    /// Use Gemini remote embedding (requires --features rag).
    #[arg(long)]
    #[cfg_attr(feature = "rag", arg(env = "GEMINI_API_KEY", hide_env_values = true))]
    gemini_key: Option<String>,
}

#[derive(Debug, Args)]
struct SearchArgs {
    /// Query to search for.
    query: String,

    #[arg(long)]
    wing: Option<String>,

    #[arg(long)]
    room: Option<String>,

    #[arg(long, default_value_t = 5)]
    results: usize,

    /// Use Gemini remote embedding (requires --features rag).
    #[arg(long)]
    #[cfg_attr(feature = "rag", arg(env = "GEMINI_API_KEY", hide_env_values = true))]
    gemini_key: Option<String>,
}

#[derive(Debug, Args)]
struct WakeUpArgs {
    #[arg(long)]
    wing: Option<String>,
}

struct RuntimeContext {
    cfg: Config,
    db: AimemDb,
}

#[tokio::main]
async fn main() {
    if let Err(err) = run().await {
        eprintln!("error: {err:#}");
        std::process::exit(1);
    }
}

async fn run() -> Result<()> {
    let Cli {
        db_path,
        codes: codes_mode,
        verbose,
        mcp,
        plain,
        rag,
        command,
    } = Cli::parse();

    if mcp && command.is_some() {
        Cli::command()
            .error(
                ErrorKind::ArgumentConflict,
                "--mcp cannot be combined with a subcommand",
            )
            .exit();
    }
    // Clap skips `requires` checks when a subcommand is present.
    if !mcp && (plain || rag) {
        let flag = if plain { "--plain" } else { "--rag" };
        Cli::command()
            .error(
                ErrorKind::MissingRequiredArgument,
                format!("{flag} requires --mcp"),
            )
            .exit();
    }

    #[cfg(not(feature = "rag"))]
    {
        if rag {
            bail!("--rag requires rebuilding aimem with --features rag");
        }
        let needs_gemini = match &command {
            Some(Command::Mine(args)) => !args.no_embed && args.gemini_key.is_some(),
            Some(Command::Search(args)) => args.gemini_key.is_some(),
            _ => false,
        };
        if needs_gemini {
            bail!("--gemini-key requires rebuilding aimem with --features rag");
        }
    }

    if codes_mode && rag {
        bail!("--codes cannot be combined with --rag");
    }
    if codes_mode
        && matches!(
            command,
            Some(Command::Mine(_) | Command::Search(_) | Command::WakeUp(_))
        )
    {
        bail!("--codes supports status and Plain MCP; use `aimem codes` to transfer records");
    }

    // Codes transfers use explicit files and must not open the default database.
    let runtime = async {
        init_tracing(verbose)?;
        load_runtime(db_path.as_deref(), codes_mode).await
    };

    match command {
        Some(Command::Mine(args)) => cmd_mine(runtime.await?, args).await,
        Some(Command::Search(args)) => cmd_search(runtime.await?, args).await,
        Some(Command::WakeUp(args)) => cmd_wake_up(runtime.await?, args).await,
        Some(Command::Status) => cmd_status(runtime.await?, codes_mode).await,
        Some(Command::Session(args)) => {
            session::serve(codes_mode, db_path.as_deref(), args.project.as_deref()).await
        }
        Some(Command::Codes(args)) => match args.command {
            CodesCommand::Merge { output, input } => codes::transfer(&output, &input, None).await,
            CodesCommand::Split {
                input,
                project,
                output,
            } => codes::transfer(&output, &[input], Some(&project)).await,
            CodesCommand::Projects { input } => codes::projects(&input).await,
        },
        None => {
            let runtime = runtime.await?;
            let mode = if rag {
                mcp::Mode::Rag
            } else {
                mcp::Mode::Plain
            };
            mcp::run(runtime.db, runtime.cfg.db_path, mode, codes_mode).await
        }
    }
}

fn init_tracing(verbose: u8) -> Result<()> {
    let default_filter = match verbose {
        0 => "warn",
        1 => "info",
        2 => "debug",
        _ => "trace",
    };

    let filter =
        EnvFilter::try_from_default_env().unwrap_or_else(|_| EnvFilter::new(default_filter));

    tracing_subscriber::fmt()
        .with_env_filter(filter)
        .with_target(false)
        .without_time()
        .with_writer(std::io::stderr)
        .try_init()
        .map_err(|err| anyhow::anyhow!("failed to initialize tracing subscriber: {err}"))?;

    Ok(())
}

#[cfg(feature = "rag")]
fn load_embedder(gemini_key: Option<&str>) -> Result<Arc<dyn Embedder>> {
    if let Some(key) = gemini_key {
        tracing::info!("using Gemini 2.0 remote embedding");
        Ok(Arc::new(Gemini2Embedder::new(key.to_string())))
    } else {
        tracing::info!("using local ONNX EmbeddingGemma 2 model (768 dimensions)");
        Ok(Arc::new(LocalEmbedder::new().context(
            "failed to load local embedding model; try setting GEMINI_API_KEY for remote embedding",
        )?))
    }
}

async fn cmd_mine(runtime: RuntimeContext, args: MineArgs) -> Result<()> {
    #[cfg(feature = "rag")]
    let embedder = if args.no_embed {
        None
    } else {
        Some(load_embedder(args.gemini_key.as_deref())?)
    };
    #[cfg(not(feature = "rag"))]
    let embedder = None;

    match args.mode {
        MineMode::Projects => {
            let miner = Miner::new(runtime.db, embedder);
            let stats = miner
                .mine(
                    &args.dir,
                    args.wing.as_deref(),
                    &args.agent,
                    args.limit,
                    args.dry_run,
                )
                .await
                .with_context(|| {
                    format!("failed to mine project directory {}", args.dir.display())
                })?;

            print_project_summary(&runtime.cfg.db_path, &args, &stats);
        }
        MineMode::Convos => {
            let wing = args
                .wing
                .clone()
                .unwrap_or_else(|| infer_wing_name(&args.dir, "conversations"));
            let miner = ConvoMiner::new(runtime.db, embedder);
            let stats = miner
                .mine(
                    &args.dir,
                    &wing,
                    &args.room,
                    &args.agent,
                    args.limit,
                    args.dry_run,
                )
                .await
                .with_context(|| {
                    format!(
                        "failed to mine conversation directory {}",
                        args.dir.display()
                    )
                })?;

            print_convo_summary(&runtime.cfg.db_path, &args, &wing, &stats);
        }
    }

    Ok(())
}

async fn cmd_search(runtime: RuntimeContext, args: SearchArgs) -> Result<()> {
    let keyword_searcher = Searcher::keyword_only(runtime.db.clone());
    let keyword_results = keyword_searcher
        .keyword_fallback_search(
            &args.query,
            args.wing.as_deref(),
            args.room.as_deref(),
            args.results,
        )
        .await
        .with_context(|| format!("keyword search failed for query {:?}", args.query))?;

    #[cfg(feature = "rag")]
    match load_embedder(args.gemini_key.as_deref()) {
        Ok(embedder) => {
            let results = Searcher::new(runtime.db, embedder)
                .hybrid_search(
                    &args.query,
                    args.wing.as_deref(),
                    args.room.as_deref(),
                    args.results,
                )
                .await
                .with_context(|| format!("search failed for query {:?}", args.query))?;
            if !results.is_empty() {
                println!("{}", render_hybrid_results(&args.query, &results));
                return Ok(());
            }
        }
        Err(err) if !keyword_results.is_empty() => {
            tracing::warn!("semantic search unavailable, falling back to keyword search: {err}");
        }
        Err(err) => {
            return Err(err).context(
                "failed to load embedding model; no keyword fallback results were found for this query",
            );
        }
    }

    if keyword_results.is_empty() {
        println!("No results found.");
    } else {
        println!("{}", render_keyword_results(&args.query, &keyword_results));
    }

    Ok(())
}

async fn cmd_wake_up(runtime: RuntimeContext, args: WakeUpArgs) -> Result<()> {
    let l0 = l0_render(&runtime.cfg.identity_path).await;
    let l1 = l1_generate(&runtime.db, args.wing.as_deref()).await?;
    println!("{l0}\n\n{l1}");
    Ok(())
}

async fn cmd_status(runtime: RuntimeContext, codes_mode: bool) -> Result<()> {
    let total_drawers = runtime.db.drawer_count().await?;
    let (wings, rooms) = runtime.db.taxonomy().await?;
    let embedding_profile = runtime.db.embedding_profile().await?;
    let identity_exists = tokio::fs::try_exists(&runtime.cfg.identity_path)
        .await
        .unwrap_or(false);
    let identity_tokens_est = if identity_exists {
        tokio::fs::read_to_string(&runtime.cfg.identity_path)
            .await
            .map(|text| text.len() / 4)
            .unwrap_or(0)
    } else {
        0
    };

    let mut out = String::new();
    writeln!(&mut out, "AiMem status")?;
    writeln!(&mut out, "=============")?;
    writeln!(&mut out, "db: {}", runtime.cfg.db_path.display())?;
    if codes_mode {
        writeln!(&mut out, "database kind: aimem-codes")?;
    }
    writeln!(&mut out, "drawers: {total_drawers}")?;
    match (
        embedding_profile.provider.as_deref(),
        embedding_profile.model.as_deref(),
        embedding_profile.dimension,
    ) {
        (Some(provider), Some(model), Some(dim)) => {
            writeln!(&mut out, "embedding profile: {provider}/{model} ({dim}d)")?;
        }
        _ => {
            writeln!(&mut out, "embedding profile: unset")?;
        }
    }
    writeln!(
        &mut out,
        "identity: {} ({}, ~{} tokens)",
        runtime.cfg.identity_path.display(),
        if identity_exists {
            "present"
        } else {
            "missing"
        },
        identity_tokens_est,
    )?;

    if total_drawers == 0 {
        writeln!(
            &mut out,
            "hint: run `aimem mine <dir>` to file your first memories"
        )?;
    }

    append_counts(&mut out, "wings", &wings)?;
    append_counts(&mut out, "rooms", &rooms)?;

    print!("{out}");
    Ok(())
}

async fn load_runtime(db_path: Option<&Path>, codes_mode: bool) -> Result<RuntimeContext> {
    let mut cfg = if codes_mode {
        Config::default()
    } else {
        Config::load().context("failed to load config")?
    };
    if codes_mode {
        cfg.db_path = expand_home(&codes::resolve_path(db_path));
        if !tokio::fs::try_exists(&cfg.db_path).await? {
            // Another Pi process can publish the database while this one is starting.
            if let Err(err) = codes::publish(&cfg.db_path, []).await
                && !tokio::fs::try_exists(&cfg.db_path).await?
            {
                return Err(err);
            }
        }
        cfg.db_path = tokio::fs::canonicalize(&cfg.db_path).await?;
        codes::verify(&cfg.db_path).await?;
    } else {
        if let Some(path) = db_path {
            cfg.db_path = expand_home(path);
        }
        if tokio::fs::try_exists(&cfg.db_path).await? && codes::is_marked(&cfg.db_path).await? {
            bail!("database is marked aimem-codes; reopen with --codes");
        }
    }

    let db = AimemDb::open(&cfg.db_path)
        .await
        .with_context(|| format!("failed to open AiMem DB at {}", cfg.db_path.display()))?;
    Ok(RuntimeContext { cfg, db })
}

fn expand_home(path: &Path) -> PathBuf {
    let raw = path.to_string_lossy();
    if let Some(stripped) = raw.strip_prefix("~/") {
        let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
        PathBuf::from(home).join(stripped)
    } else {
        path.to_path_buf()
    }
}

fn infer_wing_name(dir: &Path, fallback: &str) -> String {
    dir.file_name()
        .and_then(|name| name.to_str())
        .filter(|name| !name.is_empty())
        .unwrap_or(fallback)
        .to_string()
}

fn print_project_summary(db_path: &Path, args: &MineArgs, stats: &aimem_core::miner::MineStats) {
    println!("mode: projects");
    println!("db: {}", db_path.display());
    println!("dir: {}", args.dir.display());
    println!("files scanned: {}", stats.files_scanned);
    println!("files skipped: {}", stats.files_skipped);
    println!(
        "drawers {}: {}",
        if args.dry_run { "previewed" } else { "added" },
        stats.drawers_added
    );

    if !stats.rooms.is_empty() {
        let mut rooms: Vec<_> = stats.rooms.iter().collect();
        rooms.sort_by(|a, b| b.1.cmp(a.1).then_with(|| a.0.cmp(b.0)));
        println!("rooms touched:");
        for (room, count) in rooms {
            println!("  - {room}: {count}");
        }
    }
}

fn print_convo_summary(
    db_path: &Path,
    args: &MineArgs,
    wing: &str,
    stats: &aimem_core::convo::ConvoMineStats,
) {
    println!("mode: convos");
    println!("db: {}", db_path.display());
    println!("dir: {}", args.dir.display());
    println!("wing: {wing}");
    println!("room: {}", args.room);
    println!("files scanned: {}", stats.files_scanned);
    println!("files skipped: {}", stats.files_skipped);
    println!(
        "drawers {}: {}",
        if args.dry_run { "previewed" } else { "added" },
        stats.drawers_added
    );
}

fn append_counts(out: &mut String, label: &str, counts: &[(String, i64)]) -> Result<()> {
    writeln!(out)?;
    writeln!(out, "{label}:")?;

    if counts.is_empty() {
        writeln!(out, "  (none)")?;
        return Ok(());
    }

    for (name, count) in counts {
        writeln!(out, "  - {name}: {count}")?;
    }

    Ok(())
}

#[cfg(feature = "rag")]
fn render_hybrid_results(query: &str, results: &[HybridSearchResult]) -> String {
    let mut lines = vec![format!("## L3 — HYBRID SEARCH RESULTS for \"{}\"", query)];

    for (i, result) in results.iter().enumerate() {
        let mut suffix = format!("score={:.3}", result.score);
        if let Some(similarity) = result.semantic_similarity {
            suffix.push_str(&format!(", sim={similarity:.3}"));
        }
        if let Some(keyword_score) = result.keyword_score {
            suffix.push_str(&format!(", kw={keyword_score:.3}"));
        }
        lines.extend(render_drawer_block(i + 1, &result.drawer, Some(suffix)));
    }

    lines.join("\n")
}

fn render_keyword_results(query: &str, drawers: &[Drawer]) -> String {
    let mut lines = vec![format!("## KEYWORD SEARCH RESULTS for \"{}\"", query)];

    for (i, drawer) in drawers.iter().enumerate() {
        lines.extend(render_drawer_block(
            i + 1,
            drawer,
            Some("keyword fallback".to_string()),
        ));
    }

    lines.join("\n")
}

fn render_drawer_block(index: usize, drawer: &Drawer, suffix: Option<String>) -> Vec<String> {
    let snippet: String = drawer
        .content
        .trim()
        .replace('\n', " ")
        .chars()
        .take(300)
        .collect();
    let snippet = if drawer.content.len() > 300 {
        format!("{}...", snippet)
    } else {
        snippet
    };

    let mut header = format!("  [{}] {}/{}", index, drawer.wing, drawer.room);
    if let Some(suffix) = suffix {
        header.push_str(&format!(" ({suffix})"));
    }

    let mut lines = vec![header, format!("      {}", snippet)];

    if let Some(source) = drawer
        .source_file
        .as_deref()
        .and_then(|s| Path::new(s).file_name())
        .map(|name| name.to_string_lossy().to_string())
    {
        lines.push(format!("      src: {}", source));
    }

    lines
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_mcp_mode_flags() {
        for (flag, plain, rag) in [
            (None, false, false),
            (Some("--plain"), true, false),
            (Some("--rag"), false, true),
        ] {
            let cli = Cli::try_parse_from(["aimem", "--mcp"].into_iter().chain(flag)).unwrap();
            assert!(cli.mcp);
            assert_eq!((cli.plain, cli.rag), (plain, rag));
            assert!(cli.command.is_none());
        }
    }

    #[test]
    fn parses_search_command() {
        let cli = Cli::parse_from(["aimem", "search", "vector distance", "--wing", "core"]);
        match cli.command {
            Some(Command::Search(args)) => {
                assert_eq!(args.query, "vector distance");
                assert_eq!(args.wing.as_deref(), Some("core"));
                assert_eq!(args.results, 5);
            }
            other => panic!("expected search command, got {other:?}"),
        }
    }

    #[test]
    fn parses_convo_mine_command() {
        let cli = Cli::parse_from([
            "aimem",
            "mine",
            "./exports",
            "--mode",
            "convos",
            "--room",
            "decisions",
            "--no-embed",
        ]);

        match cli.command {
            Some(Command::Mine(args)) => {
                assert_eq!(args.mode, MineMode::Convos);
                assert_eq!(args.room, "decisions");
                assert!(args.no_embed);
            }
            other => panic!("expected mine command, got {other:?}"),
        }
    }
}
