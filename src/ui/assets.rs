use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{List, ListItem, ListState, Paragraph, Wrap};

use crate::app::App;
use crate::assets::{AssetKind, AssetUnit, target_path};
use crate::ui::widgets::{ACCENT, BAD, MUTED, OK, WARN, muted_style, pad, panel, short};

pub fn render(app: &App, frame: &mut Frame, area: Rect) {
    let report_height = if app.asset_report.is_some() { 6 } else { 0 };
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(0), Constraint::Length(report_height)])
        .split(area);
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(56), Constraint::Percentage(44)])
        .split(rows[0]);
    render_list(app, frame, cols[0]);
    render_detail(app, frame, cols[1]);
    if app.asset_report.is_some() {
        render_report(app, frame, rows[1]);
    }
}

fn render_list(app: &App, frame: &mut Frame, area: Rect) {
    if app.assets.is_empty() {
        let lines = vec![
            Line::from(Span::styled(
                "未找到可复制资产",
                Style::default().fg(WARN).add_modifier(Modifier::BOLD),
            )),
            Line::from(""),
            Line::from(Span::styled("来源", muted_style())),
            Line::from(app.asset_store.display().to_string()),
            Line::from(""),
            Line::from(Span::styled("按 r 重新扫描", muted_style())),
        ];
        frame.render_widget(
            Paragraph::new(lines)
                .block(panel("装备"))
                .wrap(Wrap { trim: false }),
            area,
        );
        return;
    }

    let agent_indices: Vec<usize> = app
        .assets
        .iter()
        .enumerate()
        .filter(|(_, unit)| unit.kind == AssetKind::AgentMd)
        .map(|(index, _)| index)
        .collect();
    let skill_indices: Vec<usize> = app
        .assets
        .iter()
        .enumerate()
        .filter(|(_, unit)| unit.kind == AssetKind::Skill)
        .map(|(index, _)| index)
        .collect();

    let mut items = Vec::new();
    let mut selected_row = None;
    if !agent_indices.is_empty() {
        items.push(section_item("AGENT.md · 单选"));
        for &index in &agent_indices {
            if index == app.asset_sel {
                selected_row = Some(items.len());
            }
            items.push(unit_item(app, &app.assets[index]));
        }
    }
    if !skill_indices.is_empty() {
        items.push(section_item("Skills · 多选"));
        for &index in &skill_indices {
            if index == app.asset_sel {
                selected_row = Some(items.len());
            }
            items.push(unit_item(app, &app.assets[index]));
        }
    }

    let selected_count = app.selected_agentmd.iter().count() + app.selected_skills.len();
    let title = format!(
        "装备 · {} AGENT.md / {} skill · 已选 {selected_count}",
        agent_indices.len(),
        skill_indices.len()
    );
    let mut state = ListState::default();
    if let Some(row) = selected_row {
        state = state.with_selected(Some(row));
    }
    let list = List::new(items)
        .block(panel(title))
        .highlight_style(
            Style::default()
                .bg(Color::DarkGray)
                .add_modifier(Modifier::BOLD),
        )
        .highlight_symbol("> ");
    frame.render_stateful_widget(list, area, &mut state);
}

fn render_detail(app: &App, frame: &mut Frame, area: Rect) {
    let Some(unit) = app.selected_asset() else {
        frame.render_widget(
            Paragraph::new("没有可显示的资产").block(panel("资产详情")),
            area,
        );
        return;
    };

    let mut lines = vec![
        Line::from(Span::styled(
            unit.name.clone(),
            Style::default()
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
        )),
        Line::from(Span::styled(unit.kind.label(), muted_style())),
        Line::from(""),
        kv("简介", unit.summary.as_deref().unwrap_or("-")),
        kv("来源", &unit.source.display().to_string()),
        kv(
            "目标",
            &target_path(&app.project_dir, unit).display().to_string(),
        ),
        Line::from(""),
        Line::from(Span::styled(
            if unit.kind == AssetKind::AgentMd {
                "AGENT.md 单选；已有 AGENTS.md 时跳过。"
            } else {
                "skill 可多选；整个目录会复制到 .agents/skills/。"
            },
            muted_style(),
        )),
        Line::from(Span::styled("space 选择 · c 复制 · r 重扫", muted_style())),
    ];
    let selected = selected_count(app);
    lines.push(Line::from(Span::styled(
        format!("当前已选 {selected} 项"),
        Style::default().fg(if selected > 0 { OK } else { MUTED }),
    )));
    frame.render_widget(
        Paragraph::new(lines)
            .block(panel("资产详情"))
            .wrap(Wrap { trim: false }),
        area,
    );
}

fn render_report(app: &App, frame: &mut Frame, area: Rect) {
    let Some(report) = &app.asset_report else {
        return;
    };
    let mut lines = vec![Line::from(vec![
        Span::styled(
            format!("{} 成功", report.copied.len()),
            Style::default().fg(OK),
        ),
        Span::raw(" · "),
        Span::styled(
            format!("{} 跳过", report.skipped.len()),
            Style::default().fg(WARN),
        ),
        Span::raw(" · "),
        Span::styled(
            format!("{} 失败", report.failed.len()),
            Style::default().fg(BAD),
        ),
    ])];
    let width = area.width.saturating_sub(4) as usize;
    for detail in report.details() {
        lines.push(Line::from(Span::styled(
            short(&detail, width),
            muted_style(),
        )));
    }
    frame.render_widget(
        Paragraph::new(lines)
            .block(panel("上次复制"))
            .wrap(Wrap { trim: false }),
        area,
    );
}

fn unit_item(app: &App, unit: &AssetUnit) -> ListItem<'static> {
    let checked = match unit.kind {
        AssetKind::AgentMd => app.selected_agentmd.as_deref() == Some(unit.name.as_str()),
        AssetKind::Skill => app.selected_skills.contains(&unit.name),
    };
    let mark = match unit.kind {
        AssetKind::AgentMd => {
            if checked {
                "(o)"
            } else {
                "( )"
            }
        }
        AssetKind::Skill => {
            if checked {
                "[x]"
            } else {
                "[ ]"
            }
        }
    };
    let mark_style = if checked {
        Style::default().fg(OK).add_modifier(Modifier::BOLD)
    } else {
        muted_style()
    };
    let summary = unit.summary.as_deref().unwrap_or("-");
    ListItem::new(Line::from(vec![
        Span::styled(format!("{mark} "), mark_style),
        Span::styled(unit.name.clone(), Style::default().fg(Color::White)),
        Span::styled(format!("  {summary}"), muted_style()),
    ]))
}

fn section_item(title: &str) -> ListItem<'static> {
    ListItem::new(Line::from(Span::styled(
        title.to_string(),
        Style::default().fg(ACCENT).add_modifier(Modifier::BOLD),
    )))
}

fn selected_count(app: &App) -> usize {
    app.selected_agentmd.iter().count() + app.selected_skills.len()
}

fn kv(key: &str, value: &str) -> Line<'static> {
    Line::from(vec![
        Span::styled(pad(key, 6), muted_style()),
        Span::raw(value.to_string()),
    ])
}
