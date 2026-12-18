//! Conservative D01 subset: through-hole circles and straight, axis-aligned copper.
//! Contacts are exact shared endpoints. Unknown topology never authorizes an edit.
use super::*;
use std::collections::{HashMap, HashSet};

fn members<'a>(nets: &'a [Value], net: &str) -> Result<&'a [Value]> {
    let mut matches = nets.iter().filter(|n| n["name"] == net);
    let logical = matches
        .next()
        .context("No matching schematic net. Run checks with parity.")?;
    ensure!(matches.next().is_none(), "Ambiguous schematic net.");
    Ok(logical["members"]
        .as_array()
        .context("Missing netlist members")?)
}
fn terminals(p: &Project, nets: &[Value], net: &str) -> Result<()> {
    let mut intended = BTreeSet::new();
    for m in members(nets, net)? {
        let r = m["reference"].as_str().context("Missing reference")?;
        let n = m["pin"].as_str().context("Missing pin")?;
        let [pin] = p.terminal_rows(r, n, "pins")[..] else {
            bail!("Ambiguous symbol terminal {r}.{n}.")
        };
        let fp = p
            .footprint_for_pin(pin)
            .context("Unresolved package or sheet instance.")?;
        let [pad] = p.terminal_rows(r, n, "pads")[..] else {
            bail!("Missing or shared pad {r}.{n}. Check the footprint before routing.")
        };
        ensure!(
            fp["net_tie"] == false
                && fp["locked"] == false
                && pad["parent"] == fp["id"]
                && pad["board_net"] == net
                && intended.insert(pad["id"].as_str().context("Missing pad identity")?),
            "Conflicting, locked or duplicated terminal {r}.{n}."
        );
    }
    ensure!(
        intended.len() >= 2
            && p.net_items(net).filter(|v| v["pin"].is_string()).count() == intended.len(),
        "Board and schematic terminal sets disagree."
    );
    Ok(())
}

fn end(row: &Value) -> Result<Point> {
    Ok(serde_json::from_value(row["end_nm"].clone())?)
}
fn at(row: &Value) -> Result<Point> {
    coordinates(row).context("Missing board anchor.")
}
fn axis(a: Point, b: Point) -> bool {
    a != b && (a[0] == b[0] || a[1] == b[1])
}

// The supported net has one copper layer. Plated pads connect at their centers.
fn islands(p: &Project, net: &str, layer: &str) -> Result<usize> {
    let mut adj = HashMap::<Point, Vec<Point>>::new();
    for v in p.net_items(net) {
        let a = at(v)?;
        if v["pin"].is_string() {
            ensure!(
                v["mount"] == "thru_hole"
                    && v["shape"] == "circle"
                    && v["layers"]
                        .as_array()
                        .is_some_and(|ls| ls.iter().any(|l| l == "*.Cu")),
                "Only circular plated through pads are supported."
            );
            adj.entry(a).or_default();
        } else {
            ensure!(
                v["type"] == "segment" && v["layer"] == layer,
                "Mixed layers, vias or zones require manual inspection."
            );
            let b = end(v)?;
            ensure!(
                axis(a, b),
                "Only horizontal or vertical tracks are supported."
            );
            adj.entry(a).or_default().push(b);
            adj.entry(b).or_default().push(a);
        }
    }
    let mut seen = HashSet::new();
    let mut count = 0;
    for point in adj.keys() {
        if !seen.insert(*point) {
            continue;
        }
        count += 1;
        let mut stack = vec![*point];
        while let Some(a) = stack.pop() {
            for &b in &adj[&a] {
                if seen.insert(b) {
                    stack.push(b)
                }
            }
        }
    }
    Ok(count)
}

fn path_clear(p: &Project, net: &str, a: Point, b: Point, width: i64) -> Result<()> {
    ensure!(
        p.missing.is_empty()
            && p.copper_layers() == ["F.Cu", "B.Cu"]
            && p.rows["zones"].is_empty()
            && !p
                .files
                .keys()
                .any(|f| f.extension().is_some_and(|e| e == "kicad_dru")),
        "Custom rules, missing inputs, zones, keepouts or complex stacks require manual review."
    );
    let pcb = p.pcb.as_ref().context("No board")?;
    let bytes = bounded(&inside(&p.root, pcb)?, 64 << 20)?;
    ensure!(hash(&bytes) == p.files[pcb], "Board changed.");
    let root = sexp::parse(std::str::from_utf8(&bytes)?)?;
    let mut blocked = false;
    root.walk(&mut |n| {
        if matches!(
            n.name(),
            "zone"
                | "keepout"
                | "arc"
                | "gr_arc"
                | "gr_circle"
                | "gr_poly"
                | "rule_area"
                | "group"
                | "net_class"
                | "net_tie_pad_groups"
                | "teardrop"
                | "generated"
        ) || n.name() == "locked" && n.at(1) != "no"
            || (n.name().starts_with("fp_") || n.name().starts_with("gr_"))
                && (n.val("layer").ends_with(".Cu")
                    || n.val("layer") == "Edge.Cuts" && n.name() != "gr_rect")
        {
            blocked = true;
        }
    });
    ensure!(
        !blocked,
        "Locked or unsupported board features. Inspect the route manually."
    );
    // Conservative prefilter only. KiCad DRC is required for the actual rule set.
    let margin = (width + 1) / 2;
    let lo = [a[0].min(b[0]) - margin, a[1].min(b[1]) - margin];
    let hi = [a[0].max(b[0]) + margin, a[1].max(b[1]) + margin];
    let mut edges = 0;
    for row in p.rows["pads"].iter().chain(&p.rows["geometry"]) {
        let start = at(row)?;
        let stop = if row["pin"].is_string() {
            start
        } else {
            end(row)?
        };
        if row["layer"] == "Edge.Cuts" {
            edges += 1;
            ensure!(
                row["type"] == "gr_rect"
                    && (0..2)
                        .all(|i| start[i].min(stop[i]) < lo[i] && start[i].max(stop[i]) > hi[i]),
                "Requires a clear rectangular board outline."
            );
            continue;
        }
        ensure!(
            row["locked"] != true,
            "Locked geometry requires manual review."
        );
        let radius = if row["pin"].is_string() {
            ensure!(
                row["shape"] == "circle" && row["size_nm"][0] == row["size_nm"][1],
                "Unsupported pad geometry."
            );
            row["size_nm"][0].as_i64()
        } else if row["type"] == "via" || row["type"] == "segment" {
            row["width_nm"].as_i64()
        } else {
            continue;
        };
        let radius = (radius.filter(|w| *w > 0).context("Missing copper size")? + 1) / 2;
        if (0..2).any(|i| {
            start[i].min(stop[i]) - radius > hi[i] || start[i].max(stop[i]) + radius < lo[i]
        }) {
            continue;
        }
        ensure!(
            row["board_net"] == net && [start, stop].iter().any(|q| *q == a || *q == b),
            "Obstacle or unsupported contact in the proposed path."
        );
    }
    ensure!(edges == 1, "Missing or complex board outline.");
    Ok(())
}

pub(crate) fn plan(
    p: &Project,
    issues: &[Value],
    nets: &[Value],
    net: &str,
    rows: [&Value; 2],
) -> Result<Addition> {
    terminals(p, nets, net)?;
    ensure!(
        issues.len() == 1,
        "Resolve other findings and exclusions before automatic repair."
    );
    let (pad, other) = if rows[0]["pin"].is_string() {
        (rows[0], rows[1])
    } else {
        (rows[1], rows[0])
    };
    ensure!(
        pad["pin"].is_string(),
        "Requires at least one pad endpoint."
    );
    let a = at(pad)?;
    // At a coincident pad and track end KiCad may report either native UUID.
    // A pad pair needs a unique adjacent track to supply the width and layer.
    let (b, track) = if other["pin"].is_string() {
        let b = at(other)?;
        ensure!(axis(a, b), "Pads are not aligned.");
        let mut incident = p
            .anchors_at(a)
            .chain(p.anchors_at(b))
            .filter(|v| v["type"] == "segment" && v["board_net"] == net);
        let track = incident
            .next()
            .context("No adjacent trace to establish width and layer.")?;
        ensure!(
            incident.next().is_none(),
            "Multiple adjacent tracks. Check the route manually."
        );
        (b, track)
    } else {
        ensure!(
            other["type"] == "segment",
            "Only pads and track ends are supported."
        );
        let mut targets = [at(other)?, end(other)?]
            .into_iter()
            .filter(|q| axis(a, *q));
        let b = targets
            .next()
            .context("No aligned endpoint. Route manually.")?;
        ensure!(
            targets.next().is_none(),
            "Two aligned endpoints. Route manually."
        );
        (b, other)
    };
    let (a, b) = (a.min(b), a.max(b));
    let layer = track["layer"].as_str().context("Missing track layer")?;
    let width = track["width_nm"].as_i64().context("Missing track width")?;
    ensure!(
        (1..=50_000_000).contains(&width) && matches!(layer, "F.Cu" | "B.Cu"),
        "Unsupported layer or width."
    );
    ensure!(
        islands(p, net, layer)? == 2,
        "Expected exactly two endpoint islands."
    );
    path_clear(p, net, a, b, width)?;
    Ok(Addition::Segment {
        start_nm: a,
        end_nm: b,
        width_nm: width,
        net: net.into(),
        layer: layer.into(),
    })
}

/// Only invoked on current, recorded, manifest-linked reports with identical policy.
pub(crate) fn verify(a: &Evidence, b: &Evidence, dir: &Path, resolved: &Value) -> Result<Value> {
    let net = b.provenance["repair_net"]
        .as_str()
        .context("Missing repair net")?;
    let [problem] = a.problem_groups.as_slice() else {
        bail!("Not a single repair target")
    };
    ensure!(
        problem.net == net
            && problem.family == "D01"
            && problem.issue_keys.len() == 1
            && resolved["key"] == problem.issue_keys[0]
            && resolved["rule"] == "unconnected_items",
        "The targeted open was not resolved."
    );
    let segment = problem.segment.as_ref().context("No authorized segment")?;
    let Addition::Segment { layer, .. } = segment else {
        bail!("Expected one straight segment")
    };
    let before = Project::open(&a.project)?;
    let after = Project::open(&b.project)?;
    ensure!(
        before.revision == a.revision && after.revision == b.revision,
        "Revision changed."
    );
    let plan: Proposal = serde_json::from_slice(&bounded(&dir.join("changes.json"), 1 << 20)?)?;
    ensure!(
        plan.revision == before.revision
            && serde_json::to_value(&plan.additions)? == json!([segment]),
        "Unexpected plan."
    );
    let actual = after.rows["geometry"]
        .last()
        .context("Missing added track")?;
    let uuid = actual["uuid"]
        .as_str()
        .context("Missing added track identity")?;
    ensure!(
        uuid::Uuid::parse_str(uuid).is_ok()
            && after.board_item(uuid).is_some()
            && before.board_item(uuid).is_none(),
        "Unexpected track identity."
    );
    let input = String::from_utf8(bounded(
        &before
            .root
            .join(before.pcb.as_ref().context("Missing board")?),
        64 << 20,
    )?)?;
    let head = input
        .trim_end()
        .strip_suffix(')')
        .context("Invalid board")?;
    let expected = format!("{head}\n{}\n)\n", segment.render_id(&before, uuid)?);
    ensure!(
        b.source_board.as_deref() == Some(&hash(expected))
            && a.source_board.as_deref() == Some(&hash(input)),
        "Unexpected board delta."
    );
    let nets = operations::netlist(&dir.join("checks/preflight.net"))?;
    terminals(&before, &nets, net)?;
    terminals(&after, &nets, net)?;
    let old = islands(&before, net, layer)?;
    let new = islands(&after, net, layer)?;
    ensure!(
        old == 2 && new == 1 && before.fresh() && after.fresh(),
        "Unverified copper island delta."
    );
    Ok(
        json!({"family":"D01","net":net,"target":resolved["key"],"segment":segment,"added_uuid":uuid,
        "islands_before":old,"islands_after":new,"terminal_mapping_unchanged":true,"only_planned_segment_added":true,
        "scope":"One straight connection under the selected check profile. Review ignored checks separately."}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn coincident_pad_and_track_findings_produce_the_same_proposal() -> Result<()> {
        let source =
            Project::open(Path::new(env!("CARGO_MANIFEST_DIR")).join("../samples/01_Twin_RC"))?;
        let copy = tempfile::tempdir()?;
        for file in source.files.keys() {
            let target = copy.path().join(file);
            fs::create_dir_all(target.parent().unwrap())?;
            fs::copy(source.root.join(file), target)?;
        }
        let board = copy.path().join(source.pcb.unwrap());
        let text = fs::read_to_string(&board)?;
        let gap = text
            .lines()
            .filter(|s| !s.contains("0c47c99b-7a4b-5b62-a072-cdc2cfb5ee75"))
            .collect::<Vec<_>>()
            .join("\n");
        fs::write(&board, &gap)?;
        let p = Project::open(copy.path())?;
        let net = "/OUT1";
        let nets = [json!({"name":net,"members":[
            {"reference":"R2","pin":"2"},{"reference":"TP2","pin":"1"},{"reference":"C2","pin":"1"}
        ]})];
        let r = p.terminal_rows("R2", "2", "pads")[0];
        let tp = p.terminal_rows("TP2", "1", "pads")[0];
        let track = p.net_items(net).find(|v| v["type"] == "segment").unwrap();
        let expected = json!({"op":"segment","net":net,"width_nm":280000,"layer":"F.Cu",
            "start_nm":[157390000,101190000], "end_nm":[161200000,101190000]});
        for endpoints in [[tp, r], [r, tp], [track, r], [r, track]] {
            let issues = [
                json!({"key":"open","severity":"error","rule":"unconnected_items",
                "items":endpoints.map(|v| json!({"uuid":v["uuid"]}))}),
            ];
            let groups = problems::group(&p, &issues, &nets);
            assert_eq!(groups.len(), 1);
            assert_eq!(json!(groups[0].segment), expected);
            assert!(plan(&p, &[issues[0].clone(), json!({})], &nets, net, endpoints).is_err());
        }
        // A second coincident trace removes the unique source of width and layer.
        let extra = r#"(segment (start 161.2 101.19) (end 164 101.19) (width 0.3) (layer "F.Cu") (net 2) (uuid "12345678-1234-4321-8765-123456789abc"))"#;
        fs::write(
            &board,
            format!("{}\n{extra})", gap.strip_suffix(')').unwrap()),
        )?;
        let ambiguous = Project::open(copy.path())?;
        let endpoints = [
            ambiguous.terminal_rows("R2", "2", "pads")[0],
            ambiguous.terminal_rows("TP2", "1", "pads")[0],
        ];
        let reason = plan(&ambiguous, &[json!({})], &nets, net, endpoints).unwrap_err();
        assert!(reason.to_string().contains("Multiple adjacent tracks"));
        Ok(())
    }
}
