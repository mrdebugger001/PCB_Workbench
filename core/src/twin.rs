//! Resolve only the two shipped templates against a known Twin RC fixture.
//! Ordinary user plans always go through the original exact revision check.
use super::*;
pub const TEMPLATE: &str = "sample:01_Twin_RC:v1";
const LABEL: &str = include_str!("../../examples/twin-label.json");
const OP: &str = include_str!("../../examples/twin-op.json");

fn validate(p: &Project) -> Result<()> {
    // Match every indexed input, including libraries, using portable path separators.
    let files: std::collections::BTreeMap<_, _> = p
        .files
        .iter()
        .map(|(path, h)| (path.to_string_lossy().replace('\\', "/"), h))
        .collect();
    let identity = hash(serde_json::to_vec(&(files, &p.external, &p.missing))?);
    ensure!(
        identity == "d32f89d45ab9726226355bac9ccd8645b599e6dfd53614b47b49db7cb508b09e",
        "stale_revision: expected the unmodified Twin RC sample"
    );
    Ok(())
}

pub fn plan(p: &Project, mut plan: Proposal) -> Result<Proposal> {
    if plan.revision == TEMPLATE {
        validate(p)?;
        ensure!(
            serde_json::to_value(&plan)? == serde_json::from_str::<Value>(LABEL)?,
            "stale_revision: edited Twin RC template"
        );
        plan.revision.clone_from(&p.revision);
    }
    Ok(plan)
}

pub fn spec(p: &Project, mut spec: Simulation) -> Result<Simulation> {
    if spec.revision == TEMPLATE {
        validate(p)?;
        let expected: Simulation = serde_json::from_str(OP)?;
        ensure!(
            serde_json::to_value(&spec)? == serde_json::to_value(expected)?
                && bounded(&inside(&p.root, &spec.deck)?, 256 << 10)?
                    == include_bytes!("../../samples/01_Twin_RC/filter.cir"),
            "stale_revision: edited Twin RC simulation or deck"
        );
        spec.revision.clone_from(&p.revision);
        for (name, value) in [("R1", "1k"), ("C1", "10n"), ("R2", "2k2"), ("C2", "4n7")] {
            let row = p.rows["components"]
                .iter()
                .find(|v| v["reference"] == name && v["value"] == value)
                .context("stale_revision: expected Twin RC component")?;
            spec.component_bindings.insert(
                name.to_owned(),
                row["id"]
                    .as_str()
                    .context("missing component ID")?
                    .to_owned(),
            );
        }
    }
    Ok(spec)
}

pub fn generate(p: &Project, job: &Job) -> Result<Reply> {
    let label = plan(p, serde_json::from_str(LABEL)?)?;
    let op = spec(p, serde_json::from_str(OP)?)?;
    let dir = job.folder()?;
    let plan = dir.join("twin-label.json");
    let spec = dir.join("twin-op.json");
    write_json(&plan, &label)?;
    write_json(&spec, &op)?;
    Ok(Reply::new(
        Some(&p.revision),
        json!({"plan":plan,"spec":spec}),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_pinned_templates_can_be_resolved() {
        let mut p =
            Project::open(Path::new(env!("CARGO_MANIFEST_DIR")).join("../samples/01_Twin_RC"))
                .unwrap();
        let label: Proposal = serde_json::from_str(LABEL).unwrap();
        assert_eq!(plan(&p, label.clone()).unwrap().revision, p.revision);
        let simulation = spec(&p, serde_json::from_str(OP).unwrap()).unwrap();
        assert_eq!(simulation.revision, p.revision);
        assert_eq!(simulation.component_bindings.len(), 4);
        let mut edited = label.clone();
        edited.additions.clear();
        assert!(plan(&p, edited).is_err());
        let mut stale = label.clone();
        stale.revision = "old".into();
        assert_eq!(plan(&p, stale).unwrap().revision, "old");
        p.files.insert("extra.kicad_dru".into(), hash("changed"));
        assert!(plan(&p, label).is_err());
        assert!(spec(&p, serde_json::from_str(OP).unwrap()).is_err());
    }
}
