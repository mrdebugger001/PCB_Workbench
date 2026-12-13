//! Optional cross-invocation job control. IDs are caller-selected local names.
use super::*;
use std::fs::{File, OpenOptions};
pub struct Active {
    root: PathBuf,
    _lock: File,
    watch: tokio::task::JoinHandle<()>,
}
fn folder(out: &Path, id: &str) -> Result<PathBuf> {
    ensure!(
        !id.is_empty()
            && id.len() <= 64
            && id
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'),
        "invalid_request: job ID must contain 1-64 letters, digits, - or _"
    );
    Ok(out.join(format!("job-{id}")))
}
impl Active {
    pub fn begin(out: &Path, id: &str, revision: Option<&str>, token: Cancel) -> Result<Self> {
        let root = folder(out, id)?;
        fs::create_dir_all(out)?;
        fs::create_dir(&root).context("invalid_request: choose a new job ID")?;
        let lock = OpenOptions::new()
            .read(true)
            .write(true)
            .create_new(true)
            .open(root.join("running"))?;
        lock.lock()?;
        let mut reply = Reply::new(revision, json!({"job_id":id}));
        reply.execution = "running".into();
        reply.freshness = None;
        write_json(&root.join("status.json"), &reply)?;
        let signal = root.join("cancel");
        let watch = tokio::spawn(async move {
            loop {
                if signal.exists() {
                    token.stop();
                    break;
                }
                tokio::time::sleep(Duration::from_millis(60)).await;
            }
        });
        Ok(Self {
            root,
            _lock: lock,
            watch,
        })
    }
    pub fn finish(&self, r: &Reply) -> Result<()> {
        write_json(&self.root.join("status.json"), r)
    }
}
impl Drop for Active {
    fn drop(&mut self) {
        self.watch.abort()
    }
}
pub fn lookup(out: &Path, id: &str, cancel: bool) -> Result<Reply> {
    let root = folder(out, id)?;
    let mut reply: Reply = serde_json::from_slice(&bounded(&root.join("status.json"), 16 << 20)?)?;
    if reply.execution == "running" {
        let file = OpenOptions::new()
            .read(true)
            .write(true)
            .open(root.join("running"))?;
        if file.try_lock().is_ok() {
            reply.execution = "failed".into();
            reply.assessment = "blocked".into();
            reply.data["error"] = json!("interrupted")
        } else if cancel {
            if !root.join("cancel").exists() {
                File::create_new(root.join("cancel"))?;
            }
            reply.data["cancellation_requested"] = json!(true)
        }
    } else if let Some(path) = reply.data["report"].as_str() {
        reply.freshness = read_report(Path::new(path), &Page::default(), None)?.freshness;
    }
    reply.request_id = uid();
    Ok(reply)
}
