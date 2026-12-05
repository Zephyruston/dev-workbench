use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Paragraph, Wrap};

use crate::app::App;
use crate::ui::widgets::{ACCENT, muted_style, pad, panel};

pub fn render(app: &App, frame: &mut Frame, area: Rect) {
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Length(3), Constraint::Min(0)])
        .split(area);
    render_rail(app, frame, rows[0]);
    render_detail(app, frame, rows[1]);
}

fn render_rail(app: &App, frame: &mut Frame, area: Rect) {
    let counts = app.stage_counts();
    let mut spans = Vec::new();
    for (index, stage) in app.workflow.iter().enumerate() {
        if index > 0 {
            spans.push(Span::styled(" > ", muted_style()));
        }
        let label: String = stage.name.chars().take(2).collect();
        let text = format!("{} {}", label, counts.get(index).copied().unwrap_or(0));
        let style = if index == app.workflow_sel {
            Style::default()
                .fg(Color::Black)
                .bg(ACCENT)
                .add_modifier(Modifier::BOLD)
        } else {
            Style::default().fg(Color::Gray)
        };
        spans.push(Span::styled(text, style));
    }
    let title = match app.focus_idea() {
        Some(idea) => format!(
            "开发流程 · 当前专注: {} ({})",
            idea.title,
            app.stage_name_of(&idea.stage)
        ),
        None => "开发流程 · 未设置当前专注（灵感页按 s）".to_string(),
    };
    let paragraph = Paragraph::new(Line::from(spans)).block(panel(title));
    frame.render_widget(paragraph, area);
}

fn render_detail(app: &App, frame: &mut Frame, area: Rect) {
    let Some(stage) = app.selected_stage() else {
        frame.render_widget(Paragraph::new("没有阶段定义").block(panel("阶段")), area);
        return;
    };
    let counts = app.stage_counts();
    let count = counts.get(app.workflow_sel).copied().unwrap_or(0);
    let tools = if stage.tools.is_empty() {
        "-".to_string()
    } else {
        stage.tools.join("、")
    };
    let skills = if stage.skills.is_empty() {
        "-".to_string()
    } else {
        stage.skills.join("、")
    };
    let manages = if stage.manages.is_empty() {
        "-".to_string()
    } else {
        stage.manages.join("；")
    };
    let lines = vec![
        Line::from(vec![
            Span::styled(
                format!("阶段 {} · {}", app.workflow_sel, stage.name),
                Style::default()
                    .fg(Color::White)
                    .add_modifier(Modifier::BOLD),
            ),
            Span::styled(format!("   {count} 个灵感在此"), muted_style()),
        ]),
        Line::from(""),
        kv("目的", &stage.purpose),
        Line::from(""),
        kv("工具", &tools),
        kv("技能", &skills),
        kv("管什么", &manages),
        kv("出口", &stage.exit),
        Line::from(""),
        Line::from(Span::styled(
            "p / P 推进或回退选中灵感；流程定义可在数据目录用 workflow.toml 覆盖。",
            muted_style(),
        )),
    ];
    let paragraph = Paragraph::new(lines)
        .block(panel("阶段详情"))
        .wrap(Wrap { trim: false });
    frame.render_widget(paragraph, area);
}

fn kv(key: &str, value: &str) -> Line<'static> {
    Line::from(vec![
        Span::styled(pad(key, 10), muted_style()),
        Span::raw(value.to_string()),
    ])
}
