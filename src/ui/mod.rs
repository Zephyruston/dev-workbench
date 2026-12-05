pub mod assets;
pub mod credits;
pub mod ideas;
pub mod today;
pub mod widgets;
pub mod workflow;

use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Borders, Clear, Paragraph, Wrap};

use crate::app::{
    App, FeishuModal, IdeaLinkForm, KEYMAP, Modal, OfferForm, StageMoveConfirm, StartConfirm, Tab,
};
use crate::domain::offer::cn_tz;
use crate::ui::widgets::{ACCENT, BAD, WARN, centered, dialog, muted_style, panel, short};

pub fn render(app: &App, frame: &mut Frame) {
    let area = frame.area();
    if area.width < 48 || area.height < 14 {
        frame.render_widget(
            Paragraph::new("终端太小，至少需要 48x14").block(panel("dev-workbench")),
            area,
        );
        return;
    }
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Length(2),
            Constraint::Min(0),
            Constraint::Length(2),
        ])
        .split(area);
    render_header(app, frame, rows[0]);
    match app.tab {
        Tab::Today => today::render(app, frame, rows[1]),
        Tab::Credits => credits::render(app, frame, rows[1]),
        Tab::Ideas => ideas::render(app, frame, rows[1]),
        Tab::Workflow => workflow::render(app, frame, rows[1]),
        Tab::Assets => assets::render(app, frame, rows[1]),
    }
    render_footer(app, frame, rows[2]);
    if let Some(modal) = app.modals.last() {
        render_modal(app, modal, frame, area);
    }
}

fn render_header(app: &App, frame: &mut Frame, area: Rect) {
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Min(0), Constraint::Length(30)])
        .split(area);
    let mut spans = vec![Span::styled(
        " dev-workbench ",
        Style::default()
            .fg(Color::Black)
            .bg(ACCENT)
            .add_modifier(Modifier::BOLD),
    )];
    for (index, tab) in Tab::ALL.iter().enumerate() {
        let text = format!(" {} {} ", index + 1, tab.title());
        let style = if *tab == app.tab {
            Style::default()
                .fg(Color::Black)
                .bg(Color::White)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(Color::Gray)
        };
        spans.push(Span::styled(text, style));
    }
    frame.render_widget(Paragraph::new(Line::from(spans)), cols[0]);

    let local = app.now().with_timezone(&chrono::Local);
    let cn = app.now().with_timezone(&cn_tz());
    let clock = format!(
        "{} · 北京 {}",
        local.format("%m-%d %H:%M:%S"),
        cn.format("%H:%M")
    );
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(clock, muted_style()))).alignment(Alignment::Right),
        cols[1],
    );
}

fn render_footer(app: &App, frame: &mut Frame, area: Rect) {
    let hints = if app.tab == Tab::Assets {
        "1-5 切换 · j/k 移动 · space 选择 · c 复制 · r 重扫 · ? 帮助 · q 退出"
    } else {
        "1-5 切换 · j/k 移动 · space 领取 · n 新建 · e/d 编辑/删除 · ? 帮助 · q 退出"
    };
    let line1 = Rect {
        x: area.x,
        y: area.y,
        width: area.width,
        height: 1,
    };
    let line2 = Rect {
        x: area.x,
        y: area.y + 1,
        width: area.width,
        height: 1,
    };
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(hints, muted_style()))),
        line1,
    );
    let (text, style) = if let Some(toast) = &app.toast {
        (format!("• {}", toast.text), Style::default().fg(WARN))
    } else if !app.status.is_empty() {
        (format!("! {}", app.status), Style::default().fg(BAD))
    } else {
        (
            format!(
                "{} · 数据 {}",
                app.store
                    .state
                    .feed_fetched_at
                    .as_deref()
                    .map(|stamp| format!("资讯 {}", crate::feed::format_fetched_at(stamp)))
                    .unwrap_or_else(|| format!("快照 {}", app.seed_fetched_at)),
                app.data_dir.display()
            ),
            muted_style(),
        )
    };
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            short(&text, area.width as usize),
            style,
        ))),
        line2,
    );
}

fn modal_block(title: &str, color: Color) -> Block<'static> {
    Block::default()
        .borders(Borders::ALL)
        .title(title.to_string())
        .border_style(Style::default().fg(color))
}

fn render_modal(app: &App, modal: &Modal, frame: &mut Frame, area: Rect) {
    match modal {
        Modal::Help => render_help(frame, area),
        Modal::Offer(form) => render_offer_form(form, frame, area),
        Modal::Idea(form) => render_idea_form(form, frame, area),
        Modal::ConfirmDelete(target) => render_confirm(app, target, frame, area),
        Modal::ConfirmStage(confirm) => render_stage_confirm(confirm, frame, area),
        Modal::ConfirmStart(confirm) => render_start_confirm(confirm, frame, area),
        Modal::IdeaLink(form) => render_idea_link(form, frame, area),
        Modal::Feishu(modal) => render_feishu(app, modal, frame, area),
    }
}

fn render_help(frame: &mut Frame, area: Rect) {
    let rect = area;
    let mut lines = vec![Line::from(Span::styled(
        "快捷键",
        Style::default()
            .fg(Color::White)
            .add_modifier(Modifier::BOLD),
    ))];
    for &(key, action) in KEYMAP {
        lines.push(Line::from(vec![
            Span::styled(format!("{key:<10}"), Style::default().fg(ACCENT)),
            Span::raw(action),
        ]));
    }
    lines.push(Line::from(Span::styled("Esc / ? 关闭", muted_style())));
    frame.render_widget(Clear, rect);
    let block = modal_block("帮助", ACCENT);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

fn render_offer_form(form: &OfferForm, frame: &mut Frame, area: Rect) {
    let rect = dialog(area, 78, 82);
    let title = if form.mode == crate::app::FormMode::New {
        "新增羊毛"
    } else {
        "编辑羊毛"
    };
    let mut lines = Vec::new();
    for index in 0..form.field_count() {
        let focused = index == form.focus;
        let marker = if focused { ">" } else { " " };
        let value = if form.is_selector(index) {
            format!("< {} >", form.field_value(index))
        } else {
            form.field_value(index)
        };
        let value_style = if focused {
            Style::default()
                .fg(Color::Yellow)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default()
        };
        lines.push(Line::from(vec![
            Span::styled(marker.to_string(), Style::default().fg(ACCENT)),
            Span::raw(" "),
            Span::styled(format!("{:<6}", form.field_label(index)), muted_style()),
            Span::styled(value, value_style),
        ]));
    }
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        "Tab 切换 · ←/→ 选择 · Enter 保存 · Esc 取消",
        muted_style(),
    )));
    frame.render_widget(Clear, rect);
    let block = modal_block(title, ACCENT);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

fn render_idea_form(form: &crate::app::IdeaForm, frame: &mut Frame, area: Rect) {
    let rect = dialog(area, 76, 62);
    let title = if form.mode == crate::app::FormMode::New {
        "新增灵感"
    } else {
        "编辑灵感"
    };
    frame.render_widget(Clear, rect);
    let block = modal_block(title, WARN);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);

    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([
            Constraint::Min(3),
            Constraint::Length(1),
            Constraint::Length(1),
            Constraint::Length(1),
        ])
        .split(inner);

    let mut display = form.content.clone();
    if form.focus == 0 {
        let cursor = form.cursor.min(display.len());
        display.insert(cursor, '|');
    }
    let content_block = Block::default()
        .borders(Borders::ALL)
        .border_style(Style::default().fg(if form.focus == 0 {
            ACCENT
        } else {
            Color::DarkGray
        }));
    let content_style = if form.focus == 0 {
        Style::default().fg(Color::White)
    } else {
        Style::default().fg(Color::Gray)
    };
    let content = Paragraph::new(display)
        .block(content_block)
        .style(content_style)
        .wrap(Wrap { trim: false });
    frame.render_widget(content, rows[0]);

    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(
            "─".repeat(inner.width as usize),
            muted_style(),
        ))),
        rows[1],
    );

    let marker = if form.focus == 1 { ">" } else { " " };
    let estimate_text = if form.estimate.is_empty() {
        "可留空，例如 80000 token".to_string()
    } else {
        form.estimate.clone()
    };
    let estimate_style = if form.focus == 1 {
        Style::default()
            .fg(Color::Yellow)
            .add_modifier(Modifier::BOLD)
    } else {
        Style::default().fg(Color::White)
    };
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled(marker.to_string(), Style::default().fg(ACCENT)),
            Span::styled(" 预估  ", muted_style()),
            Span::styled(estimate_text, estimate_style),
        ])),
        rows[2],
    );

    let hint = if form.focus == 0 {
        "Enter 换行 · Tab 预估 · Ctrl+S 保存 · Esc 取消"
    } else {
        "Enter 保存 · Tab 返回内容 · Esc 取消"
    };
    frame.render_widget(
        Paragraph::new(Line::from(Span::styled(hint, muted_style()))),
        rows[3],
    );
}

fn render_confirm(app: &App, target: &crate::app::DeleteTarget, frame: &mut Frame, area: Rect) {
    let label = match target {
        crate::app::DeleteTarget::Offer(id) => app
            .offer_by_id(id)
            .map(|offer| offer.name.clone())
            .unwrap_or_else(|| id.clone()),
        crate::app::DeleteTarget::Idea(id) => app
            .store
            .state
            .ideas
            .iter()
            .find(|idea| &idea.id == id)
            .map(|idea| idea.title.clone())
            .unwrap_or_else(|| id.clone()),
    };
    let rect = centered(area, 56, 30);
    let lines = vec![
        Line::from(format!("删除「{label}」？")),
        Line::from(""),
        Line::from(Span::styled("已生成的额度流水会保留。", muted_style())),
        Line::from(""),
        Line::from(vec![
            Span::styled("y", Style::default().fg(BAD).add_modifier(Modifier::BOLD)),
            Span::raw(" 删除    "),
            Span::styled("n", Style::default().fg(ACCENT)),
            Span::raw(" 取消"),
        ]),
    ];
    frame.render_widget(Clear, rect);
    let block = modal_block("确认删除", BAD);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

fn render_idea_link(form: &IdeaLinkForm, frame: &mut Frame, area: Rect) {
    let rect = dialog(area, 62, 30);
    let lines = vec![
        Line::from(Span::styled("关联变更（可留空）", muted_style())),
        Line::from(vec![
            Span::styled("> ", Style::default().fg(ACCENT)),
            Span::styled(
                form.value.clone(),
                Style::default()
                    .fg(Color::Yellow)
                    .add_modifier(Modifier::BOLD),
            ),
        ]),
        Line::from(""),
        Line::from(Span::styled("Enter 保存 · Esc 取消", muted_style())),
    ];
    frame.render_widget(Clear, rect);
    let block = modal_block("关联变更", WARN);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

fn render_stage_confirm(confirm: &StageMoveConfirm, frame: &mut Frame, area: Rect) {
    let rect = centered(area, 64, 40);
    let lines = vec![
        Line::from(vec![
            Span::styled(confirm.from_name.clone(), Style::default().fg(Color::White)),
            Span::styled("  ->  ", muted_style()),
            Span::styled(confirm.to_name.clone(), Style::default().fg(WARN)),
        ]),
        Line::from(""),
        Line::from(Span::styled("出口条件", muted_style())),
        Line::from(confirm.exit.clone()),
        Line::from(""),
        Line::from(vec![
            Span::styled(
                "y",
                Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
            ),
            Span::raw(" 推进    "),
            Span::styled("n", muted_style()),
            Span::raw(" 取消"),
        ]),
    ];
    frame.render_widget(Clear, rect);
    let block = modal_block("推进阶段", WARN);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

fn render_start_confirm(confirm: &StartConfirm, frame: &mut Frame, area: Rect) {
    let rect = centered(area, 64, 40);
    let lines = vec![
        Line::from(Span::styled(
            confirm.title.clone(),
            Style::default().fg(Color::White),
        )),
        Line::from(""),
        Line::from(vec![
            Span::styled(confirm.from_name.clone(), muted_style()),
            Span::styled("  ->  ", muted_style()),
            Span::styled("执行", Style::default().fg(WARN)),
        ]),
        Line::from(Span::styled(
            "会跳过中间阶段的出口检查，额度不足也会保留标记。",
            muted_style(),
        )),
        Line::from(""),
        Line::from(vec![
            Span::styled(
                "y",
                Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
            ),
            Span::raw(" 开工    "),
            Span::styled("n", muted_style()),
            Span::raw(" 取消"),
        ]),
    ];
    frame.render_widget(Clear, rect);
    let block = modal_block("直接开工", WARN);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

fn render_feishu(app: &App, modal: &FeishuModal, frame: &mut Frame, area: Rect) {
    let rect = dialog(area, 78, 66);
    let (title, color, lines) = match modal {
        FeishuModal::NotConfigured => {
            let path = crate::feishu::FeishuConfig::path(&app.data_dir);
            (
                "飞书连接",
                WARN,
                vec![
                    Line::from("还没有配置飞书应用。"),
                    Line::from(""),
                    Line::from(Span::styled("1. 在飞书开放平台创建自建应用", muted_style())),
                    Line::from(Span::styled(
                        "2. 开通 offline_access 与 base:app/table/field/record 读写权限",
                        muted_style(),
                    )),
                    Line::from(Span::styled(
                        format!("3. 把 app_id / app_secret 写入 {}", path.display()),
                        muted_style(),
                    )),
                    Line::from(""),
                    Line::from("配置后按 Enter 重新发起授权，Esc 关闭。"),
                ],
            )
        }
        FeishuModal::Authorizing {
            url,
            code,
            expires_in,
        } => (
            "飞书授权",
            ACCENT,
            vec![
                Line::from("请在浏览器完成飞书授权："),
                Line::from(""),
                Line::from(Span::styled(
                    if url.is_empty() {
                        "正在请求授权链接…"
                    } else {
                        url
                    },
                    Style::default().fg(Color::White),
                )),
                Line::from(""),
                Line::from(vec![
                    Span::styled("用户码 ", muted_style()),
                    Span::styled(
                        code.clone(),
                        Style::default()
                            .fg(Color::Yellow)
                            .add_modifier(Modifier::BOLD),
                    ),
                ]),
                Line::from(Span::styled(
                    format!("链接约 {expires_in} 秒内有效"),
                    muted_style(),
                )),
                Line::from(""),
                Line::from(Span::styled("o 打开链接 · Esc 取消", muted_style())),
            ],
        ),
        FeishuModal::Error(message) => (
            "飞书连接失败",
            BAD,
            vec![
                Line::from(Span::styled(message.clone(), Style::default().fg(BAD))),
                Line::from(""),
                Line::from("Enter / b 重试，Esc 关闭。"),
            ],
        ),
    };
    frame.render_widget(Clear, rect);
    let block = modal_block(title, color);
    let inner = block.inner(rect);
    frame.render_widget(block, rect);
    frame.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::App;
    use crate::domain::FixedClock;
    use chrono::{TimeZone, Utc};
    use ratatui::Terminal;
    use ratatui::backend::TestBackend;
    use std::sync::Arc;
    const DOC: &str = include_str!("../../docs/keymap.md");

    fn app() -> App {
        let now = crate::domain::offer::cn_tz()
            .with_ymd_and_hms(2026, 12, 2, 11, 0, 0)
            .single()
            .unwrap()
            .with_timezone(&Utc);
        App::for_test(Arc::new(FixedClock::new(now)))
    }

    fn text(app: &App, width: u16, height: u16) -> String {
        let backend = TestBackend::new(width, height);
        let mut terminal = Terminal::new(backend).unwrap();
        terminal.draw(|frame| render(app, frame)).unwrap();
        let raw: String = terminal
            .backend()
            .buffer()
            .content
            .iter()
            .map(|cell| cell.symbol())
            .collect();
        // TestBackend pads the second cell of wide CJK glyphs with a space.
        raw.chars().filter(|ch| !ch.is_whitespace()).collect()
    }

    #[test]
    fn renders_every_tab_at_three_widths() {
        let mut app = app();
        app.add_idea("测试灵感");
        app.claim_offer("qoder-cn");
        for width in [80, 100, 120] {
            for tab in [
                crate::app::Tab::Today,
                crate::app::Tab::Credits,
                crate::app::Tab::Ideas,
                crate::app::Tab::Workflow,
                crate::app::Tab::Assets,
            ] {
                app.tab = tab;
                let rendered = text(&app, width, 30);
                assert!(
                    rendered.contains("dev-workbench"),
                    "missing header at {width}"
                );
                assert!(!rendered.is_empty());
            }
        }
    }

    #[test]
    fn today_shows_five_sections_and_banner() {
        let mut app = app();
        app.add_idea("等额度的灵感");
        app.claim_offer("qoder-cn");
        let rendered = text(&app, 110, 30);
        for needle in ["有效额度", "今日可领", "最近过期", "开工", "可以开工"] {
            assert!(rendered.contains(needle), "missing {needle}");
        }
    }

    #[test]
    fn credits_shows_list_and_detail() {
        let mut app = app();
        app.tab = crate::app::Tab::Credits;
        let rendered = text(&app, 110, 30);
        assert!(rendered.contains("羊毛"));
        assert!(rendered.contains("详情"));
        assert!(rendered.contains("Qoder"));
    }

    #[test]
    fn ideas_show_three_readiness_states() {
        let mut app = app();
        app.tab = crate::app::Tab::Ideas;
        app.add_idea("无预估");
        let mut form = crate::app::IdeaForm::new();
        form.content = "需要 token".into();
        form.estimate = "80000 token".into();
        app.submit_idea_for_test(&form).unwrap();
        let mut short = crate::app::IdeaForm::new();
        short.content = "需要更多 Credits".into();
        short.estimate = "200 Credits".into();
        app.submit_idea_for_test(&short).unwrap();

        let rendered = text(&app, 120, 30);
        assert!(rendered.contains("无有效额度"));

        app.claim_offer("qoder-cn");
        let rendered = text(&app, 120, 30);
        assert!(rendered.contains("可以开工"));
        assert!(rendered.contains("额度待确认"));
        assert!(rendered.contains("额度不足"));
        assert!(rendered.contains("灵感"));
    }

    #[test]
    fn workflow_renders_default_and_custom_definitions() {
        let mut app = app();
        app.tab = crate::app::Tab::Workflow;
        let rendered = text(&app, 120, 30);
        assert!(rendered.contains("开发流程"));
        assert!(rendered.contains("目的"));
        assert!(rendered.contains("盘点领粮"));

        app.workflow = vec![crate::domain::WorkflowStage {
            id: "custom".into(),
            name: "自定义阶段".into(),
            purpose: "自定义目的".into(),
            tools: vec!["tool".into()],
            skills: vec![],
            manages: vec![],
            exit: "完成".into(),
        }];
        app.workflow_sel = 0;
        let rendered = text(&app, 100, 30);
        assert!(rendered.contains("自定义阶段"));
    }

    #[test]
    fn help_lists_shortcuts() {
        let mut app = app();
        app.modals.push(crate::app::Modal::Help);
        let rendered = text(&app, 110, 35);
        assert!(rendered.contains("快捷键"));
        assert!(rendered.contains("领取"));
    }

    #[test]
    fn assets_view_shows_groups_selection_and_targets() {
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path().join("agentctl");
        std::fs::create_dir_all(store.join("agentmd")).unwrap();
        std::fs::write(store.join("agentmd/zcode.md"), "1. 与用户中文对话\n").unwrap();
        std::fs::create_dir_all(store.join("skills/explore-gate")).unwrap();
        std::fs::write(
            store.join("skills/explore-gate/SKILL.md"),
            "---\nname: explore-gate\ndescription: 探索闸门\n---\n",
        )
        .unwrap();

        let mut app = app();
        app.asset_store = store;
        app.project_dir = std::path::PathBuf::from("/p");
        app.rescan_assets();
        app.tab = crate::app::Tab::Assets;
        app.asset_sel = 0;
        app.toggle_asset_selection();
        let agent_rendered = text(&app, 100, 30);
        assert!(agent_rendered.contains("AGENTS.md"));

        app.asset_sel = 1;
        app.toggle_asset_selection();

        for width in [80, 100, 120] {
            let rendered = text(&app, width, 30);
            for needle in [
                "装备",
                "AGENT.md",
                "Skills",
                "zcode",
                "explore-gate",
                "已选2",
                "(o)",
                "[x]",
            ] {
                assert!(rendered.contains(needle), "missing {needle} at {width}");
            }
        }
        let rendered = text(&app, 100, 30);
        assert!(rendered.contains(".agents/skills/explore-gate"));
    }

    #[test]
    fn assets_view_shows_empty_state() {
        let missing = tempfile::tempdir().unwrap();
        let mut app = app();
        app.asset_store = missing.path().join("missing");
        app.tab = crate::app::Tab::Assets;
        for width in [80, 100, 120] {
            let rendered = text(&app, width, 30);
            assert!(rendered.contains("未找到可复制资产"));
            assert!(rendered.contains("重新扫描"));
        }
    }

    #[test]
    fn ideas_show_feishu_status_at_three_widths() {
        let mut app = app();
        app.tab = crate::app::Tab::Ideas;
        app.feishu_status = crate::app::FeishuStatus::Synced;
        app.store.state.feishu.last_sync_at =
            Some(Utc.with_ymd_and_hms(2026, 12, 2, 3, 32, 0).unwrap());
        app.add_idea("等飞书");
        for width in [80, 100, 120] {
            let rendered = text(&app, width, 30);
            assert!(rendered.contains("飞书"), "missing feishu at {width}");
            assert!(rendered.contains("已同步"), "missing sync at {width}");
        }
        app.feishu_status = crate::app::FeishuStatus::Offline;
        let rendered = text(&app, 100, 30);
        assert!(rendered.contains("离线"));
        assert!(rendered.contains("待传1"));
    }

    #[test]
    fn feishu_modals_render_guidance() {
        let mut app = app();
        app.data_dir = std::path::PathBuf::from("/tmp/dev-workbench-feishu-doc");
        app.modals.push(crate::app::Modal::Feishu(
            crate::app::FeishuModal::NotConfigured,
        ));
        let rendered = text(&app, 110, 35);
        assert!(rendered.contains("飞书"));
        assert!(rendered.contains("offline_access"));
        assert!(rendered.contains("feishu.toml"));

        app.modals.clear();
        app.modals.push(crate::app::Modal::Feishu(
            crate::app::FeishuModal::Authorizing {
                url: "https://example.test/device".into(),
                code: "ABCD-EFGH".into(),
                expires_in: 240,
            },
        ));
        let rendered = text(&app, 110, 35);
        assert!(rendered.contains("用户码"));
        assert!(rendered.contains("ABCD-EFGH"));

        app.modals.clear();
        app.modals
            .push(crate::app::Modal::Feishu(crate::app::FeishuModal::Error(
                "授权失败".into(),
            )));
        let rendered = text(&app, 100, 30);
        assert!(rendered.contains("授权失败"));
    }

    #[test]
    fn keymap_doc_matches_runtime_keymap() {
        for &(key, action) in KEYMAP {
            assert!(DOC.contains(key), "docs/keymap.md missing key {key}");
            assert!(
                DOC.contains(action),
                "docs/keymap.md missing action {action}"
            );
        }
    }
}
