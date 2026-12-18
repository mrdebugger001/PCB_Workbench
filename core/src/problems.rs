//! Versioned KiCad 10 diagnostics. Preserve native findings, even when grouping is ambiguous.
use super::*;

#[derive(Debug, Clone, Serialize, Deserialize, JsonSchema)]
pub struct Problem {
    pub family: String,
    pub net: String,
    pub title: String,
    pub reason: String,
    pub links: Vec<(String, String)>,
    pub issue_keys: Vec<String>,
    pub segment: Option<Addition>,
    pub islands: Option<usize>,
}

fn mentions(issue: &Value, uuid: &Value) -> bool {
    uuid.as_str().is_some_and(|s| !s.is_empty())
        && issue["items"]
            .as_array()
            .is_some_and(|a| a.iter().any(|v| v["uuid"] == *uuid))
}
fn link(v: &Value, label: String) -> Option<(String, String)> {
    Some((label, v["id"].as_str()?.to_owned()))
}

fn missing(p: &Project, issues: &[Value], net: &str, r: &str, n: &str) -> Option<Problem> {
    if !p.terminal_rows(r, n, "pads").is_empty() {
        return None;
    }
    let [pin] = p.terminal_rows(r, n, "pins")[..] else {
        return None;
    };
    let fp = p.footprint_for_pin(pin)?;
    if !issues.iter().any(|i| {
        i["severity"] != "exclusion"
            && i["check"] == "parity"
            && i["rule"] == "net_conflict"
            && mentions(i, &fp["uuid"])
    }) {
        return None;
    }
    let terminal = format!("{r}.{n}");
    let mut links = vec![
        link(pin, format!("Pin {terminal}"))?,
        link(fp, format!("Footprint {r}"))?,
    ];
    let mut ids = vec![&fp["uuid"]];
    let mut reason =
        "No unique local library location. Verify the package, unit and numbering.".to_owned();
    if let [site] = p.terminal_rows(r, n, "expected_pads")[..]
        && let Some(at) = coordinates(site)
    {
        links.insert(0, link(site, format!("Expected {terminal}"))?);
        reason = format!(
            "Library position {:.3}, {:.3} mm.",
            at[0] as f64 / 1e6,
            at[1] as f64 / 1e6
        );
        for row in p.anchors_at(at) {
            if row["type"] == "segment" && row["board_net"] == net {
                ids.push(&row["uuid"]);
            } else if let Some(num) = row["pin"].as_str()
                && row["parent"] == fp["id"]
            {
                reason += &format!(" Found pad {num} there. Check numbering.");
                ids.push(&row["uuid"]);
                links.push(link(row, format!("Actual {r}.{num}"))?);
            }
        }
    }
    let issue_keys = issues
        .iter()
        .filter(|i| {
            i["severity"] != "exclusion"
                && matches!(
                    i["rule"].as_str(),
                    Some("net_conflict" | "lib_footprint_mismatch" | "track_dangling")
                )
                && ids.iter().any(|id| mentions(i, id))
        })
        .filter_map(|i| i["key"].as_str().map(str::to_owned))
        .collect();
    Some(Problem {
        family: "P02".into(),
        net: net.into(),
        title: format!("{terminal} missing or misnumbered"),
        reason: format!("{reason} Verify the footprint and sync the board before routing."),
        links,
        issue_keys,
        segment: None,
        islands: None,
    })
}

fn open(p: &Project, issues: &[Value], nets: &[Value], issue: &Value) -> Option<Problem> {
    let [a, b] = issue["items"].as_array()?.as_slice() else {
        return None;
    };
    let rows = [
        p.board_item(a["uuid"].as_str()?)?,
        p.board_item(b["uuid"].as_str()?)?,
    ];
    let net = rows[0]["board_net"].as_str()?;
    if net.is_empty() || rows[1]["board_net"] != net || rows[0]["id"] == rows[1]["id"] {
        return None;
    }
    let mut links = vec![];
    for row in rows {
        let label = if let (Some(r), Some(n)) = (row["reference"].as_str(), row["pin"].as_str()) {
            format!("{r}.{n}")
        } else {
            format!(
                "{} {}",
                row["layer"].as_str().unwrap_or("Board"),
                row["type"].as_str()?
            )
        };
        links.push(link(row, label)?);
    }
    let mut problem = Problem {
        family: "D01".into(),
        net: net.into(),
        title: "Open copper connection".into(),
        reason: String::new(),
        links,
        issue_keys: vec![issue["key"].as_str()?.into()],
        segment: None,
        islands: None,
    };
    match repair::plan(p, issues, nets, net, rows) {
        Ok(segment) => {
            problem.islands = Some(2);
            problem.reason =
                "KiCad found no copper path between the two islands. Check one straight track on a copy."
                    .into();
            problem.segment = Some(segment);
        }
        Err(err) => problem.reason = err.to_string(),
    }
    Some(problem)
}

pub(crate) fn group(p: &Project, issues: &[Value], nets: &[Value]) -> Vec<Problem> {
    let mut groups = vec![];
    if !issues.iter().any(|i| i["severity"] != "exclusion") {
        return groups;
    }
    for logical in nets {
        let Some(net) = logical["name"].as_str() else {
            continue;
        };
        for member in logical["members"].as_array().into_iter().flatten() {
            if let (Some(r), Some(n)) = (member["reference"].as_str(), member["pin"].as_str())
                && let Some(problem) = missing(p, issues, net, r, n)
            {
                groups.push(problem);
            }
        }
    }
    for issue in issues {
        if issue["rule"] == "unconnected_items"
            && issue["severity"] != "exclusion"
            && let Some(problem) = open(p, issues, nets, issue)
        {
            groups.push(problem);
        }
    }
    groups
}
