use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::Arc,
    time::Instant,
};

use aimem_core::{AimemDb, Drawer, Embedder, Searcher};
use anyhow::{Context, Result, bail};
use clap::{Parser, Subcommand, ValueEnum};
use serde::{Deserialize, Serialize};
use tempfile::tempdir;
use tokio::{
    fs::{self, File},
    io::{AsyncBufReadExt, AsyncWriteExt, BufReader, BufWriter},
    task::spawn_blocking,
};

#[derive(Debug, Parser)]
#[command(name = "aimem-bench")]
#[command(about = "Reproducible AiMem memory retrieval benchmarks")]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    /// Run the tiny EN/ZH/JA memory retrieval benchmark.
    TriMemory {
        /// JSONL fixture path.
        #[arg(long)]
        dataset: PathBuf,
        /// Retrieval mode.
        #[arg(long, value_enum, default_value_t = BenchMode::KeywordOnly)]
        mode: BenchMode,
        /// Number of ranked items to keep per question.
        #[arg(long, default_value_t = 10)]
        top_k: usize,
        /// Optional maximum question count.
        #[arg(long)]
        limit: Option<usize>,
        /// Per-question JSONL output.
        #[arg(long)]
        out: PathBuf,
        /// Aggregate summary JSON output. Defaults to `<out>.summary.json`.
        #[arg(long)]
        summary: Option<PathBuf>,
    },
}

#[derive(Debug, Clone, Copy, Serialize, ValueEnum)]
#[serde(rename_all = "kebab-case")]
enum BenchMode {
    /// Turso FTS/LIKE keyword path, no embedding model.
    KeywordOnly,
    /// Keyword + local EmbeddingGemma 2 vector search (requires --features rag).
    Hybrid,
}

impl BenchMode {
    fn as_str(self) -> &'static str {
        match self {
            Self::KeywordOnly => "keyword-only",
            Self::Hybrid => "hybrid",
        }
    }
}

#[derive(Debug, Deserialize)]
struct BenchmarkCase {
    question_id: String,
    language: String,
    query_language: String,
    corpus_language: String,
    question_type: String,
    modality: String,
    question: String,
    answer: String,
    expected_session_ids: Vec<String>,
    #[serde(default)]
    expected_source_ids: Vec<String>,
    haystack_sessions: Vec<BenchSession>,
}

#[derive(Debug, Deserialize)]
struct BenchSession {
    session_id: String,
    date: String,
    turns: Vec<BenchTurn>,
    #[serde(default)]
    attachments: Vec<BenchAttachment>,
}

#[derive(Debug, Deserialize)]
struct BenchTurn {
    role: String,
    content: String,
}

#[derive(Debug, Deserialize)]
struct BenchAttachment {
    source_id: String,
    kind: String,
    mime: String,
    path: Option<String>,
    truth_text: Option<String>,
}

#[derive(Debug, Serialize)]
struct ResultRow {
    question_id: String,
    language: String,
    query_language: String,
    corpus_language: String,
    question_type: String,
    modality: String,
    mode: String,
    embed_provider: String,
    embed_model: String,
    top_k: usize,
    question: String,
    answer: String,
    expected_ids: Vec<String>,
    ranked: Vec<RankedRow>,
    recall_at_1: bool,
    recall_at_5: bool,
    recall_at_10: bool,
    mrr_at_10: f64,
    ndcg_at_10: f64,
    ingest_ms: u128,
    query_ms: u128,
}

#[derive(Debug, Serialize)]
struct RankedRow {
    rank: usize,
    id: String,
    source_id: String,
    score: f32,
    keyword_score: Option<f32>,
    semantic_similarity: Option<f32>,
    content_excerpt: String,
}

#[derive(Debug, Default, Serialize)]
struct Summary {
    questions: usize,
    mode: String,
    embed_provider: String,
    embed_model: String,
    top_k: usize,
    overall: MetricSummary,
    by_language: BTreeMap<String, MetricSummary>,
    by_modality: BTreeMap<String, MetricSummary>,
    by_question_type: BTreeMap<String, MetricSummary>,
}

#[derive(Debug, Default)]
struct MetricAccumulator {
    count: usize,
    recall_at_1: f64,
    recall_at_5: f64,
    recall_at_10: f64,
    mrr_at_10: f64,
    ndcg_at_10: f64,
    ingest_ms: u128,
    query_ms: u128,
}

#[derive(Debug, Default, Serialize)]
struct MetricSummary {
    count: usize,
    recall_at_1: f64,
    recall_at_5: f64,
    recall_at_10: f64,
    mrr_at_10: f64,
    ndcg_at_10: f64,
    avg_ingest_ms: f64,
    avg_query_ms: f64,
}

#[tokio::main]
async fn main() -> Result<()> {
    let cli = Cli::parse();

    match cli.command {
        Commands::TriMemory {
            dataset,
            mode,
            top_k,
            limit,
            out,
            summary,
        } => run_tri_memory(&dataset, mode, top_k, limit, &out, summary.as_deref()).await,
    }
}

async fn run_tri_memory(
    dataset: &Path,
    mode: BenchMode,
    top_k: usize,
    limit: Option<usize>,
    out: &Path,
    summary_path: Option<&Path>,
) -> Result<()> {
    if top_k == 0 {
        bail!("--top-k must be greater than zero");
    }

    let cases = load_cases(dataset, limit).await?;
    if cases.is_empty() {
        bail!("dataset contains no benchmark cases: {}", dataset.display());
    }

    if let Some(parent) = out.parent().filter(|parent| !parent.as_os_str().is_empty()) {
        fs::create_dir_all(parent)
            .await
            .with_context(|| format!("creating output directory {}", parent.display()))?;
    }
    let summary_path = summary_path
        .map(PathBuf::from)
        .unwrap_or_else(|| default_summary_path(out));
    if let Some(parent) = summary_path
        .parent()
        .filter(|parent| !parent.as_os_str().is_empty())
    {
        fs::create_dir_all(parent)
            .await
            .with_context(|| format!("creating summary directory {}", parent.display()))?;
    }

    let embedder: Option<Arc<dyn Embedder>> = match mode {
        BenchMode::KeywordOnly => None,
        #[cfg(not(feature = "rag"))]
        BenchMode::Hybrid => {
            bail!("hybrid mode requires rebuilding aimem-bench with --features rag")
        }
        #[cfg(feature = "rag")]
        BenchMode::Hybrid => Some(Arc::new(
            spawn_blocking(aimem_core::LocalEmbedder::new)
                .await?
                .context("initializing local AiMem embedder")?,
        )),
    };
    let (embed_provider, embed_model) = embedder
        .as_ref()
        .map(|embedder| {
            (
                embedder.provider_name().to_string(),
                embedder.model_name().to_string(),
            )
        })
        .unwrap_or_else(|| ("none".to_string(), "none".to_string()));

    let mut writer = BufWriter::new(
        File::create(out)
            .await
            .with_context(|| format!("creating result file {}", out.display()))?,
    );
    let mut summary = Summary {
        questions: cases.len(),
        mode: mode.as_str().to_string(),
        embed_provider,
        embed_model,
        top_k,
        ..Summary::default()
    };
    let mut overall = MetricAccumulator::default();
    let mut by_language = BTreeMap::<String, MetricAccumulator>::new();
    let mut by_modality = BTreeMap::<String, MetricAccumulator>::new();
    let mut by_question_type = BTreeMap::<String, MetricAccumulator>::new();

    let results = async {
        for case in cases {
            let row = run_case(case, mode, top_k, embedder.as_ref()).await?;
            let mut line = serde_json::to_string(&row)?;
            line.push('\n');
            writer.write_all(line.as_bytes()).await?;
            accumulate(&mut overall, &row);
            accumulate_group(&mut by_language, &row.language, &row);
            accumulate_group(&mut by_modality, &row.modality, &row);
            accumulate_group(&mut by_question_type, &row.question_type, &row);
        }
        Ok::<_, anyhow::Error>(())
    }
    .await;
    // Tokio's BufWriter discards buffered rows on drop, even if a later case failed.
    let flushed = writer.flush().await;
    results?;
    flushed?;

    summary.overall = overall.into_summary();
    summary.by_language = into_summary_map(by_language);
    summary.by_modality = into_summary_map(by_modality);
    summary.by_question_type = into_summary_map(by_question_type);

    fs::write(
        &summary_path,
        serde_json::to_string_pretty(&summary)? + "\n",
    )
    .await
    .with_context(|| format!("writing summary file {}", summary_path.display()))?;

    println!(
        "aimem-bench tri-memory: mode={} questions={} R@1={:.3} R@5={:.3} MRR@10={:.3} results={} summary={}",
        summary.mode,
        summary.questions,
        summary.overall.recall_at_1,
        summary.overall.recall_at_5,
        summary.overall.mrr_at_10,
        out.display(),
        summary_path.display()
    );

    Ok(())
}

async fn run_case(
    case: BenchmarkCase,
    mode: BenchMode,
    top_k: usize,
    embedder: Option<&Arc<dyn Embedder>>,
) -> Result<ResultRow> {
    let dir = spawn_blocking(tempdir)
        .await?
        .context("creating per-question tempdir")?;
    let db_path = dir.path().join("aimem-bench.db");
    let result = run_case_in_db(&db_path, case, mode, top_k, embedder).await;
    spawn_blocking(move || drop(dir)).await?;
    result
}

async fn run_case_in_db(
    db_path: &Path,
    case: BenchmarkCase,
    mode: BenchMode,
    top_k: usize,
    embedder: Option<&Arc<dyn Embedder>>,
) -> Result<ResultRow> {
    let db = AimemDb::open(db_path)
        .await
        .with_context(|| format!("opening benchmark db {}", db_path.display()))?;

    let ingest_started = Instant::now();
    for session in case.haystack_sessions {
        let content = render_session(&session);
        if content.trim().is_empty() {
            continue;
        }
        let drawer = Drawer::new(
            format!("{}:{}", case.question_id, session.session_id),
            "bench",
            case.language.as_str(),
            content,
            "aimem-bench",
        )
        .with_source_file(session.session_id)
        .with_filed_at(session.date);

        if let Some(embedder) = embedder {
            let embedding = embedder.embed_one(&drawer.content).await.with_context(|| {
                format!(
                    "embedding session {}",
                    drawer.source_file.as_deref().unwrap_or_default()
                )
            })?;
            db.insert_drawer_with_profile(
                &drawer,
                Some(&embedding),
                embedder.provider_name(),
                embedder.model_name(),
            )
            .await
            .with_context(|| format!("inserting embedded drawer {}", drawer.id))?;
        } else {
            db.insert_drawer(&drawer, None)
                .await
                .with_context(|| format!("inserting keyword drawer {}", drawer.id))?;
        }
    }
    let ingest_ms = ingest_started.elapsed().as_millis();

    let searcher = match (mode, embedder) {
        (BenchMode::KeywordOnly, _) => Searcher::keyword_only(db),
        (BenchMode::Hybrid, Some(embedder)) => Searcher::new(db, Arc::clone(embedder)),
        (BenchMode::Hybrid, None) => bail!("hybrid mode requires an embedder"),
    };

    let query_started = Instant::now();
    let ranked = match mode {
        BenchMode::KeywordOnly => searcher
            .keyword_search_scored(&case.question, None, None, top_k)
            .await?
            .into_iter()
            .enumerate()
            .map(|(index, result)| RankedRow {
                rank: index + 1,
                id: result.drawer.id,
                source_id: result.drawer.source_file.unwrap_or_default(),
                score: result.score,
                keyword_score: Some(result.score),
                semantic_similarity: None,
                content_excerpt: excerpt(&result.drawer.content),
            })
            .collect::<Vec<_>>(),
        BenchMode::Hybrid => searcher
            .hybrid_search(&case.question, None, None, top_k)
            .await?
            .into_iter()
            .enumerate()
            .map(|(index, result)| RankedRow {
                rank: index + 1,
                id: result.drawer.id,
                source_id: result.drawer.source_file.unwrap_or_default(),
                score: result.score,
                keyword_score: result.keyword_score,
                semantic_similarity: result.semantic_similarity,
                content_excerpt: excerpt(&result.drawer.content),
            })
            .collect::<Vec<_>>(),
    };
    let query_ms = query_started.elapsed().as_millis();

    let expected_ids = expected_ids(case.expected_session_ids, case.expected_source_ids);
    let recall_at_1 = hit_at(&ranked, &expected_ids, 1);
    let recall_at_5 = hit_at(&ranked, &expected_ids, 5);
    let recall_at_10 = hit_at(&ranked, &expected_ids, 10);
    let mrr_at_10 = reciprocal_rank(&ranked, &expected_ids, 10);
    let ndcg_at_10 = ndcg_at(&ranked, &expected_ids, 10);

    Ok(ResultRow {
        question_id: case.question_id,
        language: case.language,
        query_language: case.query_language,
        corpus_language: case.corpus_language,
        question_type: case.question_type,
        modality: case.modality,
        mode: mode.as_str().to_string(),
        embed_provider: embedder
            .map_or("none", |embedder| embedder.provider_name())
            .to_string(),
        embed_model: embedder
            .map_or("none", |embedder| embedder.model_name())
            .to_string(),
        top_k,
        question: case.question,
        answer: case.answer,
        expected_ids: expected_ids.into_iter().collect(),
        ranked,
        recall_at_1,
        recall_at_5,
        recall_at_10,
        mrr_at_10,
        ndcg_at_10,
        ingest_ms,
        query_ms,
    })
}

async fn load_cases(path: &Path, limit: Option<usize>) -> Result<Vec<BenchmarkCase>> {
    let mut lines = BufReader::new(
        File::open(path)
            .await
            .with_context(|| format!("opening dataset {}", path.display()))?,
    )
    .lines();
    let mut cases = Vec::new();
    for line_number in 1.. {
        let Some(line) = lines
            .next_line()
            .await
            .with_context(|| format!("reading line {line_number}"))?
        else {
            break;
        };
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        cases.push(
            serde_json::from_str(trimmed)
                .with_context(|| format!("parsing JSONL line {line_number}"))?,
        );
        if limit.is_some_and(|limit| cases.len() >= limit) {
            break;
        }
    }
    Ok(cases)
}

fn render_session(session: &BenchSession) -> String {
    let mut rendered = session
        .turns
        .iter()
        .filter(|turn| !turn.content.trim().is_empty())
        .map(|turn| format!("{}: {}", turn.role.trim(), turn.content.trim()))
        .collect::<Vec<_>>();

    for attachment in &session.attachments {
        if let Some(truth_text) = attachment.truth_text.as_deref()
            && !truth_text.trim().is_empty()
        {
            rendered.push(format!(
                "attachment {} {} {} {}: {}",
                attachment.source_id,
                attachment.kind,
                attachment.mime,
                attachment.path.as_deref().unwrap_or(""),
                truth_text.trim()
            ));
        }
    }

    rendered.join("\n")
}

fn expected_ids(session_ids: Vec<String>, source_ids: Vec<String>) -> BTreeSet<String> {
    let mut ids = session_ids
        .iter()
        .chain(&source_ids)
        .filter_map(|id| {
            let trimmed = id.trim();
            (!trimmed.is_empty()).then(|| trimmed.to_string())
        })
        .collect::<BTreeSet<_>>();
    if ids.is_empty() {
        ids.extend(session_ids);
    }
    ids
}

fn is_relevant(row: &RankedRow, expected: &BTreeSet<String>) -> bool {
    expected.contains(&row.source_id) || expected.contains(&row.id)
}

fn hit_at(ranked: &[RankedRow], expected: &BTreeSet<String>, k: usize) -> bool {
    ranked.iter().take(k).any(|row| is_relevant(row, expected))
}

fn reciprocal_rank(ranked: &[RankedRow], expected: &BTreeSet<String>, k: usize) -> f64 {
    ranked
        .iter()
        .take(k)
        .find(|row| is_relevant(row, expected))
        .map(|row| 1.0 / row.rank as f64)
        .unwrap_or(0.0)
}

fn ndcg_at(ranked: &[RankedRow], expected: &BTreeSet<String>, k: usize) -> f64 {
    let dcg = ranked
        .iter()
        .take(k)
        .enumerate()
        .filter(|(_, row)| is_relevant(row, expected))
        .map(|(index, _)| 1.0 / ((index + 2) as f64).log2())
        .sum::<f64>();

    let ideal_hits = expected.len().min(k);
    if ideal_hits == 0 {
        return 0.0;
    }
    let ideal = (0..ideal_hits)
        .map(|index| 1.0 / ((index + 2) as f64).log2())
        .sum::<f64>();
    if ideal == 0.0 { 0.0 } else { dcg / ideal }
}

fn excerpt(content: &str) -> String {
    const LIMIT: usize = 220;
    let trimmed = content.trim();
    if trimmed.chars().count() <= LIMIT {
        return trimmed.to_string();
    }
    let mut out = trimmed.chars().take(LIMIT).collect::<String>();
    out.push('…');
    out
}

fn accumulate_group(groups: &mut BTreeMap<String, MetricAccumulator>, key: &str, row: &ResultRow) {
    let acc = match groups.get_mut(key) {
        Some(acc) => acc,
        None => groups.entry(key.to_owned()).or_default(),
    };
    accumulate(acc, row);
}

fn accumulate(acc: &mut MetricAccumulator, row: &ResultRow) {
    acc.count += 1;
    acc.recall_at_1 += if row.recall_at_1 { 1.0 } else { 0.0 };
    acc.recall_at_5 += if row.recall_at_5 { 1.0 } else { 0.0 };
    acc.recall_at_10 += if row.recall_at_10 { 1.0 } else { 0.0 };
    acc.mrr_at_10 += row.mrr_at_10;
    acc.ndcg_at_10 += row.ndcg_at_10;
    acc.ingest_ms += row.ingest_ms;
    acc.query_ms += row.query_ms;
}

impl MetricAccumulator {
    fn into_summary(self) -> MetricSummary {
        if self.count == 0 {
            return MetricSummary::default();
        }
        let count = self.count as f64;
        MetricSummary {
            count: self.count,
            recall_at_1: self.recall_at_1 / count,
            recall_at_5: self.recall_at_5 / count,
            recall_at_10: self.recall_at_10 / count,
            mrr_at_10: self.mrr_at_10 / count,
            ndcg_at_10: self.ndcg_at_10 / count,
            avg_ingest_ms: self.ingest_ms as f64 / count,
            avg_query_ms: self.query_ms as f64 / count,
        }
    }
}

fn into_summary_map(
    accumulators: BTreeMap<String, MetricAccumulator>,
) -> BTreeMap<String, MetricSummary> {
    accumulators
        .into_iter()
        .map(|(key, acc)| (key, acc.into_summary()))
        .collect()
}

fn default_summary_path(out: &Path) -> PathBuf {
    let mut raw = out.as_os_str().to_os_string();
    raw.push(".summary.json");
    PathBuf::from(raw)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::Value;

    #[test]
    fn retrieval_metrics_match_either_id_within_k() {
        let ranked = [("row-1", "source-1"), ("row-2", "source-2")]
            .into_iter()
            .enumerate()
            .map(|(index, (id, source_id))| RankedRow {
                rank: index + 1,
                id: id.to_owned(),
                source_id: source_id.to_owned(),
                score: 0.0,
                keyword_score: None,
                semantic_similarity: None,
                content_excerpt: String::new(),
            })
            .collect::<Vec<_>>();

        for (case, id, k, metrics) in [
            ("source only", Some("source-1"), 2, (true, 1.0, 1.0)),
            (
                "ID only",
                Some("row-2"),
                2,
                (true, 0.5, 1.0 / 3.0_f64.log2()),
            ),
            ("beyond k", Some("row-2"), 1, (false, 0.0, 0.0)),
            ("empty expected", None, 2, (false, 0.0, 0.0)),
        ] {
            let expected = id.into_iter().map(str::to_owned).collect();
            assert_eq!(
                (
                    hit_at(&ranked, &expected, k),
                    reciprocal_rank(&ranked, &expected, k),
                    ndcg_at(&ranked, &expected, k),
                ),
                metrics,
                "{case}",
            );
        }
    }

    #[tokio::test]
    async fn tri_memory_writes_reports_for_limited_jsonl() -> Result<()> {
        let dir = tempdir()?;
        let dataset = dir.path().join("dataset.jsonl");
        let out = dir.path().join("results/rows.jsonl");
        let summary_path = dir.path().join("reports/summary.json");
        let case = r#"{"question_id":"q1","language":"en","query_language":"en","corpus_language":"en","question_type":"fact","modality":"text","question":"strawberry","answer":"strawberry","expected_session_ids":[" s1 "],"haystack_sessions":[{"session_id":"s1","date":"2026-01-01","turns":[{"role":"user","content":"strawberry"}]}]}"#;
        fs::write(&dataset, format!("# header\n\n{case}\ninvalid JSON\n")).await?;

        run_tri_memory(
            &dataset,
            BenchMode::KeywordOnly,
            10,
            Some(1),
            &out,
            Some(&summary_path),
        )
        .await?;

        let result = fs::read_to_string(&out).await?;
        assert_eq!(result.lines().count(), 1);
        assert!(result.ends_with('\n'));
        let row: Value = serde_json::from_str(&result)?;
        assert_eq!(row["question_id"], "q1");
        assert_eq!(row["expected_ids"], serde_json::json!(["s1"]));
        assert_eq!(row["ranked"][0]["source_id"], "s1");
        assert_eq!(row["recall_at_1"], true);

        let summary: Value = serde_json::from_slice(&fs::read(summary_path).await?)?;
        assert_eq!(summary["questions"], 1);
        assert_eq!(summary["by_language"]["en"]["count"], 1);
        assert_eq!(summary["by_modality"]["text"]["count"], 1);
        assert_eq!(summary["by_question_type"]["fact"]["count"], 1);

        assert_eq!(
            load_cases(&dataset, None).await.unwrap_err().to_string(),
            "parsing JSONL line 4"
        );
        Ok(())
    }
}
