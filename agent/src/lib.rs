//! Constrained action selection. Only the host binds project objects and creates jobs.
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::sync::Arc;
use tokio::sync::mpsc::Sender;
use workbench_core::*;
use workbench_runtime::{Command, Scheduler};
mod provider;
pub use provider::{Models, Provider};

#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub enum Mode {
    Ask,
    #[default]
    Diagnose,
    Build,
}
pub struct Request {
    pub text: String,
    pub net: String,
    pub selected: Option<Value>,
    pub finding_report: Option<std::path::PathBuf>,
    pub staged: Vec<Addition>,
    pub mode: Mode,
    pub profile: CheckProfile,
    pub provider: Provider,
    pub test: bool,
}
pub enum Event {
    Progress(String),
    Decision(String, Value),
    Receipt(Value),
    Done(Result<Box<Answer>>),
}
#[derive(Default)]
pub struct Answer {
    pub text: String,
    pub net: String,
    pub links: Vec<(String, String)>,
    pub report: Option<Reply>,
    pub label: Option<Addition>,
}
#[derive(Clone, Copy, PartialEq, Debug)]
enum Action {
    Overview,
    Trace,
    Check,
    Diagnose,
    Review,
    Repair,
    Selected,
    ComparePads,
}
struct Options {
    actions: Vec<(Action, String)>,
    guided: usize,
    net: String,
}
fn options(p: &Project, r: &Request) -> Result<Options> {
    let text = r.text.to_lowercase();
    let words = text
        .split(|c: char| c.is_whitespace() || ",!?;:\"'`".contains(c))
        .map(|v| v.trim_end_matches('.'))
        .collect::<Vec<_>>();
    let mut matches = vec![];
    for n in &p.rows["board_nets"] {
        if let Some(name) = n["name"].as_str().filter(|n| !n.is_empty()) {
            let key = name.to_lowercase();
            if words.contains(&key.as_str()) || words.contains(&key.trim_start_matches('/')) {
                matches.push(name)
            }
        }
    }
    ensure!(matches.len() < 2, "Choose one board net per question.");
    if let Some(unknown) = words.iter().find(|w| {
        w.starts_with('/')
            && !p.rows["board_nets"].iter().any(|v| {
                v["name"]
                    .as_str()
                    .is_some_and(|s| s.eq_ignore_ascii_case(w))
            })
    }) {
        bail!("No board net named {unknown}. Select a net or use its exact name.")
    }
    let repair = ["repair ", "fix ", "bridge "]
        .iter()
        .any(|prefix| text.trim_start().starts_with(prefix));
    if repair {
        ensure!(
            r.mode == Mode::Build,
            "Use Build to check a repair on a separate copy."
        );
        ensure!(
            r.staged.is_empty(),
            "Review or undo staged changes before attempting a repair."
        );
        ensure!(
            !matches.is_empty() || ["repair this net", "repair that net"].contains(&text.trim()),
            "Name the exact net to repair."
        );
    }
    let follow = repair
        || text.contains("pad")
        || text.contains("that net")
        || text.contains("this net")
        || text.contains("both ends")
        || text.contains("trace")
        || text.contains("disconnected");
    let net = matches
        .first()
        .copied()
        .unwrap_or(if follow { &r.net } else { "" })
        .to_owned();
    if repair {
        ensure!(
            !net.is_empty() && p.rows["board_nets"].iter().any(|n| n["name"] == net),
            "Choose a board net to repair."
        );
        return Ok(Options {
            actions: vec![
                (
                    Action::Diagnose,
                    format!("Inspect {net} without attempting any changes"),
                ),
                (
                    Action::Repair,
                    format!(
                        "Repair the open on {net} with one straight track and verify a separate copy"
                    ),
                ),
            ],
            guided: 1,
            net,
        });
    }
    let mut actions = vec![(
        Action::Overview,
        "Show a project overview (counts and layers only)".into(),
    )];
    let mut guided = Action::Overview;
    if !net.is_empty() {
        ensure!(
            p.rows["board_nets"].iter().any(|n| n["name"] == net),
            "Select a valid board net"
        );
        actions.push((
            Action::Trace,
            format!("Trace the board net {net} to its pads and copper"),
        ));
        guided = Action::Trace;
    } else if text.contains("trace") {
        bail!("Name or select the board net to trace.")
    }
    let checks = [
        "check",
        "diagnos",
        "drc",
        "erc",
        "parity",
        "disconnect",
        "broken",
        "missing",
        "fault",
        "open ",
        "violation",
        "issue",
        "wrong",
        "error",
        "problem",
        "why ",
    ]
    .iter()
    .any(|k| text.contains(k));
    let build = wants_label(&text)
        || text.contains("check staged")
        || text.contains("review staged")
        || text.contains("check copy");
    if text.contains("label") && !build && r.mode == Mode::Build {
        bail!(
            "For automatic placement, start with Stage label followed by the quoted label text. Otherwise place the label in Layout and ask to check staged changes."
        )
    }
    if build && r.mode != Mode::Build {
        bail!("Switch to Build to review a staged copy or place a label.")
    }
    if checks && r.mode == Mode::Ask && !text.contains("pad") {
        bail!("Switch to Diagnose to run KiCad checks.")
    }
    if r.mode != Mode::Ask {
        if !net.is_empty() && checks {
            actions.push((
                Action::Diagnose,
                format!("Diagnose {net} using board traces, schematic netlist and KiCad checks"),
            ));
            guided = Action::Diagnose;
        } else {
            actions.push((
                Action::Check,
                "Run all KiCad checks for defects on the entire board".into(),
            ));
            if checks {
                guided = Action::Check
            }
        }
    }
    if text.contains("pad") && (text.contains("what if") || text.contains("difference")) {
        actions.push((
            Action::ComparePads,
            "Explain how to tell a missing pad from an open trace".into(),
        ));
        guided = Action::ComparePads;
    }
    if r.selected.is_some() && matches.is_empty() {
        actions.push((
            Action::Selected,
            "Inspect the selected object or rule finding".into(),
        ));
        if text.contains("select") || text.contains("explain") {
            guided = Action::Selected
        }
    }
    if build {
        actions.push((
            Action::Review,
            "Stage the requested label or check the staged design on a separate copy".into(),
        ));
        guided = Action::Review;
    }
    if actions.len() == 1 {
        actions.push((
            Action::ComparePads,
            "Explain the difference between a missing pad and an open trace".into(),
        ));
    }
    Ok(Options {
        guided: actions.iter().position(|(a, _)| *a == guided).unwrap(),
        actions,
        net,
    })
}

pub fn reports() -> std::path::PathBuf {
    cache_dir().with_file_name("PCB Workbench Reports")
}

struct Turn<'a> {
    scheduler: &'a Scheduler,
    project: &'a Project,
    events: &'a Sender<Event>,
    cancel: &'a Cancel,
}
impl Turn<'_> {
    async fn step(&self, command: Command) -> Result<Reply> {
        self.cancel.check()?;
        let mut job = Job::new(reports());
        job.cancel = self.cancel.clone();
        let tool = command.name();
        let requested = match &command {
            Command::Checks { profile, .. }
            | Command::Repair { profile, .. }
            | Command::Candidate { profile, .. } => Some(*profile),
            _ => None,
        };
        self.events
            .send(Event::Progress(format!("Queued · {tool}")))
            .await?;
        let p = self.project;
        let mut ticket =
            self.scheduler
                .submit(job, p.source.clone(), p.revision.clone(), None, command)?;
        let r = loop {
            let r = ticket.updates.borrow_and_update().clone();
            if r.execution == "running" {
                self.events
                    .send(Event::Progress(format!("Running · {tool}")))
                    .await?
            }
            if !matches!(r.execution.as_str(), "queued" | "running") {
                break r;
            }
            ticket.updates.changed().await?;
        };
        let receipt = json!({
            "tool":tool,"job_id":r.data["job_id"],"execution":r.execution,
            "assessment":r.assessment,"freshness":r.freshness,"revision":r.revision,"ms":r.data["elapsed_ms"],"queue_ms":r.data["queue_ms"],"coalesced":r.data["coalesced"],
            "requested_profile":requested,"profile":r.data["profile"],"checks":r.data["checks"],"report":r.data["report"],"error":r.data["error"],
            "issue_key":r.data["issue"]["key"], "baseline":r.data["baseline_report"],
            "comparison":r.data["comparison"]
        });
        self.events.send(Event::Receipt(receipt)).await?;
        self.cancel.check()?;
        ensure!(
            r.execution == "completed",
            "{}",
            r.data["message"]
                .as_str()
                .unwrap_or("Tool execution failed. See the job record.")
        );
        ensure!(
            r.freshness.as_deref() == Some("current") && p.fresh(),
            "Stale result. Reload the saved project."
        );
        Ok(r)
    }
}

fn wants_label(text: &str) -> bool {
    [
        "stage label ",
        "stage a label ",
        "stage the label ",
        "place label ",
        "add label ",
        "add a label ",
    ]
    .iter()
    .any(|prefix| text.trim_start().starts_with(prefix))
}

fn label(p: &Project, text: &str) -> Result<Addition> {
    let (_, tail) = text.split_at(
        text.to_ascii_lowercase()
            .find("label")
            .context("Specify label text")?
            + 5,
    );
    let tail = tail.trim();
    let value = if let Some(s) = tail.strip_prefix('"') {
        s.split_once('"').context("Close the label quote")?.0
    } else {
        let end = [" in ", " on ", " and ", " at "]
            .iter()
            .filter_map(|sep| tail.find(sep))
            .min()
            .unwrap_or(tail.len());
        tail[..end].trim_end_matches('.')
    };
    ensure!(
        !value.is_empty()
            && value.len() <= 24
            && value
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || " ._-".contains(c)),
        "Use a short quoted label, for example label \"REV A\"."
    );
    ensure!(
        !text.to_lowercase().contains("back")
            && !text.to_lowercase().contains("b.silks")
            && !text.to_lowercase().contains(" at "),
        "Use Place → Label to choose the side and position, then ask to check staged changes."
    );
    // This preset is available only for the exact, digest-checked demonstration fixture.
    let plan = twin::plan(
        p,
        serde_json::from_str(include_str!("../../examples/twin-label.json"))?,
    )
    .context(
        "Select Place → Label, click the desired board location and ask to check staged changes.",
    )?;
    let Addition::Text { at_nm, layer, .. } = &plan.additions[0] else {
        bail!("Missing silkscreen preset")
    };
    Ok(Addition::Text {
        at_nm: *at_nm,
        layer: layer.clone(),
        text: value.into(),
    })
}
fn summary(r: &Reply) -> String {
    let d = &r.data;
    let status = |s: &str| d["checks"][s].as_str().unwrap_or("not run");
    let ignored = ["erc_ignored", "drc_ignored"]
        .iter()
        .map(|k| d["coverage"][k].as_array().map_or(0, Vec::len))
        .sum::<usize>();
    let total = d["issues"]["total"].as_u64().unwrap_or(0);
    let noun = if total == 1 { "finding" } else { "findings" };
    let mut text = format!(
        "ERC {} · DRC {} · parity {}.\n{total} {noun} under {} rules.",
        status("erc"),
        status("drc"),
        status("parity"),
        d["profile"].as_str().unwrap_or("project")
    );
    if ignored > 0 {
        text += &format!(" {ignored} checks ignored. Strict clearance is blocked.")
    }
    if r.assessment == "blocked" && d["error"] != "repair_blocked" {
        text += &format!(
            " {}",
            d["message"].as_str().unwrap_or("Coverage incomplete.")
        )
    }
    text
}

fn item_link(row: &Value) -> Option<(String, String)> {
    let name =
        if let (Some(reference), Some(pin)) = (row["reference"].as_str(), row["pin"].as_str()) {
            format!("{reference}.{pin}")
        } else {
            let kind = match row["type"].as_str()? {
                "segment" => "track",
                other => other,
            };
            format!("{} {kind}", row["layer"].as_str().unwrap_or("Board"))
        };
    Some((name, row["id"].as_str()?.into()))
}

fn endpoints(p: &Project, issue: &Value, net: Option<&str>) -> Option<Vec<(String, String)>> {
    issue["items"]
        .as_array()?
        .iter()
        .map(|item| {
            let uuid = item["uuid"].as_str().filter(|v| !v.is_empty())?;
            let hit = p.board_item(uuid)?;
            if net.is_some_and(|n| hit["board_net"] != n) {
                return None;
            }
            item_link(hit)
        })
        .collect()
}

fn groups(r: &Reply) -> Vec<Problem> {
    let source = r.data.get("source_evidence").unwrap_or(&r.data);
    serde_json::from_value(source["problem_groups"].clone()).unwrap_or_default()
}

fn explain_net(
    p: &Project,
    net: &str,
    logical: &Value,
    report: &Reply,
    links: &mut Vec<(String, String)>,
) -> String {
    let Some(members) = logical["nets"]
        .as_array()
        .and_then(|a| a.iter().find(|n| n["name"] == net))
        .and_then(|n| n["members"].as_array())
    else {
        return "No exact schematic net match. Inspect the netlist before routing.".into();
    };
    let mut missing = vec![];
    for m in members {
        let same = |v: &&Value| v["reference"] == m["reference"] && v["pin"] == m["pin"];
        let pads = p.rows["pads"].iter().filter(same).collect::<Vec<_>>();
        if pads.is_empty() {
            missing.push(format!(
                "{}.{}",
                m["reference"].as_str().unwrap_or("?"),
                m["pin"].as_str().unwrap_or("?")
            ))
        } else if pads.len() != 1 || pads[0]["board_net"] != net {
            return "The terminal mapping is ambiguous or disagrees with the board. Check footprint and pin mapping before routing.".into();
        }
    }
    if !missing.is_empty() {
        let mut details = String::new();
        for problem in groups(report)
            .into_iter()
            .filter(|g| g.family == "P02" && g.net == net)
        {
            links.extend(problem.links);
            details += &format!("\nP02 · {}", problem.reason);
        }
        return format!(
            "No board pad matches schematic terminal {}. Inspect the footprint and pin mapping before routing. Copper cannot replace a missing pad.{details}",
            missing.join(", ")
        );
    }
    let issues = report.data["issues"]["items"]
        .as_array()
        .into_iter()
        .flatten();
    for issue in issues {
        if issue["rule"] != "unconnected_items" || issue["severity"] == "exclusion" {
            continue;
        }
        if let Some(ends) = endpoints(p, issue, Some(net))
            && ends.len() == 2
            && ends[0].1 != ends[1].1
        {
            let message = format!(
                "KiCad found a copper gap on {net} between {} and {}. All {} schematic terminals have matching board pads. Inspect both ends before routing.",
                ends[0].0,
                ends[1].0,
                members.len()
            );
            links.retain(|(_, id)| !ends.iter().any(|e| &e.1 == id));
            links.splice(0..0, ends);
            return message;
        }
    }
    format!(
        "All {} schematic terminals match board pads. No confirmed copper gap in the displayed findings.",
        members.len()
    )
}

impl Turn<'_> {
    async fn selected(&self, r: Request, answer: &mut Answer) -> Result<()> {
        let p = self.project;

        let selected = r.selected.context("Select an item first")?;
        if let Some(id) = selected["id"].as_str() {
            let item = p.item(id)?;
            answer.text = format!(
                "{} {} · {}\n{}",
                item["reference"].as_str().unwrap_or("Object"),
                item["pin"].as_str().unwrap_or(""),
                item["value"]
                    .as_str()
                    .or(item["board_net"].as_str())
                    .unwrap_or(""),
                item["document"].as_str().unwrap_or("")
            );
            answer.links.push(("Locate selection".into(), id.into()));
        } else {
            let key = selected["key"].as_str().context("Select a finding")?;
            let report = r
                .finding_report
                .context("Reopen the report in Problems first.")?;
            let evidence = self
                .step(Command::Explain {
                    report,
                    key: key.into(),
                })
                .await?;
            let issue = &evidence.data["issue"];
            answer.links = serde_json::from_value::<Problem>(evidence.data["problem"].clone())
                .map(|g| g.links)
                .unwrap_or_else(|_| endpoints(p, issue, None).unwrap_or_default());
            answer.text = format!(
                "{} · {}\n{}",
                issue["rule"].as_str().unwrap_or("Finding"),
                issue["message"].as_str().unwrap_or(""),
                evidence.data["next_check"].as_str().unwrap_or("")
            );
        }

        Ok(())
    }

    async fn repair(&self, net: &str, r: Request, answer: &mut Answer) -> Result<()> {
        ensure!(
            r.mode == Mode::Build && r.staged.is_empty(),
            "Repair requires Build with no staged geometry."
        );
        let result = self
            .step(Command::Repair {
                net: net.into(),
                profile: r.profile,
            })
            .await?;
        let diff = &result.data["comparison"];
        answer.net = net.into();
        answer.text = if diff["verified_fix"] == true {
            format!(
                "D01 · Reconnected {net} on a separate copy. Two copper islands became one. Only the planned track was added.\n{} resolved · {} new. Original unchanged.",
                diff["resolved"], diff["new"]
            )
        } else if result.data["candidate"].is_string() {
            format!(
                "Candidate created. Repair remains unverified. Review coverage and findings. {}",
                diff["reasons"]
            )
        } else {
            result.data["message"]
                .as_str()
                .unwrap_or("No repair attempted.")
                .into()
        };
        if let Some(group) = groups(&result).into_iter().find(|g| g.net == net) {
            answer.links = group.links;
        }
        answer.text += &format!("\n{}", summary(&result));
        answer.report = Some(result);
        Ok(())
    }
    async fn review(&self, r: Request, answer: &mut Answer) -> Result<()> {
        let p = self.project;

        ensure!(r.mode == Mode::Build, "Build mode required");
        let mut additions = r.staged;
        if wants_label(&r.text.to_lowercase()) {
            ensure!(
                additions.is_empty(),
                "Review your existing staged changes first."
            );
            let op = label(p, &r.text)?;
            if let Addition::Text { text, at_nm, layer } = &op {
                answer.text = format!(
                    "“{text}” on {layer} at {:.2}, {:.2} mm. ",
                    at_nm[0] as f64 / 1e6,
                    at_nm[1] as f64 / 1e6
                );
                self.events
                    .send(Event::Progress(format!("Checking copy · {}", answer.text)))
                    .await?;
            }
            additions.push(op.clone());
            answer.label = Some(op);
        }
        ensure!(!additions.is_empty(), "Stage additions in Layout first.");
        let plan = Proposal {
            revision: p.revision.clone(),
            additions,
        };
        let result = self
            .step(Command::Candidate {
                plan,
                profile: r.profile,
            })
            .await?;
        answer.text += &summary(&result);
        let diff = &result.data["comparison"];
        answer.text += &if diff["comparable"] == true {
            format!(
                "\nCopy vs source · {} new, {} resolved, {} persistent. Original unchanged.",
                diff["new"], diff["resolved"], diff["persistent"]
            )
        } else {
            format!("\nComparison blocked · {}", diff["reasons"])
        };
        answer.report = Some(result);

        Ok(())
    }

    async fn inspect(
        &self,
        action: Action,
        net: &str,
        r: Request,
        answer: &mut Answer,
    ) -> Result<()> {
        let p = self.project;

        if action != Action::Check {
            let trace = self
                .step(Command::Trace {
                    net: net.into(),
                    page: Page {
                        limit: Some(200),
                        ..Default::default()
                    },
                })
                .await?;
            let d = &trace.data;
            answer.net = net.into();
            let count = |k: &str, noun: &str| {
                format!("{} {noun}{}", d[k], if d[k] == 1 { "" } else { "s" })
            };
            answer.text = format!(
                "{net} · {}, {}, {}. {:.2} mm of straight copper.",
                count("pads", "pad"),
                count("segments", "track"),
                count("vias", "via"),
                d["length_mm"].as_f64().unwrap_or_default()
            );
            answer.links = p
                .net_items(net)
                .filter(|v| v["pin"].is_string())
                .filter_map(item_link)
                .take(24)
                .collect();
            if action == Action::Trace {
                answer.text += " Net assignments alone do not prove continuity.";
            }
        }
        if action != Action::Trace {
            ensure!(r.mode != Mode::Ask, "Diagnose mode required");
            let checks = match (p.sch.is_some(), p.pcb.is_some()) {
                (true, true) => Command::diagnose(r.profile),
                (sch, _) => Command::Checks {
                    checks: vec![if sch { "erc" } else { "drc" }.into()],
                    profile: r.profile,
                },
            };
            let report = self.step(checks).await?;
            if action == Action::Diagnose && p.sch.is_some() {
                let logical = self.step(Command::Nets).await?;
                answer.text += &format!(
                    "\n{}\n",
                    explain_net(p, net, &logical.data, &report, &mut answer.links)
                );
            }
            answer.text += &summary(&report);
            answer.report = Some(report);
        }

        Ok(())
    }
}

pub async fn run(
    models: Models,
    scheduler: Scheduler,
    p: Option<Arc<Project>>,
    r: Request,
    cancel: Cancel,
    events: Sender<Event>,
) -> Result<Answer> {
    let mut answer = Answer::default();
    if r.test {
        let proof = models
            .decide(
                r.provider,
                "Check this board",
                &["Summarize the board".into(), "Run KiCad checks".into()],
                1,
                &events,
                &cancel,
            )
            .await?;
        let selected = proof["choice"].as_u64().context("No model choice")?;
        events
            .send(Event::Decision("Connection test".into(), proof))
            .await?;
        answer.text = format!(
            "{} responded. Test action {}.",
            r.provider.title(),
            if selected == 1 {
                "matched"
            } else {
                "did not match"
            }
        );
        return Ok(answer);
    }
    let p = p.context("Open a saved project to inspect a board or run checks.")?;
    ensure!(p.fresh(), "Reload the changed project.");
    let options = options(&p, &r)?;
    let choices = options
        .actions
        .iter()
        .map(|(_, label)| label.clone())
        .collect::<Vec<_>>();
    let proof = models
        .decide(
            r.provider,
            &r.text,
            &choices,
            options.guided,
            &events,
            &cancel,
        )
        .await?;
    let index = proof["choice"].as_u64().context("Expected one action")? as usize;
    let (action, description) = options.actions.get(index).context("Invalid action index")?;
    events
        .send(Event::Decision(
            description.clone(),
            json!({"choices":choices,"decision":proof}),
        ))
        .await?;
    let turn = Turn {
        scheduler: &scheduler,
        project: &p,
        events: &events,
        cancel: &cancel,
    };
    let net = &options.net;
    match action {
        Action::Overview => {
            let d = turn.step(Command::Inspect).await?.data;
            let counts = &d["counts"];
            let layers = d["copper_layers"].as_array().map_or(0, Vec::len);
            answer.text = format!(
                "{} components · {} footprints · {} pads · {} board nets.\n{layers} copper layers. Ask me to trace a net or run checks.",
                counts["components"], counts["footprints"], counts["pads"], counts["board_nets"]
            );
        }
        Action::Selected => turn.selected(r, &mut answer).await?,
        Action::ComparePads => {
            answer.text = concat!(
                "A missing pad leaves a schematic terminal without a matching footprint pad. ",
                "Check parity for net_conflict and DRC for footprint mismatches or dangling tracks. ",
                "An open trace can have all pads present and still fail unconnected_items. ",
                "Run a net diagnosis to distinguish them here."
            ).into();
        }
        Action::Repair => turn.repair(net, r, &mut answer).await?,
        Action::Review => turn.review(r, &mut answer).await?,
        Action::Trace | Action::Check | Action::Diagnose => {
            turn.inspect(*action, net, r, &mut answer).await?
        }
    }
    cancel.check()?;
    ensure!(
        p.fresh(),
        "Saved files changed during this turn. Reload first."
    );
    Ok(answer)
}

#[cfg(test)]
mod tests;
