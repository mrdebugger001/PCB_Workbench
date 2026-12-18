use super::*;

#[derive(Clone, Debug, Serialize)]
#[serde(tag = "tool", rename_all = "snake_case")]
pub enum Command {
    Checks {
        checks: Vec<String>,
        profile: CheckProfile,
    },
    Repair {
        net: String,
        profile: CheckProfile,
    },
    Candidate {
        plan: Proposal,
        profile: CheckProfile,
    },
    Export {
        export: Export,
        profile: CheckProfile,
    },
    Simulate {
        spec: Simulation,
    },
    Trace {
        net: String,
        page: Page,
    },
    Nets,
    Inspect,
    Explain {
        report: PathBuf,
        key: String,
    },
}
impl Command {
    pub fn diagnose(profile: CheckProfile) -> Self {
        Self::Checks {
            checks: ["erc", "drc", "parity"].map(String::from).into(),
            profile,
        }
    }
    pub fn name(&self) -> &'static str {
        match self {
            Self::Checks { .. } => "run_checks",
            Self::Repair { .. } => "repair_open",
            Self::Candidate { .. } => "review_candidate",
            Self::Export { .. } => "export_artifact",
            Self::Simulate { .. } => "simulate",
            Self::Trace { .. } => "trace_net",
            Self::Nets => "netlist",
            Self::Inspect => "inspect",
            Self::Explain { .. } => "explain_issue",
        }
    }
    pub(crate) fn light(&self) -> bool {
        matches!(
            self,
            Self::Trace { .. } | Self::Inspect | Self::Explain { .. }
        )
    }
    pub(crate) async fn execute(
        &self,
        p: &Project,
        job: &Job,
        engine: Option<&Engine>,
    ) -> Result<Reply> {
        job.cancel.check()?;
        ensure!(p.fresh(), "stale_revision: reload before running tools");
        let kicad = || engine.context("missing_engine: KiCad not detected");
        match self {
            Self::Checks { checks, profile } => {
                check_with_profile(p, job, kicad()?, checks, *profile).await
            }
            Self::Repair { net, profile } => repair_open(p, net, job, kicad()?, *profile).await,
            Self::Candidate { plan, profile } => {
                review_with_profile(p, plan, job, kicad()?, *profile).await
            }
            Self::Export { export, profile } => {
                export_with_profile(p, job, kicad()?, export, *profile).await
            }
            Self::Simulate { spec } => simulate(p, spec, job).await,
            Self::Trace { net, page } => Ok(Reply::new(Some(&p.revision), p.trace_net(net, page)?)),
            Self::Nets => Ok(Reply::new(
                Some(&p.revision),
                json!({"nets":nets(p,kicad()?,job).await?}),
            )),
            Self::Explain { report, key } => {
                let reply = explain_issue(report, key, Some(&p.root))?;
                ensure!(
                    reply.revision.as_ref() == Some(&p.revision),
                    "stale_revision: finding belongs to another revision"
                );
                Ok(reply)
            }
            Self::Inspect => Ok(Reply::new(Some(&p.revision), p.summary())),
        }
    }
}
