//! Revision-bound diagnostics shared by CLI and MCP.
use super::*;

pub async fn diagnose(p: &Project, job: &Job, engine: &Engine, profile: &str) -> Result<Reply> {
    check_with_profile(
        p,
        job,
        engine,
        &["erc".into(), "drc".into(), "parity".into()],
        profile.parse()?,
    )
    .await
}

pub async fn check_with_profile(
    p: &Project,
    job: &Job,
    engine: &Engine,
    checks: &[String],
    profile: CheckProfile,
) -> Result<Reply> {
    run_operation(
        p,
        job,
        engine,
        checks,
        None,
        RunOptions {
            profile,
            provenance: json!({"operation":"check"}),
            manifest_hash: None,
        },
    )
    .await
}

pub fn explain_issue(path: &Path, key: &str, root: Option<&Path>) -> Result<Reply> {
    let checked = lineage::CheckedReport::load(path, root)?;
    let e = &checked.evidence;
    let issue = e
        .issues
        .iter()
        .find(|v| v["key"] == key)
        .context("item_not_found: issue key")?;
    let mut reply = checked.page(path, &Page::default());
    let group = e
        .problem_groups
        .iter()
        .find(|g| g.issue_keys.iter().any(|k| k == key));
    let next = match issue["rule"].as_str().unwrap_or("") {
        "unconnected_items" => {
            "KiCad found no copper path between these items. Check their net assignments and schematic terminals, then inspect the route and any layer changes."
        }
        "shorting_items" => {
            "Compare the affected track net and pad pin against the schematic before changing the route."
        }
        "pin_not_connected" => {
            "Inspect the pin wiring and intended no-connect status in the schematic."
        }
        "hole_clearance" => {
            "Inspect the listed hole and copper coordinates against the configured minimum clearance."
        }
        _ => {
            "Inspect the listed native items and configured rule. Recheck a separate candidate after correction."
        }
    };
    reply.data = json!({"validation_reasons":checked.reasons,"issue":issue,"problem":group,"next_check":group.map_or(next,|g|&g.reason),"authority":"KiCad report","report":path});
    Ok(reply)
}
fn coverage(e: &Evidence) -> Result<Value> {
    let required: BTreeSet<_> = e.requested.iter().collect();
    ensure!(
        !required.is_empty()
            && required.len() == e.requested.len()
            && required == e.completed.iter().collect()
            && required.len() == e.completed.len()
            && required.len() == e.checks.len()
            && required.iter().all(|k| matches!(
                e.checks.get(*k).map(String::as_str),
                Some("passed" | "violated")
            ))
            && e.execution == "completed"
            && matches!(e.assessment.as_str(), "passed" | "violated")
            && e.request["policy"].is_object(),
        "incomplete checks"
    );
    let mut ignored = BTreeSet::new();
    for key in ["erc", "drc"] {
        if e.requested
            .iter()
            .any(|k| k == key || key == "drc" && k == "parity")
        {
            for item in e.rule_profile[format!("{key}_ignored")]
                .as_array()
                .context("unknown coverage")?
            {
                ignored.insert((key, item["key"].as_str().context("missing rule ID")?));
            }
        }
    }
    let mut exclusions: Vec<_> = e
        .issues
        .iter()
        .filter(|i| i["severity"] == "exclusion")
        .map(|i| {
            (
                &i["comparison_key"],
                &i["original_severity"],
                &i["exclusion_comment"],
            )
        })
        .map(|v| json!(v).to_string())
        .collect();
    exclusions.sort();
    ensure!(
        e.request["policy"]["profile"] != "strict" || ignored.is_empty() && exclusions.is_empty(),
        "strict coverage incomplete"
    );
    Ok(json!([ignored, exclusions]))
}

pub fn compare_reports(base: &Path, candidate: &Path, root: Option<&Path>) -> Result<Reply> {
    let before = lineage::CheckedReport::load(base, root)?;
    let after = lineage::CheckedReport::load(candidate, root)?;
    let a = &before.evidence;
    let b = &after.evidence;
    let mut reply = after.page(candidate, &Page::default());
    let mut reasons = vec![];
    for (side, report) in [("base", &before), ("candidate", &after)] {
        reasons.extend(report.reasons.iter().map(|r| format!("{side}:{r}")));
    }
    if a.freshness != "current" {
        reply.freshness = Some("stale".into());
    }
    let same = a.project_id == b.project_id && a.revision == b.revision;
    let linked = after
        .parent
        .as_ref()
        .is_some_and(|m| m.lineage_id == a.project_id && m.parent_revision == a.revision);
    if !same && !linked {
        reasons.push("unrelated_projects_or_revisions".into());
    }
    if a.engine.identity != b.engine.identity || a.engine.version != b.engine.version {
        reasons.push("engine_mismatch".into());
    }
    let (ap, bp) = (&a.request["policy"], &b.request["policy"]);
    if ap["profile"] != bp["profile"] {
        reasons.push("profile_mismatch".into());
    }
    if ap["checks"] != bp["checks"] {
        reasons.push("check_set_mismatch".into());
    }
    if ap["inputs"] != bp["inputs"] {
        reasons.push("rules_or_dependencies_changed".into());
    }
    if ap != bp || a.policy != b.policy || a.prepared_board != b.prepared_board {
        reasons.push("policy_or_scope_mismatch".into());
    }
    let (ac, bc) = (coverage(a), coverage(b));
    if ac.is_err() {
        reasons.push("base:incomplete_checks_or_coverage".into());
    }
    if bc.is_err() {
        reasons.push("candidate:incomplete_checks_or_coverage".into());
    }
    if let (Ok(x), Ok(y)) = (ac, bc)
        && x != y
    {
        reasons.push("coverage_mismatch".into());
    }
    let comparable = reasons.is_empty();
    if !comparable && reply.assessment == "passed" {
        reply.assessment = "blocked".into();
    }
    fn groups(e: &Evidence) -> BTreeMap<String, Vec<Value>> {
        let mut groups = BTreeMap::<String, Vec<Value>>::new();
        for v in &e.issues {
            let key = v["comparison_key"]
                .as_str()
                .unwrap_or_else(|| v["key"].as_str().unwrap_or("unknown"));
            groups.entry(key.into()).or_default().push(v.clone());
        }
        groups
    }
    let old = groups(a);
    let new = groups(b);
    let mut added = vec![];
    let mut resolved = vec![];
    let mut persistent = vec![];
    let mut ambiguous = vec![];
    for key in old.keys().chain(new.keys()).collect::<BTreeSet<_>>() {
        match (old.get(key), new.get(key)) {
            (Some(x), Some(y)) if x.len() == 1 && y.len() == 1 => {
                persistent.push(json!({"before":x[0],"after":y[0]}))
            }
            (Some(x), None) => resolved.extend(x.clone()),
            (None, Some(y)) => added.extend(y.clone()),
            (x, y) => ambiguous.push(json!({"before":x,"after":y})),
        }
    }
    reply.data = json!({"base":base,"candidate":candidate,"comparable":comparable,"reasons":reasons,"base_assessment":a.assessment,"candidate_assessment":b.assessment,"base_freshness":a.freshness,"candidate_freshness":b.freshness,"verified_fix":false,"new":added,"resolved":resolved,"persistent":persistent,"ambiguous":ambiguous,"base_coverage":a.rule_profile,"candidate_coverage":b.rule_profile,"limitations":["Differences are descriptive only. Recreated UUIDs can appear resolved. Design intent and physical connectivity require independent review."]});
    if b.provenance["operation"] == "repair_open"
        && linked
        && comparable
        && b.assessment == "passed"
        && b.issues.is_empty()
        && reply.data["resolved"]
            .as_array()
            .is_some_and(|rows| rows.len() == 1)
        && let Some(dir) = b.project.parent().and_then(Path::parent)
    {
        match repair::verify(a, b, dir, &reply.data["resolved"][0]) {
            Ok(proof) => {
                reply.data["repair"] = proof;
                reply.data["verified_fix"] = json!(true);
                reply.data["limitations"] = json!([
                    "Only the reported straight connection was verified. Review coverage, exclusions and remaining design requirements."
                ]);
            }
            Err(e) => reply.data["reasons"]
                .as_array_mut()
                .unwrap()
                .push(json!(e.to_string())),
        }
    }
    Ok(reply)
}

pub fn comparison_summary(diff: &Reply) -> Value {
    let d = &diff.data;
    let count = |key: &str| d[key].as_array().map_or(0, Vec::len);
    json!({"comparable":d["comparable"], "reasons":d["reasons"],
        "base_assessment":d["base_assessment"],"candidate_assessment":d["candidate_assessment"],
        "new":count("new"), "resolved":count("resolved"), "persistent":count("persistent"),
        "ambiguous":count("ambiguous"), "verified_fix":d["verified_fix"],"repair":d["repair"]})
}
