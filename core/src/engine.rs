use crate::*;
use process_wrap::tokio::*;
use std::{
    process::Stdio,
    sync::atomic::{AtomicBool, Ordering},
    time::{Duration, Instant},
};
use tokio::io::{AsyncRead, AsyncReadExt};

#[derive(Clone, Default)]
pub struct Cancel(Arc<AtomicBool>);
impl Cancel {
    pub fn stop(&self) {
        self.0.store(true, Ordering::Release)
    }
    pub fn stopped(&self) -> bool {
        self.0.load(Ordering::Acquire)
    }
    pub fn check(&self) -> Result<()> {
        ensure!(!self.stopped(), "cancelled: job stopped");
        Ok(())
    }
}
#[derive(Serialize, Deserialize, Debug, Clone, JsonSchema)]
pub struct Trace {
    pub args: Vec<String>,
    pub exit: Option<i32>,
    pub ms: u128,
    pub stdout: String,
    pub stderr: String,
    pub truncated: bool,
    pub state: String,
    #[serde(default)]
    pub sampled_peak_resident_bytes: Option<u64>,
    #[serde(default)]
    pub over_soft_budget: bool,
    #[serde(default)]
    pub soft_budget_bytes: u64,
}
#[cfg(windows)]
fn memory(child: &tokio::process::Child) -> Option<u64> {
    use windows::Win32::{
        Foundation::HANDLE,
        System::ProcessStatus::{GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS},
    };
    let mut info = PROCESS_MEMORY_COUNTERS::default();
    let size = std::mem::size_of_val(&info) as u32;
    let handle = HANDLE(child.raw_handle()?);
    // SAFETY: the live child owns the borrowed handle. The buffer and length
    // match PROCESS_MEMORY_COUNTERS and the API does not retain its address.
    unsafe { GetProcessMemoryInfo(handle, &mut info, size) }.ok()?;
    Some(info.PeakWorkingSetSize as u64)
}
#[cfg(target_os = "linux")]
fn memory(child: &tokio::process::Child) -> Option<u64> {
    let s = fs::read_to_string(format!("/proc/{}/status", child.id()?)).ok()?;
    Some(
        s.lines()
            .find_map(|l| l.strip_prefix("VmHWM:"))?
            .split_whitespace()
            .next()?
            .parse::<u64>()
            .ok()?
            * 1024,
    )
}
#[cfg(not(any(windows, target_os = "linux")))]
fn memory(_child: &tokio::process::Child) -> Option<u64> {
    None
}
async fn collect(mut stream: impl AsyncRead + Unpin) -> (String, bool) {
    let mut tmp = [0; 8192];
    let mut bytes = Vec::new();
    let mut truncated = false;
    while let Ok(n) = stream.read(&mut tmp).await {
        if n == 0 {
            break;
        }
        let used = n.min(32768 - bytes.len());
        bytes.extend_from_slice(&tmp[..used]);
        truncated |= used < n;
    }
    (String::from_utf8_lossy(&bytes).into_owned(), truncated)
}
pub async fn process(
    exe: &Path,
    args: Vec<String>,
    cwd: &Path,
    cancel: &Cancel,
    timeout: Duration,
) -> Result<Trace> {
    cancel.check()?;
    let start = Instant::now();
    let mut cmd = TokioCommandWrap::with_new(exe, |c| {
        c.current_dir(cwd)
            .args(&args)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .env("LC_ALL", "C");
        let installed = cwd.join(".pcb-deps");
        if installed.is_dir() {
            for (var, dir) in [
                ("SYMBOL_DIR", "symbols"),
                ("FOOTPRINT_DIR", "footprints"),
                ("3DMODEL_DIR", "3dmodels"),
            ] {
                let folder = installed.join(dir);
                if folder.is_dir() {
                    for version in [8, 9, 10] {
                        c.env(format!("KICAD{version}_{var}"), &folder);
                    }
                }
            }
        }
    });
    cmd.wrap(KillOnDrop);
    #[cfg(windows)]
    cmd.wrap(CreationFlags(
        windows::Win32::System::Threading::CREATE_NO_WINDOW,
    ))
    .wrap(JobObject);
    #[cfg(unix)]
    cmd.wrap(ProcessGroup::leader());
    let mut child = cmd
        .spawn()
        .with_context(|| format!("missing_engine: cannot start {}", exe.display()))?;
    let stdout = tokio::spawn(collect(child.stdout().take().unwrap()));
    let stderr = tokio::spawn(collect(child.stderr().take().unwrap()));
    let mut peak = None;
    let budget = std::env::var("PCB_ENGINE_MIB")
        .ok()
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(1536)
        .clamp(1, 1048576)
        << 20;
    let (exit, state) = loop {
        peak = peak.max(memory(child.inner()));
        tokio::select! {
            result=Box::into_pin(child.wait())=>break(result?.code(),"completed"),
            _=tokio::time::sleep(Duration::from_millis(35))=>{
                let size=fs::metadata(cwd.join("samples.raw")).map_or(0,|m|m.len());
                if cancel.stopped() || start.elapsed()>=timeout || size>32<<20{
                    Box::into_pin(child.kill()).await?;
                    break(None,if cancel.stopped(){"cancelled"}else if size>32<<20{"output_limit"}else{"timeout"})
                }
            }
        }
    };
    let ((stdout, a), (stderr, b)) = tokio::time::timeout(Duration::from_secs(1), async {
        Ok::<_, anyhow::Error>((stdout.await?, stderr.await?))
    })
    .await??;
    Ok(Trace {
        args,
        exit,
        ms: start.elapsed().as_millis(),
        stdout,
        stderr,
        truncated: a || b,
        state: state.into(),
        sampled_peak_resident_bytes: peak,
        soft_budget_bytes: budget,
        over_soft_budget: peak.is_some_and(|p| p > budget),
    })
}
pub fn locate(spice: bool) -> Option<PathBuf> {
    let key = if spice { "NGSPICE" } else { "KICAD_CLI" };
    if let Some(p) = std::env::var_os(key) {
        return dunce::canonicalize(p).ok().filter(|p| p.is_file());
    }
    let mut roots = vec![];
    if cfg!(windows) {
        roots.push(PathBuf::from(if spice {
            r"C:\Spice64\bin"
        } else {
            r"C:\Program Files\KiCad\10.0\bin"
        }));
    } else {
        roots.push(PathBuf::from("/usr/bin"))
    }
    if let Some(p) = std::env::var_os("PATH") {
        roots.extend(std::env::split_paths(&p).filter(|p| p.is_absolute()))
    }
    for root in roots {
        for file in if spice {
            &["ngspice_con", "ngspice"][..]
        } else {
            &["kicad-cli"][..]
        } {
            let p = root.join(format!("{}{}", file, std::env::consts::EXE_SUFFIX));
            if p.is_file() {
                return dunce::canonicalize(p).ok();
            }
        }
    }
    None
}

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Engine {
    pub path: PathBuf,
    pub version: String,
    pub supported: BTreeMap<String, bool>,
    pub identity: String,
}
const OPS: &[(&str, &str, &[&str])] = &[
    (
        "erc",
        "sch erc",
        &[
            "--format",
            "json",
            "--severity-all",
            "--exit-code-violations",
            "--units",
        ],
    ),
    (
        "drc",
        "pcb drc",
        &[
            "--format",
            "json",
            "--severity-all",
            "--exit-code-violations",
            "--units",
        ],
    ),
    ("netlist", "sch export netlist", &["kicadsexpr"]),
    ("bom", "sch export bom", &[]),
    (
        "schematic",
        "sch export svg",
        &["--pages", "--exclude-drawing-sheet"],
    ),
    (
        "board",
        "pcb export svg",
        &[
            "--layers",
            "--mode-single",
            "--page-size-mode",
            "--exclude-drawing-sheet",
        ],
    ),
    ("gerbers", "pcb export gerbers", &["--layers"]),
    ("drill", "pcb export drill", &["--format"]),
];
impl Engine {
    pub fn require(&self, op: &str) -> Result<()> {
        ensure!(
            self.version.starts_with("10.")
                && !self.version.contains('-')
                && self.supported.get(op) == Some(&true),
            "unsupported_operation: {op} on KiCad {}. Use stable KiCad 10.x",
            self.version
        );
        Ok(())
    }
    pub async fn detect() -> Result<Self> {
        let path = locate(false).context("missing_engine: install KiCad 10.x or set KICAD_CLI")?;
        let id = hash(format!("v5|{}|{}", path.display(), hash_file(&path)?));
        let cache = cache_dir().join(format!("probe-{id}.json"));
        // The content identity invalidates the probe after an executable change.
        if let Ok(bytes) = fs::read(&cache)
            && let Ok(e) = serde_json::from_slice::<Self>(&bytes)
            && e.identity == id
            && e.path == path
        {
            return Ok(e);
        }
        let temp = tempfile::tempdir()?;
        let run = |args| async {
            process(
                &path,
                args,
                temp.path(),
                &Cancel::default(),
                Duration::from_secs(15),
            )
            .await
        };
        let v = run(vec!["version".into()]).await?;
        let version = v.stdout.trim().to_string();
        ensure!(
            v.exit == Some(0) && !version.is_empty(),
            "engine_error: no version returned"
        );
        if let Ok(bytes) = fs::read(&cache)
            && let Ok(e) = serde_json::from_slice::<Self>(&bytes)
            && e.identity == id
            && e.version == version
            && e.path == path
        {
            return Ok(e);
        }
        let mut supported = BTreeMap::new();
        for &(key, cmd, flags) in OPS {
            let t = run(format!("{cmd} --help")
                .split_whitespace()
                .map(str::to_string)
                .collect())
            .await?;
            let help = t.stdout + &t.stderr;
            let valid = t.exit == Some(0)
                && help.contains("--output")
                && flags.iter().all(|flag| help.contains(flag));
            supported.insert(key.into(), valid);
            if key == "drc" {
                supported.insert(
                    "strict".into(),
                    valid && help.contains("--all-track-errors") && help.contains("--refill-zones"),
                );
                supported.insert(
                    "parity".into(),
                    valid && help.contains("--schematic-parity"),
                );
                supported.insert(
                    "prepare".into(),
                    valid && help.contains("--refill-zones") && help.contains("--save-board"),
                );
            }
        }
        let e = Self {
            path,
            version,
            identity: id,
            supported,
        };
        let _ = write_json(&cache, &e);
        Ok(e)
    }
    pub async fn run(
        &self,
        op: &str,
        input: &Path,
        out: &Path,
        options: &[&str],
        ctx: &Job,
        traces: &mut Vec<Trace>,
    ) -> Result<()> {
        self.require(op)?;
        let cmd = OPS
            .iter()
            .find(|(name, _, _)| *name == op)
            .context("unsupported_operation")?
            .1;
        let mut args: Vec<_> = cmd
            .split_whitespace()
            .chain(options.iter().copied())
            .map(str::to_owned)
            .collect();
        args.extend([
            "--output".into(),
            out.display().to_string(),
            input.display().to_string(),
        ]);
        let t = process(
            &self.path,
            args,
            input.parent().unwrap(),
            &ctx.cancel,
            ctx.timeout,
        )
        .await?;
        tracing::debug!(op, ms = t.ms, "engine finished");
        traces.push(t);
        let t = traces.last().unwrap();
        ensure!(t.state == "completed", "{}: {op} stopped", t.state);
        ensure!(
            t.exit == Some(0) || matches!(op, "drc" | "erc") && t.exit == Some(5),
            "engine_error: {op} exit {:?} {} {}",
            t.exit,
            t.stderr,
            t.stdout
        );
        ensure!(
            if out.is_dir() {
                fs::read_dir(out)?.next().is_some()
            } else {
                out.metadata().is_ok_and(|m| m.len() > 0)
            },
            "engine_error: no {op} output"
        );
        Ok(())
    }
}
pub async fn doctor() -> Value {
    let k = match Engine::detect().await {
        Ok(e) => json!(e),
        Err(e) => json!({"error":e.to_string()}),
    };
    let mut ng = json!({"error":"missing_engine: optional ngspice console executable. Set NGSPICE to its path."});
    if let Some(path) = locate(true)
        && let Ok(d) = tempfile::tempdir()
        && let Ok(t) = process(
            &path,
            vec!["-n".into(), "-v".into()],
            d.path(),
            &Cancel::default(),
            Duration::from_secs(5),
        )
        .await
        && t.exit == Some(0)
    {
        ng = json!({"path":path,"version":t.stdout.trim()});
    }
    json!({"kicad":k,"ngspice":ng,"formats":["kicad_pro","kicad_sch","kicad_pcb"],"ipc":false,"board_tools":["trace_net","measure","review_candidate"],"candidate_additions":["segment","via","text","line","rectangle"],"limits":["Saved files only","Typed additions on isolated candidate copies only. Full editing requires KiCad","Logical nets from KiCad only","No route reconstruction or functional certification"]})
}
