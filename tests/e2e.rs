use std::sync::Arc;

use chrono::{DateTime, TimeZone, Utc};
use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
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

fn press(app: &mut App, code: KeyCode) {
    app.handle_key(KeyEvent::new(code, KeyModifiers::NONE));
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

#[test]
fn assets_copy_flow_writes_project_files_then_skips_existing() {
    let dir = tempfile::tempdir().unwrap();
    let store = dir.path().join("agentctl");
    let project = dir.path().join("project");
    std::fs::create_dir_all(store.join("agentmd")).unwrap();
    std::fs::write(
        store.join("agentmd/one.md"),
        "1. 与用户中文对话\n2. 使用 fd\n",
    )
    .unwrap();
    for (name, description, asset) in [
        ("alpha", "甲技能", "alpha asset"),
        ("beta", "乙技能", "beta asset"),
    ] {
        let skill = store.join("skills").join(name);
        std::fs::create_dir_all(skill.join("assets")).unwrap();
        std::fs::write(
            skill.join("SKILL.md"),
            format!("---\nname: {name}\ndescription: {description}\n---\n"),
        )
        .unwrap();
        std::fs::write(skill.join("assets/note.txt"), asset).unwrap();
    }
    std::fs::create_dir_all(&project).unwrap();

    let clock = Arc::new(FixedClock::new(now()));
    let mut app = App::for_test(clock);
    app.asset_store = store;
    app.project_dir = project.clone();

    press(&mut app, KeyCode::Char('5'));
    assert_eq!(app.tab, dev_workbench::app::Tab::Assets);
    assert_eq!(app.assets.len(), 3);

    press(&mut app, KeyCode::Char(' '));
    press(&mut app, KeyCode::Char('j'));
    press(&mut app, KeyCode::Char(' '));
    press(&mut app, KeyCode::Char('j'));
    press(&mut app, KeyCode::Char(' '));
    assert_eq!(app.selected_agentmd.as_deref(), Some("one"));
    assert_eq!(app.selected_skills.len(), 2);

    press(&mut app, KeyCode::Char('c'));
    let report = app.asset_report.as_ref().expect("copy report");
    assert_eq!(report.copied.len(), 3, "report: {report:?}");
    assert!(report.skipped.is_empty());
    assert!(report.failed.is_empty());
    assert_eq!(
        std::fs::read_to_string(project.join("AGENTS.md")).unwrap(),
        "1. 与用户中文对话\n2. 使用 fd\n"
    );
    assert_eq!(
        std::fs::read_to_string(project.join(".agents/skills/alpha/SKILL.md")).unwrap(),
        "---\nname: alpha\ndescription: 甲技能\n---\n"
    );
    assert_eq!(
        std::fs::read_to_string(project.join(".agents/skills/alpha/assets/note.txt")).unwrap(),
        "alpha asset"
    );
    assert_eq!(
        std::fs::read_to_string(project.join(".agents/skills/beta/assets/note.txt")).unwrap(),
        "beta asset"
    );

    press(&mut app, KeyCode::Char('c'));
    let report = app.asset_report.as_ref().expect("second copy report");
    assert!(report.copied.is_empty());
    assert_eq!(report.skipped.len(), 3);
    assert!(report.failed.is_empty());
    assert_eq!(
        std::fs::read_to_string(project.join("AGENTS.md")).unwrap(),
        "1. 与用户中文对话\n2. 使用 fd\n"
    );
}
