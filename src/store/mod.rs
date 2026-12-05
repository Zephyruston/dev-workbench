use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::io::Write;
use std::path::PathBuf;

use chrono::Utc;
use serde::{Deserialize, Serialize};

use crate::domain::{Grant, Idea, Offer, Origin};

pub mod seed;

pub const SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct NotifyState {
    #[serde(default)]
    pub quota_available: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Focus {
    pub idea_id: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct State {
    #[serde(default = "default_schema")]
    pub schema_version: u32,
    /// User-added offers only; seed offers live in assets/seed.json.
    #[serde(default)]
    pub offers: Vec<Offer>,
    /// Offers from the latest hvoyai sync. Empty means fall back to the bundled seed.
    #[serde(default)]
    pub fetched_offers: Vec<Offer>,
    #[serde(default)]
    pub feed_fetched_at: Option<String>,
    #[serde(default)]
    pub feed_migrated: bool,
    #[serde(default)]
    pub offer_overrides: BTreeMap<String, Offer>,
    #[serde(default)]
    pub removed_offers: BTreeSet<String>,
    #[serde(default)]
    pub grants: Vec<Grant>,
    #[serde(default)]
    pub ideas: Vec<Idea>,
    #[serde(default)]
    pub focus: Option<Focus>,
    #[serde(default)]
    pub notify: NotifyState,
}

fn default_schema() -> u32 {
    SCHEMA_VERSION
}

impl Default for State {
    fn default() -> Self {
        Self {
            schema_version: SCHEMA_VERSION,
            offers: Vec::new(),
            fetched_offers: Vec::new(),
            feed_fetched_at: None,
            feed_migrated: false,
            offer_overrides: BTreeMap::new(),
            removed_offers: BTreeSet::new(),
            grants: Vec::new(),
            ideas: Vec::new(),
            focus: None,
            notify: NotifyState::default(),
        }
    }
}

pub struct Store {
    pub state: State,
    pub path: Option<PathBuf>,
    pub warning: Option<String>,
}

impl Store {
    pub fn data_dir() -> PathBuf {
        if let Ok(dir) = std::env::var("DEV_WORKBENCH_DATA") {
            return PathBuf::from(dir);
        }
        dirs::data_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("dev-workbench")
    }

    pub fn workflow_path() -> PathBuf {
        Self::data_dir().join("workflow.toml")
    }

    pub fn load_default() -> Self {
        Self::load(Some(Self::data_dir().join("state.json")))
    }

    pub fn load(path: Option<PathBuf>) -> Self {
        let Some(path) = path else {
            return Self {
                state: State::default(),
                path: None,
                warning: None,
            };
        };

        match fs::read(&path) {
            Ok(bytes) => match serde_json::from_slice::<State>(&bytes) {
                Ok(state) => {
                    let mut warning = None;
                    if state.schema_version > SCHEMA_VERSION {
                        warning = Some(format!(
                            "状态文件版本 {} 高于程序支持的 {}，已按当前版本读取",
                            state.schema_version, SCHEMA_VERSION
                        ));
                    }
                    Self {
                        state,
                        path: Some(path),
                        warning,
                    }
                }
                Err(err) => {
                    let backup = path.with_file_name(format!(
                        "state.json.bak.{}",
                        Utc::now().format("%Y%m%d%H%M%S")
                    ));
                    let _ = fs::rename(&path, &backup);
                    Self {
                        state: State::default(),
                        path: Some(path),
                        warning: Some(format!(
                            "状态文件损坏（{err}），已备份到 {}，本次以种子启动",
                            backup.display()
                        )),
                    }
                }
            },
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Self {
                state: State::default(),
                path: Some(path),
                warning: None,
            },
            Err(err) => Self {
                state: State::default(),
                path: Some(path),
                warning: Some(format!("读取状态文件失败: {err}")),
            },
        }
    }

    pub fn save(&self) -> Result<(), String> {
        let Some(path) = &self.path else {
            return Ok(());
        };
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| format!("创建数据目录失败: {e}"))?;
        }
        let tmp = path.with_extension("json.tmp");
        let data =
            serde_json::to_vec_pretty(&self.state).map_err(|e| format!("序列化状态失败: {e}"))?;
        {
            let mut file = fs::File::create(&tmp).map_err(|e| format!("写入临时文件失败: {e}"))?;
            file.write_all(&data)
                .map_err(|e| format!("写入临时文件失败: {e}"))?;
            file.sync_all()
                .map_err(|e| format!("同步临时文件失败: {e}"))?;
        }
        fs::rename(&tmp, path).map_err(|e| {
            let _ = fs::remove_file(&tmp);
            format!("替换状态文件失败: {e}")
        })
    }

    pub fn effective_offers(&self, seed: &[Offer]) -> Vec<Offer> {
        let base: &[Offer] = if self.state.fetched_offers.is_empty() {
            seed
        } else {
            &self.state.fetched_offers
        };
        let mut out = Vec::with_capacity(base.len() + self.state.offers.len());
        for offer in base {
            if self.state.removed_offers.contains(&offer.id) {
                continue;
            }
            out.push(
                self.state
                    .offer_overrides
                    .get(&offer.id)
                    .cloned()
                    .unwrap_or_else(|| offer.clone()),
            );
        }
        for offer in &self.state.offers {
            if !self.state.removed_offers.contains(&offer.id) {
                out.push(offer.clone());
            }
        }
        out
    }

    pub fn upsert_offer(&mut self, offer: Offer) {
        if matches!(offer.origin, Origin::Seed | Origin::Feed) {
            self.state.offer_overrides.insert(offer.id.clone(), offer);
        } else if let Some(existing) = self
            .state
            .offers
            .iter_mut()
            .find(|item| item.id == offer.id)
        {
            *existing = offer;
        } else {
            self.state.offers.push(offer);
        }
    }

    pub fn remove_offer(&mut self, id: &str) {
        self.state.offers.retain(|offer| offer.id != id);
        self.state.offer_overrides.remove(id);
        self.state.removed_offers.insert(id.to_string());
    }

    pub fn remove_last_grant_for(&mut self, offer_id: &str) -> Option<Grant> {
        let index = self
            .state
            .grants
            .iter()
            .rposition(|grant| grant.offer_id == offer_id)?;
        Some(self.state.grants.remove(index))
    }

    pub fn add_grant(&mut self, grant: Grant) {
        self.state.grants.push(grant);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{ClaimKind, ExpiryRule, Origin, Window};
    use chrono::{Duration, TimeZone};

    fn sample_offer(id: &str, origin: Origin) -> Offer {
        Offer {
            id: id.to_string(),
            provider: "P".into(),
            name: "N".into(),
            amount: 100,
            unit: "积分".into(),
            claim_kind: ClaimKind::CheckIn,
            window: Window::DailyAt { hour: 0, minute: 0 },
            expiry_rule: ExpiryRule::RelativeDays { days: 7 },
            campaign_end: None,
            link: None,
            source_date: None,
            notes: None,
            shared_group: None,
            category: None,
            origin,
        }
    }

    fn sample_grant(offer: &Offer) -> Grant {
        let now = Utc.with_ymd_and_hms(2026, 12, 2, 0, 0, 0).unwrap();
        Grant::from_offer("g1".into(), offer, now, now)
    }

    #[test]
    fn round_trip_preserves_state() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.json");
        let mut store = Store::load(Some(path.clone()));
        let offer = sample_offer("manual-1", Origin::Manual);
        let grant = sample_grant(&offer);
        let mut idea = Idea::new(
            "i1".into(),
            "做一个账本".into(),
            Utc.with_ymd_and_hms(2026, 12, 2, 0, 0, 0).unwrap(),
        );
        idea.link = Some("add-ledger".into());
        store.upsert_offer(offer.clone());
        store.add_grant(grant);
        store.state.ideas.push(idea);
        store.save().unwrap();

        let loaded = Store::load(Some(path));
        assert_eq!(loaded.state.schema_version, 1);
        assert_eq!(loaded.state.offers.len(), 1);
        assert_eq!(loaded.state.grants.len(), 1);
        assert_eq!(loaded.state.ideas.len(), 1);
        assert_eq!(loaded.state.ideas[0].link.as_deref(), Some("add-ledger"));
        assert!(loaded.warning.is_none());
    }

    #[test]
    fn corrupt_file_is_backed_up_and_reset() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("state.json");
        fs::write(&path, b"not json").unwrap();
        let store = Store::load(Some(path.clone()));
        assert!(store.warning.is_some());
        assert!(store.state.grants.is_empty());
        assert!(!path.exists());
        let backups: Vec<_> = fs::read_dir(dir.path())
            .unwrap()
            .filter_map(|e| e.ok())
            .filter(|e| e.file_name().to_string_lossy().contains("state.json.bak."))
            .collect();
        assert_eq!(backups.len(), 1);
    }

    #[test]
    fn effective_offers_merge_seed_overrides_and_manual() {
        let mut store = Store::load(None);
        let seed = vec![sample_offer("seed-1", Origin::Seed)];
        let mut overridden = sample_offer("seed-1", Origin::Seed);
        overridden.name = "改过的名字".into();
        store.upsert_offer(overridden);
        store.upsert_offer(sample_offer("manual-1", Origin::Manual));

        let offers = store.effective_offers(&seed);
        assert_eq!(offers.len(), 2);
        assert_eq!(offers[0].name, "改过的名字");
        assert_eq!(offers[1].origin, Origin::Manual);
    }

    #[test]
    fn fetched_offers_replace_seed_until_empty() {
        let mut store = Store::load(None);
        let seed = vec![sample_offer("seed-1", Origin::Seed)];
        let mut fetched = sample_offer("feed-1", Origin::Feed);
        fetched.name = "资讯条目".into();
        store.state.fetched_offers.push(fetched);
        store
            .state
            .fetched_offers
            .push(sample_offer("feed-2", Origin::Feed));

        let offers = store.effective_offers(&seed);
        assert_eq!(offers.len(), 2);
        assert_eq!(offers[0].name, "资讯条目");

        store.state.fetched_offers.clear();
        let offers = store.effective_offers(&seed);
        assert_eq!(offers.len(), 1);
        assert_eq!(offers[0].id, "seed-1");
    }

    #[test]
    fn editing_feed_offer_overrides_instead_of_duplicating() {
        let mut store = Store::load(None);
        let seed: Vec<Offer> = Vec::new();
        let mut fetched = sample_offer("feed-1", Origin::Feed);
        fetched.name = "原名称".into();
        store.state.fetched_offers.push(fetched.clone());
        fetched.name = "改过的名称".into();
        store.upsert_offer(fetched);

        let offers = store.effective_offers(&seed);
        assert_eq!(offers.len(), 1);
        assert_eq!(offers[0].name, "改过的名称");
        assert!(store.state.offers.is_empty());
    }

    #[test]
    fn removed_seed_offer_stays_removed() {
        let mut store = Store::load(None);
        let seed = vec![sample_offer("seed-1", Origin::Seed)];
        store.remove_offer("seed-1");
        assert!(store.effective_offers(&seed).is_empty());
    }

    #[test]
    fn removing_offer_keeps_grants() {
        let mut store = Store::load(None);
        let offer = sample_offer("manual-1", Origin::Manual);
        store.upsert_offer(offer.clone());
        store.add_grant(sample_grant(&offer));
        store.remove_offer("manual-1");
        assert_eq!(store.state.grants.len(), 1);
        assert!(store.state.offers.is_empty());
    }

    #[test]
    fn remove_last_grant_is_last_in_first_out() {
        let mut store = Store::load(None);
        let offer = sample_offer("o", Origin::Manual);
        store.add_grant(sample_grant(&offer));
        let mut second = sample_grant(&offer);
        second.id = "g2".into();
        second.claimed_at += Duration::hours(1);
        store.add_grant(second);
        let removed = store.remove_last_grant_for("o").unwrap();
        assert_eq!(removed.id, "g2");
        assert_eq!(store.state.grants.len(), 1);
    }
}
