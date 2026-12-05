use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{List, ListItem, ListState, Paragraph, Wrap};

use crate::app::App;
use crate::domain::{OfferStatus, format_amount};
use crate::ui::widgets::{ACCENT, MUTED, OK, WARN, countdown, muted_style, pad, panel, short};

pub fn render(app: &App, frame: &mut Frame, area: Rect) {
    let rows = Layout::default()
        .direction(Direction::Vertical)
        .constraints([Constraint::Min(0), Constraint::Length(3)])
        .split(area);
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([
            Constraint::Percentage(28),
            Constraint::Percentage(44),
            Constraint::Percentage(28),
        ])
        .split(rows[0]);

    render_balances(app, frame, cols[0]);
    render_claimable(app, frame, cols[1]);
    render_expiring(app, frame, cols[2]);
    render_banner(app, frame, rows[1]);
}

fn render_balances(app: &App, frame: &mut Frame, area: Rect) {
    let balances = app.balances();
    let mut lines = Vec::new();
    if balances.is_empty() {
        lines.push(Line::from(Span::styled("暂无有效额度", muted_style())));
        lines.push(Line::from(Span::styled("按 2 去领取", muted_style())));
    } else {
        for (unit, amount) in &balances {
            lines.push(Line::from(vec![
                Span::styled(format_amount(*amount), Style::default().fg(OK)),
                Span::raw(format!(" {unit}")),
            ]));
        }
    }
    lines.push(Line::from(""));
    lines.push(Line::from(format!(
        "等待 {} · 可开工 {}",
        app.waiting_ideas().len(),
        app.ready_waiting_count()
    )));
    let paragraph = Paragraph::new(lines)
        .block(panel("有效额度"))
        .wrap(Wrap { trim: true });
    frame.render_widget(paragraph, area);
}

fn render_claimable(app: &App, frame: &mut Frame, area: Rect) {
    let now = app.now();
    let offers = app.claimable_offers();
    let claimed = app
        .offers
        .iter()
        .filter(|offer| offer.status(&app.store.state.grants, now) == OfferStatus::Claimed)
        .count();
    let items: Vec<ListItem> = offers
        .iter()
        .map(|offer| {
            let mark = if offer.is_auto() { "[~]" } else { "[ ]" };
            let window = match offer.window {
                crate::domain::Window::DailyAt { hour, minute } => {
                    format!("{hour:02}:{minute:02}")
                }
                crate::domain::Window::MonthlyAt { day, .. } => format!("每月{day}日"),
                crate::domain::Window::Rolling24h => "24h".to_string(),
                crate::domain::Window::None => "一次".to_string(),
            };
            let line = Line::from(vec![
                Span::styled(mark, Style::default().fg(ACCENT)),
                Span::raw(format!(" {} ", pad(&offer.provider, 7))),
                Span::styled(
                    format!("{}{}", format_amount(offer.amount), offer.unit),
                    Style::default().fg(Color::White),
                ),
                Span::styled(format!("  {window}"), muted_style()),
            ]);
            ListItem::new(line)
        })
        .collect();

    let mut state = ListState::default();
    if !items.is_empty() {
        state = state.with_selected(Some(app.today_sel.min(items.len() - 1)));
    }
    let list = List::new(items)
        .block(panel(format!(
            "今日可领 · 待领 {} · 已领 {}",
            offers.len(),
            claimed
        )))
        .highlight_style(
            Style::default()
                .bg(Color::DarkGray)
                .add_modifier(ratatui::style::Modifier::BOLD),
        )
        .highlight_symbol("> ");
    frame.render_stateful_widget(list, area, &mut state);
}

fn render_expiring(app: &App, frame: &mut Frame, area: Rect) {
    let now = app.now();
    let grants = app.expiring();
    let mut lines = Vec::new();
    if grants.is_empty() {
        lines.push(Line::from(Span::styled("暂无有效额度", muted_style())));
    }
    for grant in grants {
        let name = app
            .offer_by_id(&grant.offer_id)
            .map(|offer| offer.name.as_str())
            .unwrap_or(grant.offer_name.as_str());
        lines.push(Line::from(Span::styled(
            short(name, 16),
            Style::default().fg(Color::White),
        )));
        lines.push(Line::from(vec![
            Span::styled(app.grant_remaining_label(grant), Style::default().fg(OK)),
            Span::raw(" · "),
            Span::styled(countdown(now, grant.expires_at), Style::default().fg(WARN)),
        ]));
    }
    let paragraph = Paragraph::new(lines)
        .block(panel("最近过期"))
        .wrap(Wrap { trim: true });
    frame.render_widget(paragraph, area);
}

fn render_banner(app: &App, frame: &mut Frame, area: Rect) {
    let waiting = app.waiting_ideas().len();
    let style = if app.has_valid_quota() && waiting > 0 {
        Style::default().fg(Color::Black).bg(OK)
    } else if app.has_valid_quota() {
        Style::default().fg(Color::Black).bg(WARN)
    } else {
        Style::default().fg(MUTED)
    };
    let banner = Paragraph::new(Line::from(Span::styled(
        format!(" {} ", app.banner()),
        style,
    )))
    .block(panel("开工"));
    frame.render_widget(banner, area);
}
