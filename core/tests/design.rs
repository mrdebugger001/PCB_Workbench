use std::{fs, path::PathBuf};
use workbench_core::*;
fn fixture(name: &str) -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("../fixtures")
        .join(name)
}
fn copy_fixture(name: &str) -> tempfile::TempDir {
    let tmp = tempfile::tempdir().unwrap();
    let src = fixture(name);
    for f in walkdir::WalkDir::new(&src).into_iter().flatten() {
        let target = tmp.path().join(f.path().strip_prefix(&src).unwrap());
        if f.file_type().is_dir() {
            fs::create_dir_all(&target).unwrap()
        } else {
            fs::copy(f.path(), target).unwrap();
        }
    }
    tmp
}
#[test]
fn hierarchy_rotations_and_page_membership() {
    let p = Project::open(fixture("repeated")).unwrap();
    let rows = &p.rows["components"];
    assert_eq!(rows[0]["uuid"], rows[2]["uuid"]);
    assert_ne!(rows[0]["id"], rows[2]["id"]);
    assert_eq!(rows[2]["reference"], "R3");
    assert_eq!(
        p.rows["pins"][0]["position_nm"],
        serde_json::json!([50800000, 45720000])
    );
    assert_eq!(
        p.rows["pads"][0]["position_nm"],
        serde_json::json!([50000000, 52000000])
    );
    let page = Page {
        limit: Some(1),
        offset: Some(2),
        fields: Some(vec!["reference".into()]),
        ..Default::default()
    };
    let r = p.query("components", &page).unwrap();
    assert_eq!(r["next_offset"], 3);
    assert_eq!(r["items"][0], serde_json::json!({"reference":"R3"}));
}
#[test]
fn snapshot_isolated_and_content_invalidates_revision() {
    let tmp = copy_fixture("pair");
    let p = Project::open(tmp.path()).unwrap();
    let snapshot = p.capture(&Cancel::default()).unwrap();
    let src = tmp.path().join("pair.kicad_pcb");
    fs::write(snapshot.path().join("pair.kicad_pcb"), "isolated changes").unwrap();
    assert_eq!(
        hash_file(&src).unwrap(),
        p.files[std::path::Path::new("pair.kicad_pcb")]
    );
    fs::write(tmp.path().join("pair.kicad_dru"), "(version 1)").unwrap();
    assert!(!p.fresh());
    assert!(p.capture(&Cancel::default()).is_err());
    let changed = Project::open(tmp.path()).unwrap();
    assert!(changed.verify(Some(&p.revision)).is_err());
    fs::write(tmp.path().join("demo.pretty/R.kicad_mod"), "changed").unwrap();
    assert!(!changed.fresh());
}
#[test]
fn dependencies_and_ambiguous_choice() {
    let tmp = copy_fixture("pair");
    fs::remove_file(tmp.path().join("demo.kicad_sym")).unwrap();
    assert!(!Project::open(tmp.path()).unwrap().missing.is_empty());
    fs::write(tmp.path().join("other.kicad_pro"), "{}").unwrap();
    assert!(
        resolve(tmp.path())
            .unwrap_err()
            .to_string()
            .contains("ambiguous_project")
    );
    assert!(inside(tmp.path(), &fixture("pair")).is_err());
}
#[test]
fn standalone_invalid_version_partial_and_malformed() {
    let tmp = tempfile::tempdir().unwrap();
    let f = tmp.path().join("only.kicad_pcb");
    fs::write(&f, "(kicad_pcb (version 20260206) (something_new 12))").unwrap();
    let p = Project::open(&f).unwrap();
    assert!(p.sch.is_none() && !p.warnings.is_empty());
    for bad in [
        "(kicad_pcb (version 20990101))",
        "(kicad_pcb (version 20250101)",
        "invalid",
        "(kicad_pcb (version 20260206) (via (at + NaN)))",
    ] {
        fs::write(&f, bad).unwrap();
        assert!(Project::open(&f).is_err(), "{bad}");
    }
}
#[tokio::test]
async fn cancellation_timeout_and_failed_process() {
    use std::time::{Duration, Instant};
    let dir = tempfile::tempdir().unwrap();
    let exe = std::env::current_exe().unwrap();
    for cancel_now in [true, false] {
        let c = Cancel::default();
        let copy = c.clone();
        if cancel_now {
            tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(90)).await;
                copy.stop()
            });
        }
        let start = Instant::now();
        let result = process(
            &exe,
            vec!["--ignored".into(), "--exact".into(), "slow_process".into()],
            dir.path(),
            &c,
            Duration::from_millis(450),
        )
        .await
        .unwrap();
        assert_eq!(
            result.state,
            if cancel_now { "cancelled" } else { "timeout" }
        );
        assert!(start.elapsed() < Duration::from_secs(2));
    }
    let t = process(
        &exe,
        vec!["--invalid-test-argument".into()],
        dir.path(),
        &Cancel::default(),
        Duration::from_secs(3),
    )
    .await
    .unwrap();
    assert_ne!(t.exit, Some(0));
}
#[test]
#[ignore = "subprocess fixture for timeout and cancellation"]
fn slow_process() {
    std::thread::sleep(std::time::Duration::from_secs(10))
}
