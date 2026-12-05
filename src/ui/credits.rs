use ratatui::Frame;
use ratatui::layout::{Constraint, Direction, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{List, ListItem, ListState, Paragraph, Wrap};

use crate::app::App;
use crate::domain::{OfferStatus, Origin, format_amount};
use crate::ui::widgets::{ACCENT, MUTED, OK, WARN, countdown, muted_style, pad, panel};

pub fn render(app: &App, frame: &mut Frame, area: Rect) {
    let cols = Layout::default()
        .direction(Direction::Horizontal)
        .constraints([Constraint::Percentage(58), Constraint::Percentage(42)])
        .split(area);
    render_list(app, frame, cols[0]);
    render_detail(app, frame, cols[1]);
}

fn render_list(app: &App, frame: &mut Frame, area: Rect) {
    let now = app.now();
    let offers = app.filtered_offers();
    let items: Vec<ListItem> = offers
        .iter()
        .map(|offer| {
            let status = offer.status(&app.store.state.grants, now);
            let (mark, color) = match status {
                OfferStatus::Claimable => ("[ ]", ACCENT),
                OfferStatus::Claimed => ("[x]", OK),
                OfferStatus::Expired => ("[-]", MUTED),
            };
            let line = Line::from(vec![
                Span::styled(mark, Style::default().fg(color)),
                Span::raw(" "),
                Span::styled(offer.name.clone(), Style::default().fg(Color::White)),
            ]);
            let sub = Line::from(vec![
                Span::raw("    "),
                Span::styled(
                    format!("{}{}", format_amount(offer.amount), offer.unit),
                    Style::default().fg(WARN),
                ),
                Span::styled(
                    format!(
                        " · {} · {}{}",
                        offer.claim_kind.label(),
                        offer.window.label(),
                        if offer.origin == Origin::Manual {
                            " · 手动"
                        } else {
                            ""
                        }
                    ),
                    muted_style(),
                ),
            ]);
            ListItem::new(vec![line, sub])
        })
        .collect();

    let mut state = ListState::default();
    if !items.is_empty() {
        state = state.with_selected(Some(app.credits_sel.min(items.len() - 1)));
    }
    let list = List::new(items)
        .block(panel(format!(
            "羊毛 · {} ({} 条)",
            app.filter.label(),
            offers.len()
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
    let now = app.now();
    let Some(offer) = app.selected_offer() else {
        frame.render_widget(Paragraph::new("没有选中的条目").block(panel("详情")), area);
        return;
    };
    let status = offer.status(&app.store.state.grants, now);
    let next = offer.next_open(&app.store.state.grants, now);
    let status_label = if offer.is_auto() && status == OfferStatus::Claimable {
        "待确认到账"
    } else {
        status.label()
    };
    let next_label = if status == OfferStatus::Claimable {
        "下次刷新"
    } else {
        "下次开窗"
    };
    let mut lines = vec![
        Line::from(Span::styled(
            offer.name.clone(),
            Style::default()
                .fg(Color::White)
                .add_modifier(Modifier::BOLD),
        )),
        Line::from(Span::styled(
            format!("{} · {}", offer.provider, offer.claim_kind.label()),
            muted_style(),
        )),
        Line::from(""),
        kv(
            "条目",
            match offer.origin {
                Origin::Manual => "手动新增",
                Origin::Feed => "资讯同步",
                Origin::Seed => "内置快照",
            },
        ),
        kv("分类", offer.category.as_deref().unwrap_or("-")),
        kv(
            "额度",
            &format!("{}{}", format_amount(offer.amount), offer.unit),
        ),
        kv("窗口", &offer.window.label()),
        kv("有效期", &offer.expiry_rule.label()),
        kv("状态", status_label),
    ];
    if status != OfferStatus::Expired && !matches!(offer.window, crate::domain::Window::None) {
        lines.push(kv(next_label, &format!("{} 后", countdown(now, next))));
    }
    if let Some(end) = offer.campaign_end {
        lines.push(kv(
            "活动截止",
            &end.with_timezone(&crate::domain::offer::cn_tz())
                .format("%Y-%m-%d %H:%M")
                .to_string(),
        ));
    }
    if let Some(date) = offer.source_date {
        lines.push(kv("来源日期", &date.to_string()));
    }
    if let Some(link) = &offer.link {
        lines.push(kv("链接", link));
    }
    if let Some(notes) = &offer.notes {
        lines.push(Line::from(""));
        lines.extend(notes.lines().map(|line| Line::from(line.to_string())));
    }
    if offer.previous_cycle_missed(&app.store.state.grants, now) && status == OfferStatus::Claimable
    {
        lines.push(Line::from(Span::styled(
            "上一轮未领取（该条目不补）",
            Style::default().fg(MUTED),
        )));
    }
    let paragraph = Paragraph::new(lines)
        .block(panel("详情"))
        .wrap(Wrap { trim: false });
    frame.render_widget(paragraph, area);
}

fn kv(key: &str, value: &str) -> Line<'static> {
    Line::from(vec![
        Span::styled(pad(key, 10), muted_style()),
        Span::raw(value.to_string()),
    ])
}
