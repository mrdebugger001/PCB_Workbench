use super::*;

fn twin() -> Project {
    Project::open(std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../samples/01_Twin_RC"))
        .unwrap()
}
fn request(text: &str, mode: Mode) -> Request {
    Request {
        text: text.into(),
        net: "/RET1".into(),
        selected: None,
        finding_report: None,
        staged: vec![],
        mode,
        profile: CheckProfile::Project,
        provider: Provider::Guided,
        test: false,
    }
}

#[test]
fn explicit_net_wins_and_unknown_nets_are_rejected() {
    let p = twin();
    for (text, expected) in [("Trace /OUT1.", "/OUT1"), ("Trace that net", "/RET1")] {
        let opts = options(&p, &request(text, Mode::Ask)).unwrap();
        assert_eq!(opts.net, expected);
        assert_eq!(opts.actions[opts.guided].0, Action::Trace);
        assert!(
            opts.actions
                .iter()
                .all(|(a, _)| matches!(a, Action::Overview | Action::Trace))
        );
    }
    for text in ["Trace /UNKNOWN", "Trace /OUT1 or /RET1"] {
        assert!(options(&p, &request(text, Mode::Diagnose)).is_err());
    }
}

#[test]
fn no_candidate_without_build_and_explicit_intent() {
    let p = twin();
    assert!(options(&p, &request("Check this board", Mode::Ask)).is_err());
    let text = "Stage the label REV A in an allowed silkscreen area and check the copy.";
    for mode in [Mode::Ask, Mode::Diagnose] {
        assert!(options(&p, &request(text, mode)).is_err());
    }
    let opts = options(&p, &request(text, Mode::Build)).unwrap();
    assert_eq!(opts.actions[opts.guided].0, Action::Review);
    assert!(options(&p, &request("Do not add label REV A", Mode::Build)).is_err());
    assert!(
        matches!(label(&p,text).unwrap(),Addition::Text{text,layer,..} if text=="REV A" && layer=="F.SilkS")
    );
    assert!(label(&p, "Stage label REV A at 3,4").is_err());
    assert!(label(&p, "Stage label \"oops").is_err());
}

#[test]
fn require_both_uuids_and_verify_pad_mapping_before_claiming_a_gap() {
    let mut p = twin();
    let net = "/OUT1";
    let pad = p.rows["pads"]
        .iter()
        .find(|v| v["board_net"] == net)
        .unwrap()
        .clone();
    let track = p.rows["geometry"]
        .iter()
        .find(|v| v["board_net"] == net)
        .unwrap();
    let logical =
        json!({"nets":[{"name":net,"members":[{"reference":pad["reference"],"pin":pad["pin"]}]}]});
    let mut report = Reply::new(
        Some(&p.revision),
        json!({"issues":{"items":[{"severity":"error","rule":"unconnected_items","items":[{"uuid":pad["uuid"]},{"uuid":track["uuid"]}]}]}}),
    );
    let mut links = vec![];
    assert!(explain_net(&p, net, &logical, &report, &mut links).contains("found a copper gap"));
    assert_eq!(links.len(), 2);
    for (_, id) in &links {
        assert_eq!(p.item(id).unwrap()["board_net"], net);
    }
    report.data["issues"]["items"][0]["items"][1]["uuid"] = json!("unknown");
    links.clear();
    assert!(explain_net(&p, net, &logical, &report, &mut links).contains("No confirmed"));
    assert!(links.is_empty());
    p.rows
        .get_mut("pads")
        .unwrap()
        .retain(|v| v["id"] != pad["id"]);
    assert!(explain_net(&p, net, &logical, &report, &mut links).contains("No board pad"));
}

#[tokio::test]
async fn pre_cancelled_turn_never_starts_a_provider() {
    let cancel = Cancel::default();
    cancel.stop();
    let (events, mut receiver) = tokio::sync::mpsc::channel(1);
    let mut r = request("Check this board", Mode::Diagnose);
    r.provider = Provider::Fedora;
    let result = run(
        Models::default(),
        Scheduler::default(),
        Some(Arc::new(twin())),
        r,
        cancel,
        events,
    )
    .await;
    assert!(matches!(result,Err(e) if e.to_string().starts_with("cancelled")));
    assert!(receiver.try_recv().is_err());
}

#[test]
fn repair_requires_explicit_build_intent_and_no_pending_changes() {
    let p = twin();
    let prompt = "Repair /OUT1 on a copy and check it";
    for mode in [Mode::Ask, Mode::Diagnose] {
        assert!(options(&p, &request(prompt, mode)).is_err());
    }
    let mut r = request(prompt, Mode::Build);
    let choice = options(&p, &r).unwrap();
    assert_eq!(choice.net, "/OUT1");
    assert_eq!(choice.actions[choice.guided].0, Action::Repair);
    r.staged.push(label(&p, "Stage label REV A").unwrap());
    assert!(options(&p, &r).is_err());
    assert!(options(&p, &request("Repair this board", Mode::Build)).is_err());
    let query = options(&p, &request("Why is /OUT1 disconnected?", Mode::Build)).unwrap();
    assert!(query.actions.iter().all(|(a, _)| *a != Action::Repair));
}
