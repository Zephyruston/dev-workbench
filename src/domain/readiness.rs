use chrono::{DateTime, Utc};

use super::grant::Grant;
use super::idea::Idea;
use super::units::{Amount, Unit};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Trigger {
    pub unit: Unit,
    pub amount: Amount,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockReason {
    NoQuota,
    Short,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Readiness {
    Ready {
        trigger: Option<Trigger>,
    },
    Blocked {
        reason: BlockReason,
        short_by: Amount,
    },
    Unconfirmed {
        estimate_unit: Unit,
    },
}

impl Readiness {
    pub fn is_ready(&self) -> bool {
        matches!(self, Readiness::Ready { .. })
    }

    pub fn label(&self) -> &'static str {
        match self {
            Readiness::Ready { .. } => "可以开工",
            Readiness::Blocked { .. } => "额度不足",
            Readiness::Unconfirmed { .. } => "额度待确认",
        }
    }
}

pub fn verdict(idea: &Idea, grants: &[Grant], now: DateTime<Utc>) -> Readiness {
    let valid: Vec<&Grant> = grants.iter().filter(|g| g.is_valid(now)).collect();
    if valid.is_empty() {
        return Readiness::Blocked {
            reason: BlockReason::NoQuota,
            short_by: 0,
        };
    }

    match &idea.estimate {
        None => Readiness::Ready {
            trigger: Some(Trigger {
                unit: valid[0].unit.clone(),
                amount: valid[0].remaining(),
            }),
        },
        Some(estimate) => {
            let same: Vec<&Grant> = valid
                .iter()
                .copied()
                .filter(|g| g.unit == estimate.unit)
                .collect();
            if same.is_empty() {
                return Readiness::Unconfirmed {
                    estimate_unit: estimate.unit.clone(),
                };
            }
            let sum: Amount = same.iter().map(|g| g.remaining()).sum();
            if sum >= estimate.amount {
                Readiness::Ready { trigger: None }
            } else {
                Readiness::Blocked {
                    reason: BlockReason::Short,
                    short_by: estimate.amount - sum,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::idea::Estimate;
    use chrono::Duration;

    fn idea(estimate: Option<(i64, &str)>) -> Idea {
        let now = Utc::now();
        let mut idea = Idea::new("i1".into(), "x".into(), now);
        idea.estimate = estimate.map(|(amount, unit)| Estimate {
            amount,
            unit: unit.to_string(),
        });
        idea
    }

    fn grant(amount: i64, unit: &str, expires_in_days: i64) -> Grant {
        let now = Utc::now();
        Grant {
            id: "g".into(),
            offer_id: "o".into(),
            offer_name: "O".into(),
            amount,
            unit: unit.into(),
            claimed_at: now,
            expires_at: now + Duration::days(expires_in_days),
            used: 0,
            note: None,
            manual: false,
            cycle_start: None,
        }
    }

    #[test]
    fn no_estimate_ready_with_any_valid_quota() {
        let now = Utc::now();
        let grants = vec![grant(50, "积分", 1)];
        let result = verdict(&idea(None), &grants, now);
        assert!(result.is_ready());
        match result {
            Readiness::Ready { trigger: Some(t) } => {
                assert_eq!(t.unit, "积分");
                assert_eq!(t.amount, 50);
            }
            _ => panic!("expected trigger"),
        }
    }

    #[test]
    fn no_quota_is_blocked() {
        let now = Utc::now();
        let grants = vec![grant(50, "积分", -1)];
        assert_eq!(
            verdict(&idea(None), &grants, now),
            Readiness::Blocked {
                reason: BlockReason::NoQuota,
                short_by: 0
            }
        );
    }

    #[test]
    fn estimate_ready_when_same_unit_enough() {
        let now = Utc::now();
        let grants = vec![grant(1_000_000, "token", 3)];
        assert!(verdict(&idea(Some((80_000, "token"))), &grants, now).is_ready());
    }

    #[test]
    fn estimate_short_when_same_unit_insufficient() {
        let now = Utc::now();
        let grants = vec![grant(50_000, "token", 3)];
        assert_eq!(
            verdict(&idea(Some((80_000, "token"))), &grants, now),
            Readiness::Blocked {
                reason: BlockReason::Short,
                short_by: 30_000
            }
        );
    }

    #[test]
    fn estimate_unconfirmed_when_only_other_units() {
        let now = Utc::now();
        let grants = vec![grant(2_000, "积分", 3)];
        assert_eq!(
            verdict(&idea(Some((80_000, "token"))), &grants, now),
            Readiness::Unconfirmed {
                estimate_unit: "token".into()
            }
        );
    }

    #[test]
    fn estimate_ignores_other_units_when_same_unit_exists() {
        let now = Utc::now();
        let grants = vec![grant(50_000, "token", 3), grant(9_999, "积分", 3)];
        assert!(matches!(
            verdict(&idea(Some((60_000, "token"))), &grants, now),
            Readiness::Blocked {
                reason: BlockReason::Short,
                ..
            }
        ));
    }
}
