use chrono::{DateTime, Datelike, Duration, FixedOffset, NaiveDate, TimeZone, Utc};
use serde::{Deserialize, Serialize};

use super::grant::Grant;

pub const CN_OFFSET_SECS: i32 = 8 * 3600;

pub fn cn_tz() -> FixedOffset {
    FixedOffset::east_opt(CN_OFFSET_SECS).expect("valid offset")
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ClaimKind {
    CheckIn,
    Login,
    Auto,
    OneOff,
    Manual,
}

impl ClaimKind {
    pub fn label(self) -> &'static str {
        match self {
            ClaimKind::CheckIn => "签到",
            ClaimKind::Login => "登录",
            ClaimKind::Auto => "自动到账",
            ClaimKind::OneOff => "一次性",
            ClaimKind::Manual => "手动",
        }
    }

    pub const ALL: [ClaimKind; 5] = [
        ClaimKind::CheckIn,
        ClaimKind::Login,
        ClaimKind::Auto,
        ClaimKind::OneOff,
        ClaimKind::Manual,
    ];
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum Window {
    DailyAt { hour: u32, minute: u32 },
    MonthlyAt { day: u32, hour: u32, minute: u32 },
    Rolling24h,
    None,
}

impl Default for Window {
    fn default() -> Self {
        Window::DailyAt { hour: 0, minute: 0 }
    }
}

impl Window {
    pub fn label(&self) -> String {
        match self {
            Window::DailyAt { hour, minute } => format!("每天 {hour:02}:{minute:02} 刷新"),
            Window::MonthlyAt { day, hour, minute } => {
                format!("每月 {day} 日 {hour:02}:{minute:02} 刷新")
            }
            Window::Rolling24h => "每 24 小时一轮".to_string(),
            Window::None => "一次性".to_string(),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum ExpiryRule {
    #[default]
    SameCycle,
    RelativeDays {
        days: i64,
    },
    Absolute {
        at: DateTime<Utc>,
    },
    ConditionalLogin {
        days: i64,
    },
}

impl ExpiryRule {
    pub fn label(&self) -> String {
        match self {
            ExpiryRule::SameCycle => "本周期内有效".to_string(),
            ExpiryRule::RelativeDays { days } => format!("领取后 {days} 天"),
            ExpiryRule::Absolute { at } => format!(
                "截止 {}",
                at.with_timezone(&cn_tz()).format("%Y-%m-%d %H:%M")
            ),
            ExpiryRule::ConditionalLogin { days } => format!("登录后 {days} 个自然日"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Origin {
    #[default]
    Seed,
    Feed,
    Manual,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Offer {
    pub id: String,
    pub provider: String,
    pub name: String,
    pub amount: i64,
    pub unit: String,
    pub claim_kind: ClaimKind,
    #[serde(default)]
    pub window: Window,
    #[serde(default)]
    pub expiry_rule: ExpiryRule,
    #[serde(default)]
    pub campaign_end: Option<DateTime<Utc>>,
    #[serde(default)]
    pub link: Option<String>,
    #[serde(default)]
    pub source_date: Option<chrono::NaiveDate>,
    #[serde(default)]
    pub notes: Option<String>,
    #[serde(default)]
    pub shared_group: Option<String>,
    #[serde(default)]
    pub category: Option<String>,
    #[serde(default)]
    pub origin: Origin,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OfferStatus {
    Claimable,
    Claimed,
    Expired,
}

impl OfferStatus {
    pub fn label(self) -> &'static str {
        match self {
            OfferStatus::Claimable => "可领",
            OfferStatus::Claimed => "已领",
            OfferStatus::Expired => "已结束",
        }
    }
}

impl Offer {
    pub fn is_auto(&self) -> bool {
        matches!(self.claim_kind, ClaimKind::Auto)
    }

    pub fn cycle_bounds(
        &self,
        grants: &[Grant],
        now: DateTime<Utc>,
    ) -> (DateTime<Utc>, DateTime<Utc>) {
        match &self.window {
            Window::DailyAt { hour, minute } => {
                let tz = cn_tz();
                let local = now.with_timezone(&tz);
                let naive = local
                    .date_naive()
                    .and_hms_opt(*hour, *minute, 0)
                    .expect("valid time");
                let reset_today = tz.from_local_datetime(&naive).single().expect("local time");
                let start_local = if local >= reset_today {
                    reset_today
                } else {
                    reset_today - Duration::days(1)
                };
                let start = start_local.with_timezone(&Utc);
                (start, start + Duration::days(1))
            }
            Window::MonthlyAt { day, hour, minute } => {
                let tz = cn_tz();
                let local = now.with_timezone(&tz);
                let (year, month) = (local.year(), local.month());
                let this = monthly_reset(year, month, *day, *hour, *minute, tz);
                let (start_local, end_local) = if local >= this {
                    let (next_year, next_month) = next_month(year, month);
                    (
                        this,
                        monthly_reset(next_year, next_month, *day, *hour, *minute, tz),
                    )
                } else {
                    let (prev_year, prev_month) = previous_month(year, month);
                    (
                        monthly_reset(prev_year, prev_month, *day, *hour, *minute, tz),
                        this,
                    )
                };
                (
                    start_local.with_timezone(&Utc),
                    end_local.with_timezone(&Utc),
                )
            }
            Window::Rolling24h => {
                let last = grants
                    .iter()
                    .filter(|g| g.offer_id == self.id)
                    .map(|g| g.claimed_at)
                    .max();
                match last {
                    Some(t) if t + Duration::days(1) > now => (t, t + Duration::days(1)),
                    _ => (now, now + Duration::days(1)),
                }
            }
            Window::None => (DateTime::<Utc>::UNIX_EPOCH, now + Duration::days(1)),
        }
    }

    pub fn claimed_this_cycle(&self, grants: &[Grant], now: DateTime<Utc>) -> bool {
        match self.window {
            Window::None => grants.iter().any(|g| g.offer_id == self.id),
            _ => {
                let (start, _) = self.cycle_bounds(grants, now);
                grants
                    .iter()
                    .any(|g| g.offer_id == self.id && g.claimed_at >= start && g.claimed_at <= now)
            }
        }
    }

    pub fn status(&self, grants: &[Grant], now: DateTime<Utc>) -> OfferStatus {
        if let Some(end) = self.campaign_end
            && now >= end
        {
            return OfferStatus::Expired;
        }
        if self.claimed_this_cycle(grants, now) {
            OfferStatus::Claimed
        } else {
            OfferStatus::Claimable
        }
    }

    pub fn next_open(&self, grants: &[Grant], now: DateTime<Utc>) -> DateTime<Utc> {
        self.cycle_bounds(grants, now).1
    }

    pub fn compute_expiry(&self, now: DateTime<Utc>, cycle_start: DateTime<Utc>) -> DateTime<Utc> {
        let base = match &self.expiry_rule {
            ExpiryRule::SameCycle => cycle_start + Duration::days(1),
            ExpiryRule::RelativeDays { days } | ExpiryRule::ConditionalLogin { days } => {
                now + Duration::days(*days)
            }
            ExpiryRule::Absolute { at } => *at,
        };
        match self.campaign_end {
            Some(end) => base.min(end),
            None => base,
        }
    }

    pub fn previous_cycle_missed(&self, grants: &[Grant], now: DateTime<Utc>) -> bool {
        if !matches!(self.window, Window::DailyAt { .. }) {
            return false;
        }
        let (start, _) = self.cycle_bounds(grants, now);
        let prev_start = start - Duration::days(1);
        !grants
            .iter()
            .any(|g| g.offer_id == self.id && g.claimed_at >= prev_start && g.claimed_at < start)
    }
}

fn monthly_reset(
    year: i32,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
    tz: FixedOffset,
) -> DateTime<FixedOffset> {
    let next_first = if month == 12 {
        NaiveDate::from_ymd_opt(year + 1, 1, 1)
    } else {
        NaiveDate::from_ymd_opt(year, month + 1, 1)
    }
    .expect("valid next month");
    let last_day = (next_first - Duration::days(1)).day();
    let date = NaiveDate::from_ymd_opt(year, month, day.clamp(1, last_day)).expect("valid date");
    tz.from_local_datetime(&date.and_hms_opt(hour, minute, 0).expect("valid time"))
        .single()
        .expect("local time")
}

fn next_month(year: i32, month: u32) -> (i32, u32) {
    if month == 12 {
        (year + 1, 1)
    } else {
        (year, month + 1)
    }
}

fn previous_month(year: i32, month: u32) -> (i32, u32) {
    if month == 1 {
        (year - 1, 12)
    } else {
        (year, month - 1)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::grant::Grant;

    fn utc(y: i32, m: u32, d: u32, h: u32, min: u32) -> DateTime<Utc> {
        cn_tz()
            .with_ymd_and_hms(y, m, d, h, min, 0)
            .single()
            .unwrap()
            .with_timezone(&Utc)
    }

    fn offer(window: Window, expiry: ExpiryRule) -> Offer {
        Offer {
            id: "qoder".into(),
            provider: "Qoder".into(),
            name: "Qoder".into(),
            amount: 100,
            unit: "Credits".into(),
            claim_kind: ClaimKind::CheckIn,
            window,
            expiry_rule: expiry,
            campaign_end: None,
            link: None,
            source_date: None,
            notes: None,
            shared_group: None,
            category: None,
            origin: Origin::Seed,
        }
    }

    fn grant(claimed_at: DateTime<Utc>) -> Grant {
        Grant {
            id: "g1".into(),
            offer_id: "qoder".into(),
            offer_name: "Qoder".into(),
            amount: 100,
            unit: "Credits".into(),
            claimed_at,
            expires_at: claimed_at + Duration::days(30),
            used: 0,
            note: None,
            manual: false,
            cycle_start: Some(claimed_at),
        }
    }

    #[test]
    fn cross_midnight_window_stays_open_before_reset() {
        let o = offer(
            Window::DailyAt {
                hour: 10,
                minute: 0,
            },
            ExpiryRule::RelativeDays { days: 30 },
        );
        let now = utc(2026, 12, 2, 9, 30);
        let (start, end) = o.cycle_bounds(&[], now);
        assert_eq!(start, utc(2026, 12, 1, 10, 0));
        assert_eq!(end, utc(2026, 12, 2, 10, 0));
        assert_eq!(o.status(&[], now), OfferStatus::Claimable);
    }

    #[test]
    fn claimed_cycle_waits_for_next_open() {
        let o = offer(
            Window::DailyAt {
                hour: 10,
                minute: 0,
            },
            ExpiryRule::RelativeDays { days: 30 },
        );
        let now = utc(2026, 12, 2, 9, 30);
        let grants = vec![grant(utc(2026, 12, 1, 10, 30))];
        assert_eq!(o.status(&grants, now), OfferStatus::Claimed);
        assert_eq!(o.next_open(&grants, now), utc(2026, 12, 2, 10, 0));
    }

    #[test]
    fn claims_after_reset_belong_to_new_cycle() {
        let o = offer(
            Window::DailyAt {
                hour: 10,
                minute: 0,
            },
            ExpiryRule::RelativeDays { days: 30 },
        );
        let now = utc(2026, 12, 2, 10, 30);
        let grants = vec![grant(utc(2026, 12, 2, 10, 5))];
        assert_eq!(o.status(&grants, now), OfferStatus::Claimed);
        let (start, _) = o.cycle_bounds(&grants, now);
        assert_eq!(start, utc(2026, 12, 2, 10, 0));
    }

    #[test]
    fn campaign_end_clamps_relative_expiry() {
        let mut o = offer(
            Window::DailyAt { hour: 0, minute: 0 },
            ExpiryRule::RelativeDays { days: 30 },
        );
        o.campaign_end = Some(utc(2026, 12, 31, 23, 59));
        let now = utc(2026, 12, 10, 12, 0);
        let (start, _) = o.cycle_bounds(&[], now);
        assert_eq!(o.compute_expiry(now, start), utc(2026, 12, 31, 23, 59));
    }

    #[test]
    fn same_cycle_expires_at_next_reset() {
        let o = offer(
            Window::DailyAt { hour: 8, minute: 0 },
            ExpiryRule::SameCycle,
        );
        let now = utc(2026, 12, 2, 9, 0);
        let (start, end) = o.cycle_bounds(&[], now);
        assert_eq!(o.compute_expiry(now, start), end);
        assert_eq!(end, utc(2026, 12, 3, 8, 0));
    }

    #[test]
    fn expired_campaign_is_not_claimable() {
        let mut o = offer(
            Window::DailyAt { hour: 0, minute: 0 },
            ExpiryRule::SameCycle,
        );
        o.campaign_end = Some(utc(2026, 12, 1, 0, 0));
        assert_eq!(o.status(&[], utc(2026, 12, 2, 0, 0)), OfferStatus::Expired);
    }

    #[test]
    fn monthly_window_uses_recent_and_next_month() {
        let o = offer(
            Window::MonthlyAt {
                day: 1,
                hour: 10,
                minute: 0,
            },
            ExpiryRule::SameCycle,
        );
        let now = utc(2026, 1, 15, 12, 0);
        let (start, end) = o.cycle_bounds(&[], now);
        assert_eq!(start, utc(2026, 1, 1, 10, 0));
        assert_eq!(end, utc(2026, 2, 1, 10, 0));
        assert_eq!(o.status(&[], now), OfferStatus::Claimable);
    }

    #[test]
    fn monthly_day_clamps_for_short_months() {
        let o = offer(
            Window::MonthlyAt {
                day: 31,
                hour: 0,
                minute: 0,
            },
            ExpiryRule::SameCycle,
        );
        let now = utc(2026, 2, 15, 0, 0);
        let (start, end) = o.cycle_bounds(&[], now);
        assert_eq!(start, utc(2026, 1, 31, 0, 0));
        assert_eq!(end, utc(2026, 2, 28, 0, 0));
    }

    #[test]
    fn previous_cycle_missed_detects_gap() {
        let o = offer(
            Window::DailyAt {
                hour: 10,
                minute: 0,
            },
            ExpiryRule::RelativeDays { days: 1 },
        );
        let now = utc(2026, 12, 2, 11, 0);
        assert!(o.previous_cycle_missed(&[], now));
        let grants = vec![grant(utc(2026, 12, 1, 12, 0))];
        assert!(!o.previous_cycle_missed(&grants, now));
    }
}
