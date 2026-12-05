use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::offer::Offer;
use super::units::{Amount, Balance, Unit, add};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Grant {
    pub id: String,
    pub offer_id: String,
    pub offer_name: String,
    pub amount: Amount,
    pub unit: Unit,
    pub claimed_at: DateTime<Utc>,
    pub expires_at: DateTime<Utc>,
    #[serde(default)]
    pub used: Amount,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub manual: bool,
    #[serde(default)]
    pub cycle_start: Option<DateTime<Utc>>,
}

impl Grant {
    pub fn from_offer(
        id: String,
        offer: &Offer,
        now: DateTime<Utc>,
        cycle_start: DateTime<Utc>,
    ) -> Self {
        Self {
            id,
            offer_id: offer.id.clone(),
            offer_name: offer.name.clone(),
            amount: offer.amount,
            unit: offer.unit.clone(),
            claimed_at: now,
            expires_at: offer.compute_expiry(now, cycle_start),
            used: 0,
            note: offer.notes.clone(),
            manual: offer.origin == super::offer::Origin::Manual,
            cycle_start: Some(cycle_start),
        }
    }

    pub fn remaining(&self) -> Amount {
        (self.amount - self.used).max(0)
    }

    pub fn is_expired(&self, now: DateTime<Utc>) -> bool {
        self.expires_at <= now
    }

    pub fn is_valid(&self, now: DateTime<Utc>) -> bool {
        self.remaining() > 0 && !self.is_expired(now)
    }
}

pub fn valid(grants: &[Grant], now: DateTime<Utc>) -> impl Iterator<Item = &Grant> {
    grants.iter().filter(move |g| g.is_valid(now))
}

pub fn balances(grants: &[Grant], now: DateTime<Utc>) -> Balance {
    let mut balance = Balance::new();
    for g in valid(grants, now) {
        add(&mut balance, &g.unit, g.remaining());
    }
    balance
}

pub fn sum_for_unit(grants: &[Grant], unit: &str, now: DateTime<Utc>) -> Amount {
    valid(grants, now)
        .filter(|g| g.unit == unit)
        .map(|g| g.remaining())
        .sum()
}

pub fn expiring(grants: &[Grant], now: DateTime<Utc>, limit: usize) -> Vec<&Grant> {
    let mut items: Vec<&Grant> = valid(grants, now).collect();
    items.sort_by_key(|g| g.expires_at);
    items.truncate(limit);
    items
}

pub fn total_remaining(grants: &[Grant], now: DateTime<Utc>) -> Amount {
    valid(grants, now).map(|g| g.remaining()).sum()
}

#[cfg(test)]
mod tests {
    use super::*;
    use chrono::Duration;

    fn grant(amount: i64, used: i64, expires_in_days: i64) -> Grant {
        let now = Utc::now();
        Grant {
            id: format!("g-{amount}-{used}"),
            offer_id: "o".into(),
            offer_name: "O".into(),
            amount,
            unit: "token".into(),
            claimed_at: now,
            expires_at: now + Duration::days(expires_in_days),
            used,
            note: None,
            manual: false,
            cycle_start: None,
        }
    }

    #[test]
    fn remaining_and_validity() {
        let now = Utc::now();
        let g = grant(1000, 400, 3);
        assert_eq!(g.remaining(), 600);
        assert!(g.is_valid(now));

        let exhausted = grant(100, 100, 3);
        assert!(!exhausted.is_valid(now));

        let expired = grant(100, 0, -1);
        assert!(expired.is_expired(now));
        assert!(!expired.is_valid(now));
    }

    #[test]
    fn balances_skip_expired_and_exhausted() {
        let now = Utc::now();
        let grants = vec![
            grant(100, 0, 2),
            grant(200, 50, 5),
            grant(300, 300, 5),
            grant(400, 0, -2),
        ];
        assert_eq!(balances(&grants, now).get("token"), Some(&250));
        assert_eq!(sum_for_unit(&grants, "token", now), 250);
    }

    #[test]
    fn expiring_is_sorted_and_limited() {
        let now = Utc::now();
        let grants = vec![grant(10, 0, 9), grant(10, 0, 1), grant(10, 0, 5)];
        let items = expiring(&grants, now, 2);
        assert_eq!(items.len(), 2);
        assert!(items[0].expires_at < items[1].expires_at);
    }
}
