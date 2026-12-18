//! Shared read-only inspection and evidence pipeline.
use anyhow::{Context, Result, bail, ensure};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::Arc,
    time::Duration,
};
mod model_binding;
pub use model_binding::*;
mod diagnostics;
pub use diagnostics::*;
mod board;
pub use board::*;
mod engine;
mod graph;
mod problems;
pub use problems::Problem;
mod lineage;
mod operations;
mod project;
mod repair;
mod sexp;
mod simulation;
pub mod twin;
pub use engine::*;
pub use operations::*;
pub use project::*;
pub use simulation::*;

pub fn uid() -> String {
    uuid::Uuid::new_v4().to_string()
}
pub fn hash(data: impl AsRef<[u8]>) -> String {
    blake3::hash(data.as_ref()).to_hex().to_string()
}
pub fn hash_file(path: &Path) -> Result<String> {
    let mut h = blake3::Hasher::new();
    let f = fs::File::open(path)?;
    ensure!(
        f.metadata()?.is_file(),
        "unsupported_input: regular file required"
    );
    h.update_reader(f)?;
    Ok(h.finalize().to_hex().to_string())
}
pub fn bounded(path: &Path, limit: u64) -> Result<Vec<u8>> {
    let mut v = Vec::new();
    let f =
        fs::File::open(path).with_context(|| format!("missing_dependency: {}", path.display()))?;
    ensure!(f.metadata()?.is_file(), "unsupported_input: not a file");
    f.take(limit + 1).read_to_end(&mut v)?;
    ensure!(
        v.len() as u64 <= limit,
        "unsupported_input: {} exceeds {limit} bytes",
        path.display()
    );
    Ok(v)
}
pub fn write_json(p: &Path, data: &impl Serialize) -> Result<()> {
    let base = p.parent().unwrap_or(Path::new("."));
    fs::create_dir_all(base)?;
    let mut tmp = tempfile::NamedTempFile::new_in(base)?;
    serde_json::to_writer_pretty(tmp.as_file_mut(), data)?;
    tmp.flush()?;
    tmp.persist(p)?;
    Ok(())
}
pub fn cache_dir() -> PathBuf {
    std::env::var_os("PCB_WORKBENCH_CACHE")
        .map(PathBuf::from)
        .unwrap_or_else(|| {
            std::env::var_os("LOCALAPPDATA")
                .or_else(|| std::env::var_os("XDG_CACHE_HOME"))
                .map(PathBuf::from)
                .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".cache")))
                .unwrap_or_else(std::env::temp_dir)
                .join("pcbworkbench-v1")
        })
}
pub fn trim_cache(clear: bool) -> Result<u64> {
    let root = cache_dir();
    if !root.exists() {
        return Ok(0);
    }
    let limit = if clear {
        0
    } else {
        std::env::var("PCB_CACHE_MIB")
            .ok()
            .and_then(|x| x.parse::<u64>().ok())
            .unwrap_or(128)
            .clamp(1, 16384)
            << 20
    };
    let mut entries = Vec::new();
    let mut total = 0;
    for f in fs::read_dir(root)? {
        let f = f?;
        let name = f.file_name();
        let name = name.to_string_lossy();
        if !f.file_type()?.is_file()
            || !["blob-", "probe-", "view-", "net-"].iter().any(|prefix| {
                name.strip_prefix(prefix).is_some_and(|s| {
                    s.split('.').next().is_some_and(|id| {
                        id.len() == 64 && id.bytes().all(|c| c.is_ascii_hexdigit())
                    })
                })
            })
        {
            continue;
        }
        let m = f.metadata()?;
        total += m.len();
        entries.push((m.modified()?, m.len(), f.path()));
    }
    entries.sort();
    for (_, n, p) in entries {
        if total <= limit {
            break;
        }
        if fs::remove_file(p).is_ok() {
            total -= n
        }
    }
    Ok(total)
}
pub fn inside(root: &Path, p: &Path) -> Result<PathBuf> {
    let full = dunce::canonicalize(root.join(p))
        .with_context(|| format!("missing_dependency: {}", p.display()))?;
    ensure!(full.starts_with(root), "outside_root: {}", p.display());
    Ok(full)
}

#[derive(Clone)]
pub struct Job {
    pub id: String,
    pub cancel: Cancel,
    pub timeout: Duration,
    pub out: PathBuf,
    pub cache: bool,
}
impl Job {
    pub fn new(out: PathBuf) -> Self {
        Self {
            id: uid(),
            cancel: Cancel::default(),
            timeout: Duration::from_secs(120),
            out,
            cache: true,
        }
    }
    pub fn folder(&self) -> Result<PathBuf> {
        fs::create_dir_all(&self.out)?;
        let path = dunce::canonicalize(&self.out)?.join(&self.id);
        fs::create_dir(&path)?;
        Ok(path)
    }
}
#[derive(Debug, Serialize, Deserialize, Clone, JsonSchema)]
pub struct Reply {
    pub schema_version: String,
    pub tool_version: String,
    pub request_id: String,
    pub revision: Option<String>,
    pub execution: String,
    pub assessment: String,
    pub freshness: Option<String>,
    pub data: Value,
}
impl Reply {
    pub fn new(revision: Option<&str>, data: Value) -> Self {
        Self {
            schema_version: "1".into(),
            tool_version: env!("CARGO_PKG_VERSION").into(),
            request_id: uid(),
            revision: revision.map(Into::into),
            execution: "completed".into(),
            assessment: "not_run".into(),
            freshness: revision.map(|_| "current".into()),
            data,
        }
    }
    pub fn error(e: &anyhow::Error) -> Self {
        let msg = format!("{e:#}");
        let code = msg
            .split(':')
            .next()
            .filter(|s| s.len() < 35 && s.chars().all(|c| c.is_ascii_lowercase() || c == '_'))
            .unwrap_or("operation_failed");
        let mut r = Self::new(None, json!({"error":code,"message":msg}));
        r.execution = match code {
            "timeout" => "timed_out",
            "cancelled" => "cancelled",
            _ => "failed",
        }
        .into();
        r.assessment = if code.starts_with("unsupported") {
            "unsupported"
        } else {
            "blocked"
        }
        .into();
        r
    }
}
#[derive(Debug, Default, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Page {
    pub offset: Option<usize>,
    pub limit: Option<usize>,
    pub filter: Option<String>,
    pub fields: Option<Vec<String>>,
}
impl Page {
    pub fn select<'a>(&self, rows: impl Iterator<Item = &'a Value>) -> Value {
        let skip = self.offset.unwrap_or(0);
        let n = self.limit.unwrap_or(50).clamp(1, 200);
        let filter = self.filter.clone().unwrap_or_default().to_lowercase();
        let mut total = 0;
        let mut items = vec![];
        for v in rows {
            if !filter.is_empty() && !v.to_string().to_lowercase().contains(&filter) {
                continue;
            }
            if total >= skip && items.len() < n {
                items.push(if let Some(fields) = &self.fields {
                    Value::Object(
                        fields
                            .iter()
                            .filter_map(|k| v.get(k).map(|x| (k.clone(), x.clone())))
                            .collect(),
                    )
                } else {
                    v.clone()
                })
            }
            total += 1;
        }
        let next = skip.saturating_add(items.len());
        json!({"items":items,"offset":skip,"total":total,"truncated":next<total,"next_offset":(next<total).then_some(next)})
    }
}
