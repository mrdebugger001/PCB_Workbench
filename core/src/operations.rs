use super::*;
use walkdir::WalkDir;

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Export {
    pub kind: String,
    pub page: Option<String>,
    pub layers: Option<Vec<String>>,
}
impl Export {
    pub fn new(kind: &str) -> Self {
        Self {
            kind: kind.into(),
            page: None,
            layers: None,
        }
    }
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Evidence {
    pub schema_version: String,
    pub tool_version: String,
    pub report_id: String,
    pub project_id: String,
    pub project: PathBuf,
    pub revision: String,
    pub fingerprint: String,
    pub engine: Engine,
    pub source_board: Option<String>,
    pub prepared_board: Option<String>,
    pub request: Value,
    pub requested: Vec<String>,
    pub completed: Vec<String>,
    pub checks: BTreeMap<String, String>,
    pub assessment: String,
    pub execution: String,
    pub freshness: String,
    pub policy: String,
    pub rule_profile: Value,
    pub limitations: Vec<String>,
    pub issues: Vec<Value>,
    pub traces: Vec<Trace>,
    pub artifacts: BTreeMap<PathBuf, String>,
    pub provenance: Value,
}
pub fn artifacts(dir: &Path) -> Result<BTreeMap<PathBuf, String>> {
    let mut files = BTreeMap::new();
    for file in WalkDir::new(dir) {
        let f = file?;
        if f.file_type().is_file() && f.file_name() != "report.json" {
            files.insert(f.path().strip_prefix(dir)?.to_owned(), hash_file(f.path())?);
        }
    }
    Ok(files)
}
pub fn fingerprint(p: &Project, e: &Engine, checks: &[String], export: Option<&Export>) -> String {
    hash(serde_json::to_vec(&("1.1.0", &p.id, &p.revision, e, checks, export)).unwrap())
}
impl Evidence {
    pub fn page(&self, path: &Path, page: &Page) -> Reply {
        let mut counts = BTreeMap::<&str, usize>::new();
        for v in &self.issues {
            *counts
                .entry(v["severity"].as_str().unwrap_or("unknown"))
                .or_default() += 1;
        }
        let mut reply = Reply::new(
            Some(&self.revision),
            json!({"report":path,"report_id":self.report_id,"project_id":self.project_id,"prepared_board":self.prepared_board,
            "requested":self.requested,"completed":self.completed,"checks":self.checks,"policy":self.policy,"limitations":self.limitations,"counts":counts,
            "issues":page.select(self.issues.iter()),"artifacts":self.artifacts,"engine":self.engine.version}),
        );
        reply.execution = self.execution.clone();
        reply.assessment = self.assessment.clone();
        reply.freshness = Some(self.freshness.clone());
        reply
    }
    pub fn read(path: &Path) -> Result<Self> {
        serde_json::from_slice(&bounded(path, 64 << 20)?)
            .context("parse_error: expected a Workbench report")
    }
    pub fn reusable(&self, path: &Path, key: &str) -> bool {
        self.fingerprint == key
            && self.execution == "completed"
            && matches!(self.assessment.as_str(), "passed" | "violated")
            && self.freshness == "current"
            && !self.artifacts.is_empty()
            && self.artifacts.iter().all(|(p, h)| {
                inside(path, p)
                    .and_then(|p| hash_file(&p))
                    .is_ok_and(|x| &x == h)
            })
    }
}
pub fn read_report(path: &Path, page: &Page, allowed_root: Option<&Path>) -> Result<Reply> {
    let mut e = Evidence::read(path)?;
    if !allowed_root.is_none_or(|root| inside(root, &e.project).is_ok())
        || !Project::open(&e.project)
            .is_ok_and(|p| p.revision == e.revision && p.id == e.project_id)
    {
        e.freshness = "stale".into()
    }
    Ok(e.page(path, page))
}
fn netlist(path: &Path) -> Result<Vec<Value>> {
    let b = bounded(path, 64 << 20)?;
    let n = sexp::parse(std::str::from_utf8(&b)?)?;
    ensure!(
        n.name() == "export" && n.get("components").is_some(),
        "engine_error: invalid netlist"
    );
    let nets = n
        .get("nets")
        .context("engine_error: missing netlist nets")?;
    Ok(nets.all("net").map(|net|{
        let members:Vec<_>=net.all("node").map(|node|json!({"reference":node.val("ref"),"pin":node.val("pin"),"type":node.val("pintype")})).collect();
        json!({"id":format!("logical:{}",net.val("code")),"name":net.val("name"),"members":members,"authority":"KiCad schematic netlist"})
    }).collect())
}
struct Work<'a> {
    p: &'a Project,
    job: &'a Job,
    dir: PathBuf,
    snap: tempfile::TempDir,
    e: Evidence,
}
const CHECK_FLAGS: &[&str] = &[
    "--format",
    "json",
    "--units",
    "mm",
    "--severity-all",
    "--exit-code-violations",
];
impl Work<'_> {
    fn input(&self, sch: bool) -> Result<PathBuf> {
        let rel = if sch {
            self.p
                .sch
                .as_ref()
                .context("missing_dependency: no schematic")
        } else {
            self.p.pcb.as_ref().context("missing_dependency: no board")
        }?;
        Ok(self.snap.path().join(rel))
    }
    async fn invoke(&mut self, op: &str, path: &Path, flags: &[&str]) -> Result<()> {
        let input = self.input(matches!(op, "erc" | "schematic" | "bom" | "netlist"))?;
        self.job.cancel.check()?;
        self.e
            .engine
            .run(op, &input, path, flags, self.job, &mut self.e.traces)
            .await?;
        let t = self.e.traces.last().unwrap();
        let log = format!("{}\n{}", t.stdout, t.stderr).to_lowercase();
        ensure!(
            ![
                "error:",
                "failed to",
                "could not load",
                "unable to",
                "not annotated",
                "missing library"
            ]
            .iter()
            .any(|s| log.contains(s)),
            "engine_error: {op} diagnostics require review"
        );
        Ok(())
    }
    fn raw(&self, path: &Path, erc: bool) -> Result<Value> {
        let v: Value = serde_json::from_slice(&bounded(path, 48 << 20)?)
            .context("engine_error: invalid JSON report")?;
        let file = self.input(erc)?;
        ensure!(
            v["coordinate_units"] == "mm"
                && v["kicad_version"] == self.e.engine.version
                && v["source"].as_str() == file.file_name().and_then(|s| s.to_str())
                && v["included_severities"].as_array().is_some_and(|a| [
                    "error",
                    "warning",
                    "exclusion"
                ]
                .iter()
                .all(|key| a.iter().any(|x| x == key))),
            "engine_error: inconsistent report metadata or severities"
        );
        Ok(v)
    }
    fn issues(&self, group: &Value, check: &str, doc: &str, sheet: &str) -> Result<Vec<Value>> {
        let mut items = vec![];
        for v in group
            .as_array()
            .context("engine_error: missing violation array")?
        {
            let severity = v["severity"]
                .as_str()
                .context("engine_error: missing severity")?;
            ensure!(
                matches!(severity, "error" | "warning" | "exclusion" | "excluded")
                    && v["type"].is_string()
                    && v["description"].is_string(),
                "engine_error: unknown issue format"
            );
            let excluded = matches!(severity, "exclusion" | "excluded") || v["excluded"] == true;
            let key = hash(serde_json::to_vec(&(
                &self.p.revision,
                self.e.prepared_board.as_ref(),
                check,
                doc,
                sheet,
                v,
            ))?);
            items.push(json!({"key":key,"check":check,"rule":v["type"],"severity":if excluded{"exclusion"}else{severity},
                "message":v["description"],"document":doc,"sheet":sheet,"units":"mm","items":v["items"],"original_severity":severity,"exclusion_comment":v.get("comment").or_else(||v.get("exclusion_comment"))}));
        }
        Ok(items)
    }
    fn finish_check(&mut self, check: &str, items: Vec<Value>) {
        let status = if items.iter().any(|v| v["severity"] != "exclusion") {
            "violated"
        } else {
            "passed"
        };
        self.e.checks.insert(check.into(), status.into());
        self.e.completed.push(check.into());
        self.e.issues.extend(items);
    }
    async fn erc(&mut self) -> Result<()> {
        let path = self.dir.join("erc.json");
        self.invoke("erc", &path, CHECK_FLAGS).await?;
        let v = self.raw(&path, true)?;
        let mut items = vec![];
        let sheets = v["sheets"]
            .as_array()
            .context("engine_error: missing sheet checks")?;
        ensure!(
            !sheets.is_empty() && sheets.len() == self.p.rows["sheets"].len(),
            "engine_error: incomplete ERC hierarchy"
        );
        for sheet in sheets {
            let id = sheet["uuid_path"]
                .as_str()
                .context("engine_error: no sheet path")?;
            let row = self.p.rows["sheets"]
                .iter()
                .find(|x| x["sheet"] == id)
                .context("engine_error: unknown sheet instance")?;
            items.extend(self.issues(
                &sheet["violations"],
                "erc",
                row["document"].as_str().unwrap_or(""),
                id,
            )?);
        }
        ensure!(
            self.e.traces.last().unwrap().exit != Some(5) || !items.is_empty(),
            "engine_error: reported violations without details"
        );
        self.e.rule_profile["erc_ignored"] = v["ignored_checks"].clone();
        self.finish_check("erc", items);
        Ok(())
    }
    async fn parity_preflight(&mut self) -> Result<()> {
        self.e.engine.require("parity")?;
        self.input(true)?;
        ensure!(
            !self.p.rows["components"].is_empty()
                && self.p.rows["components"].iter().all(|c| c["reference"]
                    .as_str()
                    .is_some_and(|s| !s.is_empty() && !s.contains('?'))),
            "missing_dependency: parity requires annotated symbols"
        );
        let path = self.dir.join("preflight.net");
        self.invoke("netlist", &path, &[]).await?;
        ensure!(
            !netlist(&path)?.is_empty(),
            "engine_error: parity netlist has no nets"
        );
        Ok(())
    }
    async fn drc(&mut self, check: bool, parity: bool) -> Result<()> {
        let mut flags = CHECK_FLAGS.to_vec();
        if parity {
            flags.push("--schematic-parity")
        }
        let path = self.dir.join("drc.json");
        self.invoke("drc", &path, &flags).await?;
        let v = self.raw(&path, false)?;
        let doc = v["source"].as_str().unwrap();
        let mut items = self.issues(&v["violations"], "drc", doc, "")?;
        items.extend(self.issues(&v["unconnected_items"], "drc", doc, "")?);
        let t = self.e.traces.last().unwrap();
        let mut parity_items = vec![];
        if parity {
            parity_items = self.issues(&v["schematic_parity"], "parity", doc, "")?;
            let marker = format!("Found {} schematic parity issues", parity_items.len());
            ensure!(
                t.stdout
                    .lines()
                    .chain(t.stderr.lines())
                    .any(|s| s.trim() == marker),
                "unverified: no explicit KiCad parity completion evidence"
            );
        }
        ensure!(
            t.exit != Some(5) || !items.is_empty() || !parity_items.is_empty(),
            "engine_error: reported violations without details"
        );
        self.e.rule_profile["drc_ignored"] = v["ignored_checks"].clone();
        if check {
            self.finish_check("drc", items)
        }
        if parity {
            self.finish_check("parity", parity_items)
        }
        Ok(())
    }
    async fn prepare(&mut self) -> Result<()> {
        self.e.engine.require("prepare")?;
        let board = self.input(false)?;
        let old = board.metadata()?.modified()?;
        let path = self.dir.join("refill.json");
        let mut flags = CHECK_FLAGS.to_vec();
        flags.extend(["--refill-zones", "--save-board"]);
        self.invoke("drc", &path, &flags).await?;
        let v = self.raw(&path, false)?;
        ensure!(
            v["violations"].is_array(),
            "engine_error: incomplete preparation"
        );
        let h = hash_file(&board)?;
        ensure!(
            board.metadata()?.modified()? != old || Some(&h) != self.e.source_board.as_ref(),
            "unverified: no saved board after refill"
        );
        fs::copy(board, self.dir.join("prepared.kicad_pcb"))?;
        self.e.prepared_board = Some(h);
        self.verify_frozen()
    }
    fn verify_frozen(&self) -> Result<()> {
        for (rel, h) in &self.p.files {
            let expected = if Some(rel) == self.p.pcb.as_ref() {
                self.e.prepared_board.as_ref().unwrap_or(h)
            } else {
                h
            };
            ensure!(
                &hash_file(&self.snap.path().join(rel))? == expected,
                "stale_revision: engine modified an input"
            );
        }
        Ok(())
    }
    async fn export(&mut self, x: &Export) -> Result<()> {
        let kind = &x.kind;
        match kind.as_str() {
            "netlist" => {
                let path = self.dir.join("design.net");
                self.invoke(kind, &path, &[]).await?;
                netlist(&path)?;
            }
            "bom" => self.invoke(kind, &self.dir.join("bom.csv"), &[]).await?,
            "board" => {
                let layers = x
                    .layers
                    .clone()
                    .unwrap_or_else(|| vec!["F.Cu".into(), "Edge.Cuts".into()]);
                ensure!(
                    !layers.is_empty()
                        && layers.iter().all(|s| self.p.rows["layers"]
                            .iter()
                            .any(|l| l["name"] == *s)
                            && !s.contains(',')
                            && !s.starts_with('-')),
                    "unsupported_operation: unknown layer"
                );
                self.invoke(
                    kind,
                    &self.dir.join("board.svg"),
                    &[
                        "--layers",
                        &layers.join(","),
                        "--mode-single",
                        "--page-size-mode",
                        "1",
                        "--exclude-drawing-sheet",
                    ],
                )
                .await?;
            }
            "schematic" => {
                let page = x.page.as_deref().unwrap_or("1");
                ensure!(
                    !page.is_empty()
                        && page.bytes().all(|b| b.is_ascii_digit())
                        && self.p.rows["sheets"].iter().any(|s| s["page"] == page),
                    "unsupported_operation: select an indexed numeric page"
                );
                let path = self.dir.join("sheet");
                fs::create_dir(&path)?;
                let mut matched = self.p.rows["sheets"].iter().filter(|v| v["page"] == page);
                let target = matched.next().context("missing_dependency: unknown page")?;
                ensure!(matched.next().is_none(), "unverified: ambiguous sheet page");
                if target == &self.p.rows["sheets"][0] {
                    self.invoke(kind, &path, &["--pages", page, "--exclude-drawing-sheet"])
                        .await?;
                } else {
                    // On 10.0.8 --pages 2 can silently plot the root. Defer the hierarchy
                    // export until requested and accept only the expected named instance.
                    let all = tempfile::tempdir()?;
                    self.invoke(kind, all.path(), &["--exclude-drawing-sheet"])
                        .await?;
                    let expected = format!("{}.svg", target["plot_stem"].as_str().unwrap_or(""));
                    ensure!(
                        self.p.rows["sheets"]
                            .iter()
                            .filter(|s| s["plot_stem"] == target["plot_stem"])
                            .count()
                            == 1,
                        "unverified: duplicate plot name"
                    );
                    let file = fs::read_dir(all.path())?
                        .filter_map(Result::ok)
                        .find(|f| f.file_name().to_str() == Some(expected.as_str()))
                        .context("unverified: no exact SVG match for sheet instance")?;
                    ensure!(
                        file.file_type()?.is_file(),
                        "unverified: invalid page output"
                    );
                    let svg = String::from_utf8(bounded(&file.path(), 48 << 20)?)?;
                    let refs: Vec<_> = self.p.rows["components"]
                        .iter()
                        .filter(|v| v["sheet"] == target["sheet"])
                        .filter_map(|v| v["reference"].as_str())
                        .filter(|s| !s.starts_with('#'))
                        .collect();
                    ensure!(
                        refs.is_empty() || refs.iter().any(|r| svg.contains(&format!(">{r}</"))),
                        "unverified: page references not present in SVG"
                    );
                    fs::copy(file.path(), path.join(expected))?;
                }
                ensure!(
                    fs::read_dir(path)?
                        .filter_map(Result::ok)
                        .filter(|f| f.path().extension().is_some_and(|s| s == "svg"))
                        .count()
                        == 1,
                    "engine_error: ambiguous SVG output"
                );
            }
            "gerbers" | "drill" | "manufacturing" => {
                for op in ["gerbers", "drill"] {
                    if kind != op && kind != "manufacturing" {
                        continue;
                    }
                    self.verify_frozen()?;
                    let path = self.dir.join(op);
                    fs::create_dir(&path)?;
                    self.invoke(op, &path, &[]).await?;
                    ensure!(
                        fs::read_dir(path)?.filter_map(Result::ok).any(|f| f
                            .metadata()
                            .is_ok_and(|m| m.len() > 0)
                            && f.path().extension().is_some_and(|s| if op == "drill" {
                                s == "drl"
                            } else {
                                s != "gbrjob"
                            })),
                        "engine_error: empty manufacturing output"
                    );
                }
            }
            _ => bail!("unsupported_operation: unknown export {kind}"),
        }
        Ok(())
    }
    async fn execute(&mut self, export: Option<&Export>) -> Result<()> {
        let manufacturing = export.is_some_and(|x| x.kind == "manufacturing");
        if !self.p.missing.is_empty() {
            self.e
                .limitations
                .push(format!("missing_dependency: {:?}", self.p.missing));
            if export.is_some_and(|x| {
                !matches!(x.kind.as_str(), "board" | "schematic" | "netlist" | "bom")
            }) || self.p.missing.iter().any(|m| {
                m.ends_with(".kicad_sch")
                    || m.starts_with("Unresolved or nonportable path")
                        && !m.contains("_3DMODEL_DIR")
            }) {
                bail!(
                    "missing_dependency: resolve project dependencies before verification or export"
                )
            }
        }
        if manufacturing {
            self.prepare().await?
        }
        let has = |s: &str| self.e.requested.iter().any(|x| x == s);
        let (erc, drc, mut parity) = (has("erc"), has("drc"), has("parity"));
        if erc {
            if self.p.sch.is_some() {
                self.erc().await?
            } else {
                self.e
                    .limitations
                    .push("missing_dependency: ERC needs a schematic".into());
            }
        }
        if parity && let Err(err) = self.parity_preflight().await {
            if !err.to_string().starts_with("missing_dependency")
                && !err.to_string().starts_with("unsupported_operation")
            {
                return Err(err);
            }
            if err.to_string().starts_with("unsupported") {
                self.e.checks.insert("parity".into(), "unsupported".into());
            }
            self.e.limitations.push(err.to_string());
            parity = false;
        }
        if drc || parity {
            if self.p.pcb.is_some() {
                self.drc(drc, parity).await?
            } else {
                self.e
                    .limitations
                    .push("missing_dependency: DRC and parity need a board".into())
            }
        }
        self.verify_frozen()?;
        self.e.assessment = if self.e.requested.is_empty() {
            "not_run"
        } else if !self.p.missing.is_empty() || self.e.completed.len() != self.e.requested.len() {
            "blocked"
        } else if self.e.checks.values().any(|s| s == "violated") {
            "violated"
        } else {
            "passed"
        }
        .into();
        if let Some(x) = export {
            if manufacturing && self.e.assessment != "passed" {
                self.e
                    .limitations
                    .push("Package withheld. Each required check must pass.".into())
            } else {
                self.export(x).await?;
                self.verify_frozen()?;
            }
        }
        Ok(())
    }
}
pub async fn operate(
    p: &Project,
    job: &Job,
    e: &Engine,
    checks: &[String],
    export: Option<&Export>,
    provenance: Value,
) -> Result<Reply> {
    let checks = if export.is_some_and(|x| x.kind == "manufacturing") {
        vec!["erc".into(), "drc".into(), "parity".into()]
    } else {
        checks.to_vec()
    };
    ensure!(
        (export.is_some() || !checks.is_empty())
            && checks
                .iter()
                .all(|s| matches!(s.as_str(), "erc" | "drc" | "parity"))
            && checks.iter().collect::<BTreeSet<_>>().len() == checks.len(),
        "unsupported_operation: choose distinct erc,drc,parity checks"
    );
    job.cancel.check()?;
    let snap = p.capture(&job.cancel)?;
    let dir = job.folder()?;
    let evidence=Evidence{schema_version:"1".into(),tool_version:env!("CARGO_PKG_VERSION").into(),report_id:job.id.clone(),project_id:p.id.clone(),project:p.source.clone(),
        revision:p.revision.clone(),fingerprint:fingerprint(p,e,&checks,export),engine:e.clone(),source_board:p.pcb.as_ref().map(|b|p.files[b].clone()),prepared_board:None,
        request:json!({"checks":checks,"export":export}),checks:checks.iter().map(|s|(s.clone(),"blocked".into())).collect(),requested:checks,completed:vec![],assessment:"blocked".into(),
        execution:"completed".into(),freshness:"current".into(),policy:"KiCad project rules. Errors and warnings fail. Exclusions retained without failing.".into(),
        rule_profile:json!({"source_hashes":p.files,"external_hashes":p.external}),limitations:vec!["Saved state only. Functional behavior, human review and hardware testing not assessed.".into()],
        issues:vec![],traces:vec![],artifacts:BTreeMap::new(),provenance};
    let mut work = Work {
        p,
        job,
        snap,
        dir,
        e: evidence,
    };
    work.e.limitations.extend(p.warnings.iter().cloned());
    if let Err(err) = work.execute(export).await {
        let failure = Reply::error(&err);
        work.e.execution = failure.execution;
        work.e.assessment = failure.assessment;
        work.e.limitations.push(format!("{err:#}"));
        work.e
            .limitations
            .push(format!("Failure code {}", failure.data["error"]));
        if work.e.assessment == "unsupported" {
            for v in work.e.checks.values_mut() {
                if v == "blocked" {
                    *v = "unsupported".into()
                }
            }
        }
    }
    if work.e.traces.iter().any(|t| t.over_soft_budget) {
        work.e
            .limitations
            .push("Engine exceeded its soft resident memory budget. See per-process trace.".into());
    }
    if !p.fresh() {
        work.e.freshness = "stale".into()
    }
    work.e.artifacts = artifacts(&work.dir)?;
    let path = work.dir.join("report.json");
    write_json(&path, &work.e)?;
    let mut reply = work.e.page(&path, &Page::default());
    if reply.execution != "completed" || reply.assessment == "blocked" {
        let reason = work
            .e
            .limitations
            .iter()
            .skip(1)
            .find(|l| l.split_once(':').is_some_and(|(c, _)| !c.contains(' ')))
            .cloned()
            .unwrap_or_else(|| "unverified: incomplete check".into());
        reply.data["error"] = json!(reason.split(':').next());
        reply.data["message"] = json!(reason);
    }
    Ok(reply)
}
// Read-through cache for presentation data and KiCad logical membership only.
pub async fn derived(p: &Project, e: &Engine, job: &Job, x: &Export) -> Result<Vec<u8>> {
    let key = fingerprint(p, e, &[], Some(x));
    let file = cache_dir().join(format!("view-{key}"));
    let checksum = file.with_extension("blake3");
    ensure!(p.fresh(), "stale_revision: reload the design");
    if job.cache
        && let Ok(data) = bounded(&file, 48 << 20)
        && fs::read_to_string(&checksum).is_ok_and(|h| h == hash(&data))
    {
        return Ok(data);
    }
    let tmp = tempfile::tempdir()?;
    let mut inner = job.clone();
    inner.out = tmp.path().into();
    inner.id = uid();
    let r = operate(p, &inner, e, &[], Some(x), Value::Null).await?;
    ensure!(
        r.execution == "completed" && r.freshness.as_deref() == Some("current"),
        "engine_error: {}",
        r.data["limitations"]
    );
    let ext = if x.kind == "netlist" { "net" } else { "svg" };
    let path = WalkDir::new(tmp.path())
        .into_iter()
        .filter_map(Result::ok)
        .map(|f| f.into_path())
        .find(|p| p.extension().is_some_and(|s| s == ext))
        .context("engine_error: missing rendered artifact")?;
    let bytes = bounded(&path, 48 << 20)?;
    if job.cache {
        fs::write(&file, &bytes)?;
        fs::write(checksum, hash(&bytes))?;
        let _ = trim_cache(false);
    }
    Ok(bytes)
}
pub async fn nets(p: &Project, e: &Engine, job: &Job) -> Result<Vec<Value>> {
    let bytes = derived(p, e, job, &Export::new("netlist")).await?;
    let mut f = tempfile::NamedTempFile::new()?;
    f.write_all(&bytes)?;
    netlist(f.path())
}
