use super::*;
use tempfile::tempdir;

fn sample() -> Project {
    Project::open(Path::new(env!("CARGO_MANIFEST_DIR")).join("../samples/01_Twin_RC")).unwrap()
}

#[tokio::test]
async fn durable_identity_and_revision() -> Result<()> {
    let temp = tempdir()?;
    let pool = Scheduler::default();
    let project = sample();
    let job = Job::new(temp.path().into());
    let reply = pool.run(&project, job.clone(), Command::Inspect).await?;
    assert_eq!(reply.execution, "completed");
    assert_eq!(reply.data["counts"]["pads"], 11);
    let saved = lookup(temp.path(), &job.id, false, Some(&project.root))?;
    assert_eq!(reply.data, saved.data);
    assert!(lookup(temp.path(), &job.id, false, Some(temp.path())).is_err());
    assert!(lookup(temp.path(), "../escape", true, None).is_err());
    assert!(
        pool.run(&project, job.clone(), Command::Inspect)
            .await
            .is_err()
    );
    let stale = pool
        .submit(
            Job::new(job.out),
            project.source,
            "old".into(),
            None,
            Command::Inspect,
        )?
        .wait()
        .await?;
    assert_eq!(stale.data["error"], "stale_revision");
    Ok(())
}

#[tokio::test]
async fn bounded_queue_supports_external_cancellation_and_independent_reads() -> Result<()> {
    let temp = tempdir()?;
    let project = sample();
    let pool = Scheduler::new(1, 2);
    let _slot = pool.engine_slot().await?;
    let submit = || {
        pool.submit(
            Job::new(temp.path().into()),
            project.source.clone(),
            project.revision.clone(),
            None,
            Command::Simulate {
                spec: serde_json::from_str(include_str!("../../examples/twin-op.json")).unwrap(),
            },
        )
    };
    let first = submit()?;
    let second = submit()?;
    assert!(matches!(submit(),Err(e) if e.to_string().contains("queue_full")));
    let id = first.queued.data["job_id"].as_str().unwrap().to_string();
    assert_eq!(
        lookup(temp.path(), &id, true, None)?.data["cancellation_requested"],
        true
    );
    let wait = |t: Ticket| tokio::time::timeout(Duration::from_secs(4), t.wait());
    assert_eq!(wait(first).await??.execution, "cancelled");
    assert_eq!(
        lookup(temp.path(), &id, false, None)?.execution,
        "cancelled"
    );
    let read = pool.submit(
        Job::new(temp.path().into()),
        project.source,
        project.revision,
        None,
        Command::Trace {
            net: "/OUT1".into(),
            page: Page::default(),
        },
    )?;
    assert_eq!(wait(read).await??.data["pads"], 3);
    pool.stop_all();
    assert_eq!(wait(second).await??.execution, "cancelled");
    Ok(())
}

#[tokio::test]
async fn interrupted_job_is_never_replayed() -> Result<()> {
    let temp = tempdir()?;
    let p = sample();
    let job = Job::new(temp.path().into());
    let mut reply = Reply::new(Some(&p.revision), json!({"job_id":job.id}));
    reply.execution = "running".into();
    let input = Input {
        source: p.source.clone(),
        revision: p.revision.clone(),
        tool: "review_candidate".into(),
        fingerprint: "test".into(),
        submitted_ms: 0,
    };
    let owner = Record::new(&job, &input, &reply)?;
    assert_eq!(
        lookup(temp.path(), &job.id, false, None)?.execution,
        "running"
    );
    drop(owner);
    let saved = lookup(temp.path(), &job.id, false, None)?;
    assert_eq!(saved.execution, "failed");
    assert_eq!(saved.data["error"], "interrupted");
    assert!(
        Scheduler::default()
            .run(&p, job, Command::Inspect)
            .await
            .is_err()
    );
    Ok(())
}
