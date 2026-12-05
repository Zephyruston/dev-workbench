use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{List, ListItem, ListState, Paragraph, Wrap};

use crate::app::App;
use crate::domain::Readiness;
use crate::ui::widgets::{OK, WARN, muted_style, panel};

pub fn render(app: &App, frame: &mut Frame, area: Rect) {
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(46), Constraint::Percentage(54)])
        .split(area);
    render_list(app, frame, cols[0]);
    render_detail(app, frame, cols[1]);
}

fn readiness_color(app: &App, idea: &crate::domain::Idea) -> Color {
    match app.idea_readiness(idea) {
        Readiness::Ready { .. } => OK,
        Readiness::Unconfirmed { .. } => WARN,
        Readiness::Blocked { .. } => Color::DarkGray,
    }
}

fn render_list(app: &App, frame: &mut Frame, area: Rect) {
    let items: Vec<ListItem> = app
        .store
        .state
        .ideas
        .iter()
        .map(|idea| {
            let stage = app.stage_name_of(&idea.stage);
            let shelved = if idea.shelved { " · 搁置" } else { "" };
            let line = Line::from(vec![
                Span::styled(idea.title.clone(), Style::default().fg(Color::White)),
                Span::styled(shelved, muted_style()),
            ]);
            let sub = Line::from(vec![
                Span::raw("  "),
                Span::styled(stage, muted_style()),
                Span::styled(" · ", muted_style()),
                Span::styled(
                    app.readiness_label(idea),
                    Style::default().fg(readiness_color(app, idea)),
                ),
            ]);
            ListItem::new(vec![line, sub])
        })
        .collect();

    let mut state = ListState::default();
    if !items.is_empty() {
        state = state.with_selected(Some(app.ideas_sel.min(items.len() - 1)));
    }
    let focus = app
        .focus_idea()
        .map(|idea| format!(" · 当前: {}", idea.title))
        .unwrap_or_default();
    let list = List::new(items)
        .block(panel(format!(
            "灵感 ({}) · 飞书{}{}",
            app.store.state.ideas.len(),
            app.feishu_badge(),
            focus
        )))
        .highlight_style(
            Style::default()
                .bg(Color::DarkGray)
                .add_modifier(Modifier::BOLD),
        )
        .highlight_symbol("> ");
    frame.render_stateful_widget(list, area, &mut state);
}

fn render_detail(app: &App, frame: &mut Frame, area: Rect) {
    let Some(idea) = app.selected_idea() else {
        frame.render_widget(
            Paragraph::new(format!(
                "还没有灵感。按 n 记录第一条。\n\n{}",
                app.feishu_detail()
            ))
            .block(panel("详情"))
            .wrap(Wrap { trim: false }),
            area,
        );
        return;
    };
    let readiness = app.idea_readiness(idea);
    let mut lines = vec![Line::from(Span::styled(
        idea.title.clone(),
        Style::default()
            .fg(Color::White)
            .add_modifier(Modifier::BOLD),
    ))];
    if let Some(note) = &idea.note {
        lines.extend(note.lines().map(|line| Line::from(line.to_string())));
    }
    lines.push(Line::from(""));

    let mut meta = vec![
        Span::styled(app.stage_name_of(&idea.stage), muted_style()),
        Span::styled(" · ", muted_style()),
        Span::styled(
            app.readiness_label(idea),
            Style::default().fg(readiness_color(app, idea)),
        ),
    ];
    if idea.estimate.is_some() {
        meta.push(Span::styled(
            format!(" · 预估 {}", idea.estimate_label()),
            muted_style(),
        ));
    }
    lines.push(Line::from(meta));

    match readiness {
        Readiness::Blocked { short_by, .. } if short_by > 0 => {
            lines.push(Line::from(Span::styled(
                format!("还差 {short_by}"),
                Style::default().fg(WARN),
            )));
        }
        Readiness::Unconfirmed { estimate_unit } => {
            lines.push(Line::from(Span::styled(
                format!("当前没有 {estimate_unit} 计价的额度，无法确认是否够"),
                Style::default().fg(WARN),
            )));
        }
        _ => {}
    }
    if let Some(link) = &idea.link {
        lines.push(Line::from(vec![
            Span::styled("关联 ", muted_style()),
            Span::raw(link.clone()),
        ]));
    }
    lines.push(Line::from(""));
    lines.push(Line::from(Span::styled(
        format!(
            "创建 {} · 更新 {}",
            idea.created_at
                .with_timezone(&crate::domain::offer::cn_tz())
                .format("%m-%d %H:%M"),
            idea.updated_at
                .with_timezone(&crate::domain::offer::cn_tz())
                .format("%m-%d %H:%M")
        ),
        muted_style(),
    )));
    lines.push(Line::from(Span::styled(app.feishu_detail(), muted_style())));
    if idea.stage_unconfirmed {
        lines.push(Line::from(Span::styled(
            "阶段待确认：飞书里的阶段不在当前流程中",
            Style::default().fg(WARN),
        )));
    }
    let paragraph = Paragraph::new(lines)
        .block(panel("详情"))
        .wrap(Wrap { trim: false });
    frame.render_widget(paragraph, area);
}
