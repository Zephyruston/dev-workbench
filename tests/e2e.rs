use std::sync::Arc;

use chrono::{DateTime, TimeZone, Utc};
use dev_workbench::app::App;
use dev_workbench::domain::FixedClock;
use dev_workbench::domain::offer::cn_tz;

fn now() -> DateTime<Utc> {
    cn_tz()
        .with_ymd_and_hms(2026, 12, 2, 11, 0, 0)
        .single()
        .unwrap()
        .with_timezone(&Utc)
}

#[test]
fn claim_unlocks_waiting_idea_and_banner() {
    let clock = Arc::new(FixedClock::new(now()));
    let mut app = App::for_test(clock);

    assert!(app.offers.len() >= 17, "seed catalog should load");
    assert!(!app.has_valid_quota());

    let idea_id = app.add_idea("等额度的灵感");
    let idea = app
        .store
        .state
        .ideas
        .iter()
        .find(|idea| idea.id == idea_id)
        .unwrap();
    assert!(app.readiness_label(idea).contains("无有效额度"));

    app.claim_offer("mobileclaw");
    assert!(app.has_valid_quota());
    assert_eq!(app.balances().get("token"), Some(&1_000_000));

    let idea = app
        .store
        .state
        .ideas
        .iter()
        .find(|idea| idea.id == idea_id)
        .unwrap();
    assert!(app.readiness_label(idea).contains("可以开工"));
    assert!(app.banner().contains("可以开工"));
    assert!(
        app.toast
            .as_ref()
            .is_some_and(|toast| toast.text.contains("可以开工"))
    );
}

#[test]
fn estimate_is_unconfirmed_then_ready_when_token_arrives() {
    let clock = Arc::new(FixedClock::new(now()));
    let mut app = App::for_test(clock);

    let idea_id = app.add_idea("需要一个 token 预估");
    let idea = app
        .store
        .state
        .ideas
        .iter_mut()
        .find(|idea| idea.id == idea_id)
        .unwrap();
    idea.estimate = Some(dev_workbench::domain::Estimate {
        amount: 80_000,
        unit: "token".into(),
    });

    app.claim_offer("qoder-cn");
    let idea = app
        .store
        .state
        .ideas
        .iter()
        .find(|idea| idea.id == idea_id)
        .unwrap();
    assert!(app.readiness_label(idea).contains("额度待确认"));

    app.claim_offer("mobileclaw");
    let idea = app
        .store
        .state
        .ideas
        .iter()
        .find(|idea| idea.id == idea_id)
        .unwrap();
    assert!(app.readiness_label(idea).contains("可以开工"));
}
