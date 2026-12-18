//! Only the host's record of a run can authorize a candidate outside the project root.
use super::*;

#[derive(Serialize, Deserialize)]
pub(crate) struct Manifest {
    pub lineage_id: String,
    pub parent: PathBuf,
    pub parent_revision: String,
    pub candidate_id: String,
    pub candidate_revision: String,
    pub changes_hash: String,
}

// Bind the exact report bytes to their canonical location, outside the exported tree.
// Losing the local record leaves a readable historical report, never a trusted link.
fn record(path: &Path) -> PathBuf {
    cache_dir()
        .join("runs-v1")
        .join(hash(path.as_os_str().as_encoded_bytes()))
}

pub(crate) fn save_report(path: &Path, report: &Evidence) -> Result<()> {
    write_json(path, report)?;
    if !report.requested.is_empty() {
        write_json(&record(path), &hash(serde_json::to_vec_pretty(report)?))?;
    }
    Ok(())
}

pub(crate) fn recorded(path: &Path, bytes: &[u8]) -> bool {
    bounded(&record(path), 128)
        .ok()
        .and_then(|b| serde_json::from_slice::<String>(&b).ok())
        .is_some_and(|digest| digest == hash(bytes))
}

fn project_matches(root: Option<&Path>, path: &Path, id: &str, revision: &str) -> bool {
    root.is_none_or(|r| inside(r, path).is_ok_and(|p| p == path))
        && Project::open(path)
            .is_ok_and(|p| p.source == path && p.id == id && p.revision == revision)
}

fn verify_manifest(path: &Path, e: &Evidence, digest: &str) -> Result<Manifest> {
    ensure!(
        path.ends_with("checks/report.json"),
        "invalid candidate report path"
    );
    let run = path.parent().unwrap().parent().context("missing run")?;
    let local = |name: &str| -> Result<PathBuf> {
        let file = run.join(name);
        ensure!(inside(run, &file)? == file, "invalid run file");
        Ok(file)
    };
    let bytes = bounded(&local("manifest.json")?, 64 << 10)?;
    ensure!(hash(&bytes) == digest, "altered manifest");
    let m: Manifest = serde_json::from_slice(&bytes)?;
    ensure!(
        e.project_id == m.candidate_id
            && e.revision == m.candidate_revision
            && e.project.parent() == Some(run.join("candidate").as_path())
            && e.project.file_name() == m.parent.file_name()
            && hash_file(&local("changes.json")?)? == m.changes_hash,
        "candidate binding mismatch"
    );
    Ok(m)
}

pub(crate) struct CheckedReport {
    pub evidence: Evidence,
    pub parent: Option<Manifest>,
    pub reasons: Vec<&'static str>,
}

impl CheckedReport {
    pub fn load(path: &Path, root: Option<&Path>) -> Result<Self> {
        let path = dunce::canonicalize(path)?;
        let bytes = bounded(&path, 64 << 20)?;
        let mut e: Evidence =
            serde_json::from_slice(&bytes).context("parse_error: expected a Workbench report")?;
        let mut reasons = vec![];
        let trusted = recorded(&path, &bytes);
        let mut parent = None;
        if !trusted && !e.requested.is_empty() {
            reasons.push("unrecognized_or_modified_report");
        }
        if let Some(digest) = e.request["manifest_hash"].as_str() {
            if trusted {
                match verify_manifest(&path, &e, digest) {
                    Ok(m)
                        if project_matches(root, &m.parent, &m.lineage_id, &m.parent_revision) =>
                    {
                        parent = Some(m)
                    }
                    Ok(_) => reasons.push("stale_or_inaccessible_parent"),
                    Err(_) => reasons.push("invalid_candidate_manifest"),
                }
            } else {
                reasons.push("unverified_candidate");
            }
        }
        let allowed = if parent.is_some() {
            e.project.parent()
        } else {
            root
        };
        if e.freshness != "current"
            || !project_matches(allowed, &e.project, &e.project_id, &e.revision)
        {
            reasons.push("stale_or_inaccessible_project");
        }
        if trusted && !e.valid_artifacts(path.parent().unwrap()) {
            reasons.push("missing_or_modified_artifacts");
        }
        if !reasons.is_empty() {
            e.freshness = "stale".into();
        }
        Ok(Self {
            evidence: e,
            parent,
            reasons,
        })
    }
    pub fn page(&self, path: &Path, page: &Page) -> Reply {
        let mut r = self.evidence.page(path, page);
        r.data["validation_reasons"] = json!(self.reasons);
        r
    }
}
