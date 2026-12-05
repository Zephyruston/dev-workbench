use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

use super::units::{Amount, Unit};

pub const STAGE_STOCKTAKE: &str = "stocktake";
pub const STAGE_CAPTURE: &str = "capture";
pub const STAGE_TRIAGE: &str = "triage";
pub const STAGE_PLAN: &str = "plan";
pub const STAGE_EXECUTE: &str = "execute";
pub const STAGE_VERIFY: &str = "verify";
pub const STAGE_ARCHIVE: &str = "archive";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Estimate {
    pub amount: Amount,
    pub unit: Unit,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Idea {
    pub id: String,
    pub title: String,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub estimate: Option<Estimate>,
    #[serde(default = "default_stage")]
    pub stage: String,
    #[serde(default)]
    pub link: Option<String>,
    #[serde(default)]
    pub shelved: bool,
    pub created_at: DateTime<Utc>,
    pub updated_at: DateTime<Utc>,
}

fn default_stage() -> String {
    STAGE_CAPTURE.to_string()
}

impl Idea {
    pub fn new(id: String, title: String, now: DateTime<Utc>) -> Self {
        Self {
            id,
            title,
            note: None,
            estimate: None,
            stage: STAGE_CAPTURE.to_string(),
            link: None,
            shelved: false,
            created_at: now,
            updated_at: now,
        }
    }

    pub fn is_waiting(&self) -> bool {
        !self.shelved && (self.stage == STAGE_CAPTURE || self.stage == STAGE_TRIAGE)
    }

    pub fn estimate_label(&self) -> String {
        match &self.estimate {
            Some(e) => format!(
                "{} {}",
                crate::domain::units::format_amount(e.amount),
                e.unit
            ),
            None => "未预估".to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_idea_waits_in_capture() {
        let now = Utc::now();
        let idea = Idea::new("i1".into(), "做一个账本".into(), now);
        assert!(idea.is_waiting());
        assert_eq!(idea.stage, STAGE_CAPTURE);
        assert!(idea.estimate.is_none());
    }

    #[test]
    fn shelved_idea_is_not_waiting() {
        let now = Utc::now();
        let mut idea = Idea::new("i1".into(), "x".into(), now);
        idea.shelved = true;
        assert!(!idea.is_waiting());
    }

    #[test]
    fn later_stage_is_not_waiting() {
        let now = Utc::now();
        let mut idea = Idea::new("i1".into(), "x".into(), now);
        idea.stage = STAGE_PLAN.to_string();
        assert!(!idea.is_waiting());
    }
}
