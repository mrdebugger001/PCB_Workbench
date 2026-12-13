//! Literal two-terminal primitives only. The input text is never passed through to ngspice.
use super::*;
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum Analysis {
    Op,
    Dc {
        source: String,
        start: f64,
        stop: f64,
        step: f64,
    },
    Ac {
        points: u32,
        start_hz: f64,
        stop_hz: f64,
    },
    Transient {
        step_s: f64,
        stop_s: f64,
    },
}
#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Simulation {
    pub revision: String,
    pub deck: PathBuf,
    pub analysis: Analysis,
    pub pin_map: BTreeMap<String, [String; 2]>,
    pub observe: Vec<String>,
    #[serde(default)]
    pub parameters: BTreeMap<String, f64>,
    #[serde(default)]
    pub expected_last_v: BTreeMap<String, [f64; 2]>,
    #[serde(default)]
    pub models: Vec<PathBuf>,
}
fn identifier(s: &str) -> bool {
    !s.is_empty() && s.len() <= 48 && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_')
}
fn number(s: &str) -> Result<f64> {
    let n = s
        .parse::<f64>()
        .context("unsupported_input: use finite SI values, e.g. 1e-6")?;
    ensure!(
        n.is_finite() && n.abs() < 1e20,
        "unsupported_input: invalid numeric value"
    );
    Ok(n)
}
impl Simulation {
    pub fn read(path: &Path) -> Result<Self> {
        serde_json::from_slice(&bounded(path, 256 << 10)?).context("parse_error: simulation JSON")
    }
    fn generate(&self, body: &str) -> Result<String> {
        let mut nodes = BTreeSet::new();
        let mut seen = BTreeSet::new();
        let mut params = BTreeSet::new();
        let mut deck = String::from("PCB Workbench - ideal primitive models\n");
        for line in body
            .lines()
            .map(str::trim)
            .filter(|s| !s.is_empty() && !s.starts_with('*'))
        {
            let tokens = line.split_whitespace().collect::<Vec<_>>();
            ensure!(
                tokens.len() == 4 && tokens[..3].iter().all(|s| identifier(s)),
                "unsupported_input: require NAME NODE+ NODE- VALUE without directives"
            );
            let (name, a, b, value) = (tokens[0], tokens[1], tokens[2], tokens[3]);
            let ty = name.as_bytes()[0].to_ascii_uppercase();
            ensure!(
                matches!(ty, b'R' | b'C' | b'V' | b'I')
                    && seen.len() < 1024
                    && seen.insert(name.to_ascii_lowercase()),
                "unsupported_input: duplicate or unsupported primitive"
            );
            ensure!(
                self.pin_map
                    .get(name)
                    .is_some_and(|m| m[0] == a && m[1] == b)
                    && !a.eq_ignore_ascii_case(b),
                "pin_map_error: {name} needs matching distinct terminals"
            );
            nodes.insert(a);
            nodes.insert(b);
            let v = if let Some(v) = self.parameters.get(value) {
                ensure!(
                    identifier(value) && value.starts_with('_'),
                    "unsupported_input: parameter names start with _"
                );
                params.insert(value);
                *v
            } else {
                number(value)?
            };
            ensure!(
                v.is_finite() && (!matches!(ty, b'R' | b'C') || v > 0.),
                "unsupported_input: nonpositive passive value"
            );
            let ac = if ty == b'V' && matches!(self.analysis, Analysis::Ac { .. }) {
                " AC 1"
            } else {
                ""
            };
            deck.push_str(&format!("{name} {a} {b} {v:e}{ac}\n"));
        }
        ensure!(
            nodes.contains("0")
                && seen.len() == self.pin_map.len()
                && params.len() == self.parameters.len(),
            "pin_map_error: missing ground, unused models or parameters"
        );
        ensure!(
            (1..=8).contains(&self.observe.len())
                && self
                    .observe
                    .iter()
                    .all(|s| s != "0" && nodes.contains(s.as_str())),
            "unsupported_input: observe 1-8 known voltage nodes"
        );
        for (signal, [lo, hi]) in &self.expected_last_v {
            ensure!(
                self.observe.contains(signal) && lo <= hi,
                "unsupported_input: invalid assertion"
            )
        }
        deck.push_str(".option filetype=ascii\n.save");
        for s in &self.observe {
            deck.push_str(&format!(" v({s})"))
        }
        deck.push('\n');
        let command = match &self.analysis {
            Analysis::Op => ".op".into(),
            Analysis::Dc {
                source,
                start,
                stop,
                step,
            } => {
                ensure!(
                    source.starts_with(['V', 'v'])
                        && self.pin_map.contains_key(source)
                        && stop > start
                        && *step > 0.
                        && (stop - start) / step <= 50000.,
                    "unsupported_input: invalid DC sweep"
                );
                format!(".dc {source} {start:e} {stop:e} {step:e}")
            }
            Analysis::Ac {
                points,
                start_hz,
                stop_hz,
            } => {
                ensure!(
                    *start_hz > 0.
                        && stop_hz > start_hz
                        && (2..=50000).contains(points)
                        && seen.iter().filter(|x| x.starts_with('v')).count() == 1,
                    "unsupported_input: AC requires one 1 V source and positive linear sweep"
                );
                format!(".ac lin {points} {start_hz:e} {stop_hz:e}")
            }
            Analysis::Transient { step_s, stop_s } => {
                ensure!(
                    *step_s > 0. && stop_s > step_s && stop_s / step_s <= 25000.,
                    "unsupported_input: invalid transient interval"
                );
                format!(".tran {step_s:e} {stop_s:e} 0 {step_s:e} uic")
            }
        };
        Ok(format!("{deck}{command}\n.end\n"))
    }
    fn measure(&self, raw: &str) -> Result<(Value, &'static str)> {
        let (header, body) = raw
            .split_once("Values:")
            .context("engine_error: missing ASCII values")?;
        let vars = header
            .rsplit_once("Variables:")
            .context("engine_error: no variables")?
            .1
            .lines()
            .filter_map(|s| s.split_whitespace().nth(1))
            .map(str::to_lowercase)
            .collect::<Vec<_>>();
        let n: usize = header
            .lines()
            .find_map(|l| l.strip_prefix("No. Points:"))
            .context("engine_error: no points")?
            .trim()
            .parse()?;
        ensure!(
            (1..=150000).contains(&n) && !vars.is_empty(),
            "output_limit: invalid sample count"
        );
        let mut tokens = body.split_whitespace();
        let mut cols = vec![Vec::with_capacity(n); vars.len()];
        for i in 0..n {
            ensure!(
                tokens.next().is_some_and(|t| t.parse::<usize>() == Ok(i)),
                "engine_error: truncated simulation"
            );
            for col in &mut cols {
                let tok = tokens.next().context("engine_error: missing value")?;
                let val = if let Some((r, i)) = tok.split_once(',') {
                    number(r)?.hypot(number(i)?)
                } else {
                    number(tok)?
                };
                col.push(val);
            }
        }
        ensure!(
            tokens.next().is_none(),
            "engine_error: unexpected extra samples"
        );
        let mut signals = BTreeMap::new();
        let mut passes = true;
        for s in &self.observe {
            let name = format!("v({})", s.to_lowercase());
            let idx = vars
                .iter()
                .position(|v| *v == name)
                .context("engine_error: signal missing")?;
            let v = &cols[idx];
            let last = v[n - 1];
            let ok = self
                .expected_last_v
                .get(s)
                .map(|[lo, hi]| *lo <= last && last <= *hi);
            passes &= ok != Some(false);
            signals.insert(s,json!({"min_v":v.iter().copied().fold(f64::INFINITY,f64::min),"max_v":v.iter().copied().fold(f64::NEG_INFINITY,f64::max),"last_v":last,"within_range":ok}));
        }
        Ok((
            json!({"samples":n,"signals":signals,"ac_values":"magnitude in volts"}),
            if self.expected_last_v.is_empty() {
                "not_run"
            } else if passes {
                "passed"
            } else {
                "violated"
            },
        ))
    }
}
pub async fn simulate(p: &Project, spec: &Simulation, job: &Job) -> Result<Reply> {
    p.verify(Some(&spec.revision))?;
    let read = |f: &Path| -> Result<String> {
        ensure!(
            matches!(
                f.extension().and_then(|v| v.to_str()),
                Some("cir" | "sp" | "model")
            ),
            "unsupported_input: use .cir, .sp or .model"
        );
        Ok(String::from_utf8(bounded(
            &inside(&p.root, f)?,
            256 << 10,
        )?)?)
    };
    ensure!(
        spec.models.len() <= 16,
        "unsupported_input: too many model files"
    );
    let mut body = read(&spec.deck)?;
    for model in &spec.models {
        body.push('\n');
        body.push_str(&read(model)?)
    }
    let deck = spec.generate(&body)?;
    let engine = locate(true).context("missing_engine: set NGSPICE to the console executable")?;
    let dir = job.folder()?;
    fs::write(dir.join("analysis.cir"), &deck)?;
    write_json(&dir.join("spec.json"), spec)?;
    let trace = process(
        &engine,
        ["-n", "-b", "-r", "samples.raw", "analysis.cir"]
            .map(String::from)
            .to_vec(),
        &dir,
        &job.cancel,
        job.timeout.min(Duration::from_secs(60)),
    )
    .await?;
    write_json(&dir.join("diagnostics.json"), &trace)?;
    ensure!(
        trace.state == "completed",
        "{}: see {}",
        trace.state,
        dir.display()
    );
    let log = format!("{} {}", trace.stdout, trace.stderr).to_lowercase();
    ensure!(
        trace.exit == Some(0)
            && !trace.truncated
            && ![
                "error",
                "failed",
                "singular matrix",
                "convergence",
                "aborted",
                "timestep too small"
            ]
            .iter()
            .any(|s| log.contains(s)),
        "engine_error: simulation failed. See {}",
        dir.display()
    );
    let raw = bounded(&dir.join("samples.raw"), 32 << 20)?;
    let (stats, assessment) = spec.measure(std::str::from_utf8(&raw)?)?;
    let mut reply = Reply::new(
        Some(&p.revision),
        json!({"job":job.id,"dir":dir,"engine":engine,"engine_hash":hash_file(&engine)?,"input_hash":hash(body),"artifacts":artifacts(&dir)?,"measurements":stats,"scope":"Only stated voltage assertions on supplied primitive models. No schematic equivalence claim."}),
    );
    reply.assessment = assessment.into();
    if !p.fresh() {
        reply.freshness = Some("stale".into())
    }
    write_json(&dir.join("simulation.json"), &reply)?;
    Ok(reply)
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn rejects_directives_and_substitution() {
        let s = Simulation {
            revision: String::new(),
            deck: "divider.cir".into(),
            analysis: Analysis::Op,
            pin_map: BTreeMap::from([("V1".into(), ["a".into(), "0".into()])]),
            observe: vec!["a".into()],
            parameters: BTreeMap::new(),
            expected_last_v: BTreeMap::new(),
            models: vec![],
        };
        for line in [
            ".control",
            ".include x",
            "V1 a 0 $x",
            "V1 a 0 1\n.shell x",
            "V1 a 0 'cmd'",
            "V1 0 a 1",
            "V1 a 0 NaN",
        ] {
            assert!(s.generate(line).is_err())
        }
        assert!(s.generate("V1 a 0 1").is_ok());
    }
}
