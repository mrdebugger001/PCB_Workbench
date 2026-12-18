use anyhow::{Context, Result, ensure};
use clap::{Args, Parser, Subcommand};
use serde_json::{Value, json};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
use workbench_core::*;
use workbench_runtime::{Command as Tool, Scheduler, lookup};
mod mcp;

#[derive(Parser)]
#[command(
    version,
    about = "Inspect saved KiCad projects and run revision-bound engineering checks"
)]
struct Cli {
    #[command(subcommand)]
    command: Command,
    /// Emit compact JSON (batch writes JSON Lines). Diagnostics go to stderr.
    #[arg(long, global = true)]
    json: bool,
    /// Reject input if the content revision differs.
    #[arg(long, global = true)]
    revision: Option<String>,
    /// Output root. Each job creates a unique subdirectory.
    #[arg(long, global = true, default_value = ".workbench")]
    out: PathBuf,
    /// Per engine process wall time in seconds.
    #[arg(long, global = true, default_value_t = 120)]
    timeout: u64,
    #[arg(long, global = true)]
    no_cache: bool,
    /// Track check, diagnose, repair-open, review-candidate, simulate or export with get-job and cancel-job.
    #[arg(long, global = true)]
    job_id: Option<String>,
}
#[derive(Args, Clone)]
struct Paging {
    #[arg(long, default_value_t = 0)]
    offset: usize,
    #[arg(long, default_value_t = 50)]
    limit: usize,
    #[arg(long)]
    filter: Option<String>,
    #[arg(long, value_delimiter = ',')]
    fields: Option<Vec<String>>,
}
impl Paging {
    fn page(&self) -> Page {
        Page {
            offset: Some(self.offset),
            limit: Some(self.limit),
            filter: self.filter.clone(),
            fields: self.fields.clone(),
        }
    }
}
#[derive(Subcommand)]
enum Command {
    /// Derive and check one supported straight copper repair in a new copy.
    RepairOpen {
        path: PathBuf,
        #[arg(long)]
        net: String,
        #[arg(long, default_value = "project")]
        profile: String,
    },
    /// Diagnose the saved project with explicit coverage.
    Diagnose {
        path: PathBuf,
        #[arg(long, default_value = "strict")]
        profile: String,
    },
    /// Explain one issue in a saved report.
    ExplainIssue {
        path: PathBuf,
        #[arg(long)]
        issue_key: String,
    },
    /// Compare two saved reports.
    CompareReports { base: PathBuf, candidate: PathBuf },
    /// Detect installed engines and supported flags.
    #[command(alias = "capabilities")]
    Doctor,
    /// Read a .kicad_pro, .kicad_sch, .kicad_pcb or directory.
    Inspect { path: PathBuf },
    /// Generate concrete plans for an unmodified Twin RC fixture under --out.
    TwinExamples { path: PathBuf },
    /// Trace a board net and sum straight tracks by layer.
    TraceNet {
        path: PathBuf,
        #[arg(long)]
        net: String,
        #[command(flatten)]
        page: Paging,
    },
    /// Measure between two board anchors by indexed ID.
    Measure {
        path: PathBuf,
        #[arg(long)]
        from: String,
        #[arg(long)]
        to: String,
    },
    /// Create and check a candidate copy from a revision-bound JSON change set.
    ReviewCandidate {
        path: PathBuf,
        #[arg(long)]
        plan: PathBuf,
        /// Apply the same project or strict policy to both copies.
        #[arg(long, default_value = "project")]
        profile: CheckProfile,
    },
    /// Query components, pins, sheets, footprints, pads, geometry, zones, texts, artwork, layers, board_nets or logical nets.
    Query {
        path: PathBuf,
        #[arg(long)]
        kind: String,
        #[command(flatten)]
        page: Paging,
    },
    /// Read an indexed item by its full identity.
    GetItem {
        path: PathBuf,
        #[arg(long)]
        id: String,
    },
    /// Run ERC, DRC and/or parity on an isolated copy.
    Check {
        path: PathBuf,
        #[arg(long, value_delimiter = ',', default_value = "erc,drc,parity")]
        checks: Vec<String>,
    },
    /// Reassess report freshness and show an issue page.
    Report {
        path: PathBuf,
        #[command(flatten)]
        page: Paging,
    },
    /// Export netlist, bom, schematic, board, gerbers, drill or checked manufacturing.
    Export {
        path: PathBuf,
        #[arg(long)]
        kind: String,
        #[arg(long)]
        page: Option<String>,
        #[arg(long, value_delimiter = ',')]
        layers: Option<Vec<String>>,
    },
    /// Run an explicit simulation specification with ngspice.
    Simulate {
        path: PathBuf,
        #[arg(long)]
        spec: PathBuf,
    },
    /// Stream checks for a directory or a JSON manifest. Resume matching evidence by default.
    Batch {
        path: PathBuf,
        #[arg(long, default_value_t = 1)]
        jobs: usize,
        #[arg(long, value_delimiter = ',', default_value = "erc,drc,parity")]
        checks: Vec<String>,
    },
    /// Read a running or finished named CLI job.
    GetJob { id: String },
    /// Signal a running named CLI job to stop.
    CancelJob { id: String },
    /// Serve typed local tools under declared roots.
    Mcp {
        #[arg(long, required = true)]
        stdio: bool,
        #[arg(long, default_value = ".")]
        root: PathBuf,
        #[arg(long, default_value_t = 1)]
        jobs: usize,
        #[arg(long, default_value_t = 12)]
        queue: usize,
    },
    /// Show JSON Schemas for replies, reports, simulation and exports.
    Schema,
    /// Remove Workbench cache entries. Reports stay in place.
    ClearCache,
}
fn open(path: &Path, expected: &Option<String>) -> Result<Project> {
    let p = Project::open(path)?;
    p.verify(expected.as_deref())?;
    Ok(p)
}
async fn query(p: &Project, kind: &str, page: &Page, job: &Job) -> Result<Reply> {
    let data = if kind == "nets" {
        page.select(shared_nets(p, &Engine::detect().await?, job).await?.iter())
    } else {
        p.query(kind, page)?
    };
    Ok(Reply::new(Some(&p.revision), data))
}
async fn get_item(p: &Project, id: &str, job: &Job) -> Result<Reply> {
    let data = if id.starts_with("logical:") {
        nets(p, &Engine::detect().await?, job)
            .await?
            .into_iter()
            .find(|v| v["id"] == id)
            .context("item_not_found: net")?
    } else {
        p.item(id)?.clone()
    };
    Ok(Reply::new(Some(&p.revision), data))
}
fn code(r: &Reply) -> u8 {
    if matches!(r.execution.as_str(), "queued" | "running") {
        return 0;
    }
    if r.execution != "completed"
        || r.freshness.as_deref() == Some("stale")
        || matches!(r.assessment.as_str(), "blocked" | "unsupported")
    {
        2
    } else if r.assessment == "violated" {
        5
    } else {
        0
    }
}
fn print_reply(r: &Reply, compact: bool) {
    if compact {
        println!("{}", serde_json::to_string(r).unwrap())
    } else {
        println!("{}", serde_json::to_string_pretty(r).unwrap())
    }
}
async fn batch_one(
    path: PathBuf,
    engine: Arc<Engine>,
    job: Job,
    checks: Arc<Vec<String>>,
    meta: Value,
) -> Result<Reply> {
    let p = tokio::task::spawn_blocking(move || Project::open(path)).await??;
    let key = fingerprint(&p, &engine, &checks, None);
    let pointer = job.out.join(format!("resume-{key}.json"));
    if job.cache
        && let Ok(bytes) = bounded(&pointer, 4096)
        && let Ok(id) = serde_json::from_slice::<String>(&bytes)
        && id.len() == 36
        && id.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
    {
        let folder = dunce::canonicalize(&job.out)?.join(id);
        let path = folder.join("report.json");
        if let Ok(e) = Evidence::read_recorded(&path)
            && e.provenance == meta
            && e.reusable(&folder, &key)
        {
            let mut r = e.page(&path, &Page::default());
            r.data["reused"] = json!(true);
            return Ok(r);
        }
    }
    let mut r = operate(&p, &job, &engine, &checks, None, meta).await?;
    if r.execution == "completed" && r.freshness.as_deref() == Some("current") {
        write_json(&pointer, &job.id)?
    }
    r.data["reused"] = json!(false);
    Ok(r)
}
async fn batch(input: &Path, jobs: usize, job: &Job, checks: Vec<String>) -> Result<u8> {
    ensure!((1..=8).contains(&jobs), "invalid_request: jobs must be 1-8");
    let engine = Arc::new(Engine::detect().await?);
    let checks = Arc::new(checks);
    let mut queue = tokio::task::JoinSet::new();
    let source: Box<dyn Iterator<Item = Result<(PathBuf, Value)>>> = if input.is_dir() {
        Box::new(
            walkdir::WalkDir::new(input)
                .into_iter()
                .filter_map(|entry| match entry {
                    Err(e) => Some(Err(e.into())),
                    Ok(f)
                        if f.file_type().is_file()
                            && f.path().extension().is_some_and(|x| x == "kicad_pro") =>
                    {
                        Some(Ok((f.into_path(), Value::Null)))
                    }
                    _ => None,
                }),
        )
    } else {
        let list: Vec<Value> = serde_json::from_slice(&bounded(input, 16 << 20)?)?;
        let root = input.parent().unwrap_or(Path::new(".")).to_path_buf();
        Box::new(list.into_iter().map(move |v| {
            let path = root.join(
                v["path"]
                    .as_str()
                    .context("parse_error: entry requires path")?,
            );
            Ok((path, v))
        }))
    };
    let mut result = 0;
    let mut n = 0;
    let mut emit = |r: Result<Reply>| {
        let mut r = r.unwrap_or_else(|e| Reply::error(&e));
        if let Some(o) = r.data.as_object_mut() {
            o.remove("issues");
            o.remove("artifacts");
        }
        let rc = code(&r);
        if result == 0 || rc == 2 {
            result = rc
        }
        print_reply(&r, true);
    };
    for item in source {
        if job.cancel.stopped() {
            break;
        }
        let (path, meta) = match item {
            Ok(i) => i,
            Err(e) => {
                emit(Err(e));
                continue;
            }
        };
        n += 1;
        let mut j = job.clone();
        j.id = uid();
        queue.spawn(batch_one(path, engine.clone(), j, checks.clone(), meta));
        if queue.len() >= jobs {
            emit(queue.join_next().await.unwrap()?)
        }
    }
    while let Some(r) = queue.join_next().await {
        emit(r?)
    }
    job.cancel.check()?;
    ensure!(n > 0, "missing_dependency: no projects found");
    Ok(result)
}
async fn run(c: Cli) -> Result<u8> {
    let mut job = Job::new(c.out);
    job.cache = !c.no_cache;
    job.timeout = Duration::from_secs(c.timeout.clamp(1, 3600));
    let token = job.cancel.clone();
    tokio::spawn(async move {
        if tokio::signal::ctrl_c().await.is_ok() {
            token.stop()
        }
    });
    let load = |path: &Path| open(path, &c.revision);
    if let Some(id) = c.job_id {
        ensure!(
            matches!(
                c.command,
                Command::Check { .. }
                    | Command::Export { .. }
                    | Command::Simulate { .. }
                    | Command::ReviewCandidate { .. }
                    | Command::RepairOpen { .. }
                    | Command::Diagnose { .. }
            ),
            "invalid_request: --job-id requires a scheduled job"
        );
        job.id = id;
    }
    let scheduler = Scheduler::default();
    let reply = match c.command {
        Command::GetJob { id } => lookup(&job.out, &id, false, None)?,
        Command::CancelJob { id } => lookup(&job.out, &id, true, None)?,
        Command::RepairOpen { path, net, profile } => {
            scheduler
                .run(
                    &load(&path)?,
                    job,
                    Tool::Repair {
                        net,
                        profile: profile.parse()?,
                    },
                )
                .await?
        }
        Command::Diagnose { path, profile } => {
            scheduler
                .run(&load(&path)?, job, Tool::diagnose(profile.parse()?))
                .await?
        }
        Command::ExplainIssue { path, issue_key } => explain_issue(&path, &issue_key, None)?,
        Command::CompareReports { base, candidate } => compare_reports(&base, &candidate, None)?,
        Command::Doctor => Reply::new(None, doctor().await),
        Command::TwinExamples { path } => twin::generate(&load(&path)?, &job)?,
        Command::Inspect { path } => {
            let p = load(&path)?;
            Reply::new(Some(&p.revision), p.summary())
        }
        Command::TraceNet { path, net, page } => {
            let p = load(&path)?;
            Reply::new(Some(&p.revision), p.trace_net(&net, &page.page())?)
        }
        Command::Measure { path, from, to } => {
            let p = load(&path)?;
            Reply::new(Some(&p.revision), p.measure(&from, &to)?)
        }
        Command::ReviewCandidate {
            path,
            plan,
            profile,
        } => {
            let p = load(&path)?;
            let plan = twin::plan(&p, serde_json::from_slice(&bounded(&plan, 1 << 20)?)?)?;
            scheduler
                .run(&p, job, Tool::Candidate { plan, profile })
                .await?
        }
        Command::GetItem { path, id } => get_item(&load(&path)?, &id, &job).await?,
        Command::Query { path, kind, page } => {
            query(&load(&path)?, &kind, &page.page(), &job).await?
        }
        Command::Check { path, checks } => {
            scheduler
                .run(
                    &load(&path)?,
                    job,
                    Tool::Checks {
                        checks,
                        profile: CheckProfile::Project,
                    },
                )
                .await?
        }
        Command::Report { path, page } => read_report(&path, &page.page(), None)?,
        Command::Export {
            path,
            kind,
            page,
            layers,
        } => {
            scheduler
                .run(
                    &load(&path)?,
                    job,
                    Tool::Export {
                        export: Export { kind, page, layers },
                        profile: CheckProfile::Project,
                    },
                )
                .await?
        }
        Command::Simulate { path, spec } => {
            let p = load(&path)?;
            let spec = twin::spec(&p, Simulation::read(&spec)?)?;
            scheduler.run(&p, job, Tool::Simulate { spec }).await?
        }
        Command::ClearCache => Reply::new(None, json!({"remaining_bytes":trim_cache(true)?})),
        Command::Schema => Reply::new(
            None,
            json!({"proposal":schemars::schema_for!(Proposal),"reply":schemars::schema_for!(Reply),"report":schemars::schema_for!(Evidence),"simulation":schemars::schema_for!(Simulation),"export":schemars::schema_for!(Export)}),
        ),
        Command::Batch { path, jobs, checks } => return batch(&path, jobs, &job, checks).await,
        Command::Mcp {
            root, jobs, queue, ..
        } => {
            mcp::serve(&root, job, jobs, queue).await?;
            return Ok(0);
        }
    };
    print_reply(&reply, c.json);
    Ok(code(&reply))
}
#[tokio::main(worker_threads = 2)]
async fn main() -> std::process::ExitCode {
    tracing_subscriber::fmt()
        .with_writer(std::io::stderr)
        .with_max_level(tracing::Level::WARN)
        .init();
    let cli = Cli::parse();
    let compact = cli.json;
    let protocol = matches!(&cli.command, Command::Mcp { .. });
    let rc = run(cli).await.unwrap_or_else(|e| {
        if protocol {
            eprintln!("{e:#}")
        } else {
            print_reply(&Reply::error(&e), compact)
        }
        2
    });
    std::process::ExitCode::from(rc)
}
