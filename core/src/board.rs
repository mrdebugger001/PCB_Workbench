//! Board queries and opt-in additions in a separate project copy.
use super::*;
pub type Point = [i64; 2];

pub fn coordinates(v: &Value) -> Option<Point> {
    for k in ["position_nm", "start_nm"] {
        if let (Some(x), Some(y)) = (v[k][0].as_i64(), v[k][1].as_i64()) {
            return Some([x, y]);
        }
    }
    None
}

impl Project {
    pub fn copper_layers(&self) -> Vec<&str> {
        self.rows["layers"]
            .iter()
            .filter_map(|v| v["name"].as_str())
            .filter(|s| s.ends_with(".Cu"))
            .collect()
    }
    pub fn trace_net(&self, net: &str, page: &Page) -> Result<Value> {
        ensure!(
            !net.is_empty() && self.rows["board_nets"].iter().any(|n| n["name"] == net),
            "item_not_found: choose an assigned board net"
        );
        let members = ["pads", "geometry", "zones"]
            .into_iter()
            .flat_map(|k| self.rows[k].iter())
            .filter(|v| v["board_net"] == net);
        let mut lengths = BTreeMap::new();
        let (mut pads, mut segments, mut vias) = (0, 0, 0);
        for v in members.clone() {
            if v["type"] == "segment" {
                let [x, y] = coordinates(v).context("parse_error: segment")?;
                let [u, w]: Point = serde_json::from_value(v["end_nm"].clone())?;
                *lengths
                    .entry(v["layer"].as_str().unwrap_or_default())
                    .or_insert(0.) += ((u - x) as f64).hypot((w - y) as f64) / 1e6;
                segments += 1
            } else if v["type"] == "via" {
                vias += 1
            } else if v["pin"].is_string() {
                pads += 1
            }
        }
        Ok(
            json!({"net":net,"pads":pads,"segments":segments,"vias":vias,"length_by_layer_mm":lengths,"length_mm":lengths.values().sum::<f64>(),"members":page.select(members),"scope":"Sum of assigned straight segments. Excludes arcs, pours and via barrels. Use DRC to assess connectivity."}),
        )
    }
    pub fn measure(&self, from: &str, to: &str) -> Result<Value> {
        let a = self.item(from)?;
        let b = self.item(to)?;
        let point = |v: &Value| -> Result<Point> {
            ensure!(
                self.pcb.is_some() && v["document"] == json!(self.pcb),
                "unsupported_operation: use two board items"
            );
            coordinates(v).context("unsupported_operation: object has no board anchor")
        };
        let [x, y] = point(a)?;
        let [u, v] = point(b)?;
        let (dx, dy) = (u - x, v - y);
        Ok(
            json!({"from_nm":[x,y],"to_nm":[u,v],"delta_nm":[dx,dy],"distance_mm":(dx as f64).hypot(dy as f64)/1e6,"scope":"Board anchors, segment starts or first contour vertices. Not edge clearance."}),
        )
    }
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "op", rename_all = "snake_case", deny_unknown_fields)]
pub enum Addition {
    Segment {
        start_nm: Point,
        end_nm: Point,
        width_nm: i64,
        layer: String,
        net: String,
    },
    Via {
        at_nm: Point,
        size_nm: i64,
        drill_nm: i64,
        net: String,
    },
    Text {
        at_nm: Point,
        layer: String,
        text: String,
    },
    Line {
        start_nm: Point,
        end_nm: Point,
        width_nm: i64,
        layer: String,
    },
    Rectangle {
        start_nm: Point,
        end_nm: Point,
        width_nm: i64,
        layer: String,
    },
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Proposal {
    pub revision: String,
    pub additions: Vec<Addition>,
}
fn mm(n: i64) -> Result<String> {
    ensure!(
        n.unsigned_abs() <= 2_000_000_000,
        "invalid_request: position outside ±2000 mm"
    );
    Ok(format!("{:.6}", n as f64 / 1e6))
}
fn xy([x, y]: Point) -> Result<String> {
    Ok(format!("{} {}", mm(x)?, mm(y)?))
}
fn width(w: i64) -> Result<String> {
    ensure!(
        (1..=50_000_000).contains(&w),
        "invalid_request: size must be positive and at most 50 mm"
    );
    mm(w)
}
fn quoted(s: &str) -> Result<String> {
    ensure!(
        !s.trim().is_empty() && s.len() <= 256 && !s.chars().any(char::is_control),
        "invalid_request: invalid name or text"
    );
    Ok(serde_json::to_string(s)?)
}
impl Addition {
    fn render(&self, p: &Project) -> Result<String> {
        let id = uid();
        let net_id = |net: &str| -> Result<String> {
            let v = p.rows["board_nets"]
                .iter()
                .find(|v| !net.is_empty() && v["name"] == net)
                .context("invalid_request: unknown board net")?;
            if let Some(code) = v["code"].as_str() {
                Ok(code.parse::<u32>()?.to_string())
            } else {
                quoted(net)
            }
        };
        let layer_id = |name: &str, copper: bool| -> Result<String> {
            ensure!(
                p.rows["layers"].iter().any(|v| v["name"] == name)
                    && if copper {
                        name.ends_with(".Cu")
                    } else {
                        matches!(
                            name,
                            "F.SilkS" | "B.SilkS" | "Dwgs.User" | "Cmts.User" | "F.Fab" | "B.Fab"
                        ) || name.starts_with("User.")
                    },
                "invalid_request: select an available {} layer",
                if copper {
                    "copper"
                } else {
                    "drawing or silkscreen"
                }
            );
            quoted(name)
        };
        let ends = |a, b| -> Result<String> {
            ensure!(a != b, "invalid_request: zero length");
            Ok(format!("(start {}) (end {})", xy(a)?, xy(b)?))
        };
        Ok(match self {
            Self::Segment {
                start_nm: a,
                end_nm: b,
                width_nm: w,
                layer,
                net,
            } => format!(
                "(segment {} (width {}) (layer {}) (net {}) (uuid \"{id}\"))",
                ends(*a, *b)?,
                width(*w)?,
                layer_id(layer, true)?,
                net_id(net)?
            ),
            Self::Via {
                at_nm: a,
                size_nm: s,
                drill_nm: d,
                net,
            } => {
                ensure!(d < s, "invalid_request: drill must be smaller than via");
                format!(
                    "(via (at {}) (size {}) (drill {}) (layers {} {}) (net {}) (uuid \"{id}\"))",
                    xy(*a)?,
                    width(*s)?,
                    width(*d)?,
                    layer_id("F.Cu", true)?,
                    layer_id("B.Cu", true)?,
                    net_id(net)?
                )
            }
            Self::Text {
                at_nm: a,
                layer,
                text,
            } => format!(
                "(gr_text {} (at {} 0) (layer {}) (uuid \"{id}\") (effects (font (size 1 1) (thickness 0.15)){}))",
                quoted(text)?,
                xy(*a)?,
                layer_id(layer, false)?,
                if layer.starts_with("B.") {
                    " (justify mirror)"
                } else {
                    ""
                }
            ),
            Self::Line {
                start_nm: a,
                end_nm: b,
                width_nm: w,
                layer,
            }
            | Self::Rectangle {
                start_nm: a,
                end_nm: b,
                width_nm: w,
                layer,
            } => {
                let rect = matches!(self, Self::Rectangle { .. });
                ensure!(
                    !rect || (a[0] != b[0] && a[1] != b[1]),
                    "invalid_request: empty rectangle"
                );
                format!(
                    "(gr_{} {} (stroke (width {}) (type default)) {} (layer {}) (uuid \"{id}\"))",
                    if rect { "rect" } else { "line" },
                    ends(*a, *b)?,
                    width(*w)?,
                    if rect { "(fill no)" } else { "" },
                    layer_id(layer, false)?
                )
            }
        })
    }
    pub fn validate(&self, p: &Project) -> Result<()> {
        self.render(p).map(drop)
    }
}

pub async fn review(p: &Project, plan: &Proposal, job: &Job, engine: &Engine) -> Result<Reply> {
    p.verify(Some(&plan.revision))?;
    ensure!(
        (1..=500).contains(&plan.additions.len()),
        "invalid_request: 1 to 500 additions"
    );
    let pcb = p
        .pcb
        .as_ref()
        .context("unsupported_operation: board required")?;
    let lines = plan
        .additions
        .iter()
        .map(|a| a.render(p))
        .collect::<Result<Vec<_>>>()?;
    let snap = p.capture(&job.cancel)?;
    let input = String::from_utf8(bounded(&snap.path().join(pcb), 64 << 20)?)?;
    let head = input
        .trim_end()
        .strip_suffix(')')
        .context("parse_error: expected board terminator")?;
    let output = format!("{head}\n{}\n)\n", lines.join("\n"));
    let root = sexp::parse(&output)?;
    ensure!(
        root.name() == "kicad_pcb"
            && root.list().len() == sexp::parse(&input)?.list().len() + lines.len(),
        "parse_error: invalid addition count"
    );
    let dir = job.folder()?;
    let copy = dir.join("candidate");
    fs::create_dir(&copy)?;
    for file in p.files.keys() {
        job.cancel.check()?;
        let dest = copy.join(file);
        fs::create_dir_all(dest.parent().unwrap())?;
        if file == pcb {
            fs::write(&dest, &output)?
        } else {
            fs::copy(snap.path().join(file), dest)?;
        }
    }
    let path = copy.join(p.source.strip_prefix(&p.root)?);
    let candidate = Project::open(&path)?;
    write_json(&dir.join("changes.json"), plan)?;
    let mut check = job.clone();
    check.out = dir.clone();
    check.id = "checks".into();
    let mut checks = vec!["drc".into()];
    if candidate.sch.is_some() {
        checks.extend(["erc".into(), "parity".into()]);
    }
    let mut result=operate(&candidate,&check,engine,&checks,None,json!({"source_revision":p.revision,"operation":"review_candidate","additions":plan.additions.len()})).await?;
    result.data["candidate"] = json!(path);
    result.data["source_revision"] = json!(&p.revision);
    result.data["changes"] = json!(dir.join("changes.json"));
    result.data["source_unchanged"] = json!(p.fresh());
    if result.data["source_unchanged"] != true {
        result.freshness = Some("stale".into())
    }
    Ok(result)
}
