//! The lock is held for the entire lifetime of a queued or running job.
//! Status and immutable input identity survive loss of a client or process.
use super::*;
use std::fs::{self, File};

fn folder(out: &Path, id: &str) -> Result<PathBuf> {
    ensure!(
        !id.is_empty()
            && id.len() <= 64
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_')),
        "invalid_request: job ID must contain 1-64 letters, digits, - or _"
    );
    Ok(out.join(format!("job-{id}")))
}

#[derive(Serialize, Deserialize)]
pub struct Input {
    pub source: PathBuf,
    pub revision: String,
    pub tool: String,
    pub fingerprint: String,
    pub submitted_ms: u64,
}

pub(crate) struct Record {
    dir: PathBuf,
    _lock: File,
    monitor: tokio::task::JoinHandle<()>,
}
impl Record {
    pub fn new(job: &Job, input: &Input, reply: &Reply) -> Result<Self> {
        let dir = folder(&job.out, &job.id)?;
        fs::create_dir_all(&job.out)?;
        fs::create_dir(&dir).context("invalid_request: choose a new job ID")?;
        let lock = File::options()
            .read(true)
            .write(true)
            .create_new(true)
            .open(dir.join("running"))?;
        lock.lock()?;
        write_json(&dir.join("input.json"), input)?;
        write_json(&dir.join("status.json"), reply)?;
        let signal = dir.join("cancel");
        let cancel = job.cancel.clone();
        let monitor = tokio::spawn(async move {
            loop {
                if signal.exists() {
                    cancel.stop();
                    break;
                }
                tokio::time::sleep(POLL).await;
            }
        });
        Ok(Self {
            dir,
            _lock: lock,
            monitor,
        })
    }
    pub fn save(&self, r: &Reply) -> Result<()> {
        write_json(&self.dir.join("status.json"), r)
    }
}
impl Drop for Record {
    fn drop(&mut self) {
        self.monitor.abort()
    }
}

pub fn lookup(out: &Path, id: &str, cancel: bool, root: Option<&Path>) -> Result<Reply> {
    let dir = folder(out, id)?;
    ensure!(
        dir.join("status.json").is_file(),
        "job_not_found: no saved status for {id}"
    );
    let out = dunce::canonicalize(out)?;
    let dir = folder(&out, id)?;
    ensure!(
        inside(&out, &dir)? == dir,
        "outside_root: invalid job folder"
    );
    let input_path = dir.join("input.json");
    let input = if input_path.exists() {
        Some(serde_json::from_slice::<Input>(&bounded(
            &inside(&dir, &input_path)?,
            65536,
        )?)?)
    } else {
        None
    };
    if let Some(root) = root {
        let entry = input
            .as_ref()
            .context("job_not_found: missing project binding")?;
        ensure!(
            entry.source.starts_with(root),
            "outside_root: unrelated job"
        );
    }
    let status = inside(&dir, Path::new("status.json"))?;
    let mut reply: Reply = serde_json::from_slice(&bounded(&status, 64 << 20)?)?;
    if matches!(reply.execution.as_str(), "queued" | "running") {
        let file = File::options()
            .read(true)
            .write(true)
            .open(inside(&dir, Path::new("running"))?)?;
        match file.try_lock() {
            Ok(()) => {
                // The previous owner might have finished between the first read and try_lock.
                reply = serde_json::from_slice(&bounded(&status, 64 << 20)?)?;
                if matches!(reply.execution.as_str(), "queued" | "running") {
                    reply.execution = "failed".into();
                    reply.assessment = "blocked".into();
                    reply.data["error"] = json!("interrupted");
                    write_json(&status, &reply)?;
                }
            }
            Err(std::fs::TryLockError::WouldBlock) => {
                if cancel {
                    if let Err(err) = File::create_new(dir.join("cancel"))
                        && err.kind() != std::io::ErrorKind::AlreadyExists
                    {
                        return Err(err.into());
                    }
                    reply.data["cancellation_requested"] = json!(true);
                }
                return Ok(reply);
            }
            Err(std::fs::TryLockError::Error(err)) => return Err(err.into()),
        }
    }
    if reply.freshness.as_deref() == Some("current") {
        if let Some(path) = reply.data["report"].as_str() {
            let path = inside(&out, Path::new(path))?;
            if let Some(base) = reply.data["baseline_report"].as_str() {
                let diff = compare_reports(&inside(&out, Path::new(base))?, &path, root)?;
                reply.data["comparison"] = comparison_summary(&diff);
                reply.freshness = diff.freshness;
            } else {
                reply.freshness = read_report(&path, &Page::default(), root)?.freshness;
            }
        } else if let Some(i) = input
            && !(root.is_none_or(|r| inside(r, &i.source).is_ok())
                && Project::open(&i.source)
                    .is_ok_and(|p| p.revision == i.revision && p.source == i.source))
        {
            reply.freshness = Some("stale".into());
        }
    }
    reply.request_id = uid();
    Ok(reply)
}
