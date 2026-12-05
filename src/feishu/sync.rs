use std::collections::{BTreeMap, BTreeSet};

use chrono::{DateTime, Utc};
use serde_json::{Map, Value};

use crate::domain::Idea;
use crate::domain::workflow::WorkflowStage;
use crate::store::{FeishuState, PendingOp};

use super::mapping::{Fields, RemoteRecord, record_local_id, stage_label, to_remote_fields};

#[derive(Debug, Clone)]
pub struct CreateAction {
    pub idea_id: String,
    pub fields: Map<String, Value>,
    pub version: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct UpdateAction {
    pub idea_id: String,
    pub record_id: String,
    pub fields: Map<String, Value>,
    pub version: DateTime<Utc>,
}

#[derive(Debug, Clone)]
pub struct DeleteAction {
    pub idea_id: String,
    pub record_id: String,
}

#[derive(Debug, Clone, Default)]
pub struct Actions {
    pub creates: Vec<CreateAction>,
    pub updates: Vec<UpdateAction>,
    pub deletes: Vec<DeleteAction>,
}

impl Actions {
    pub fn is_empty(&self) -> bool {
        self.creates.is_empty() && self.updates.is_empty() && self.deletes.is_empty()
    }
}

#[derive(Debug, Clone, Default)]
pub struct Plan {
    pub actions: Actions,
    /// 远端较新、本地没有待上传操作，直接用远端覆盖本地。
    pub remote_updates: Vec<(String, RemoteRecord)>,
    /// 远端独有，需要新建本地灵感。
    pub imports: Vec<RemoteRecord>,
    /// 远端已删除且本地无待上传，需要移除本地灵感。
    pub local_removals: Vec<String>,
    /// 通过“本机编号”认领的创建（上次响应丢失）。
    pub linked: Vec<(String, String, i64)>,
    pub conflicts: usize,
}

pub fn plan(
    ideas: &[Idea],
    remote: &[RemoteRecord],
    state: &FeishuState,
    fields: &Fields,
    workflow: &[WorkflowStage],
) -> Plan {
    let mut out = Plan::default();
    let mut remote_by_id: BTreeMap<&str, &RemoteRecord> = BTreeMap::new();
    let mut remote_by_local: BTreeMap<String, &RemoteRecord> = BTreeMap::new();
    for record in remote {
        remote_by_id.insert(record.record_id.as_str(), record);
        if let Some(local_id) = record_local_id(record, fields) {
            remote_by_local.insert(local_id, record);
        }
    }
    let mut claimed: BTreeSet<String> = BTreeSet::new();

    for idea in ideas {
        let meta = state.records.get(&idea.id);
        let found = meta
            .and_then(|meta| meta.record_id.as_deref())
            .and_then(|record_id| remote_by_id.get(record_id).copied())
            .or_else(|| remote_by_local.get(&idea.id).copied());
        let pending = meta.and_then(|meta| meta.pending);
        match pending {
            Some(PendingOp::Create) => {
                if let Some(record) = found {
                    claimed.insert(record.record_id.clone());
                    out.linked.push((
                        idea.id.clone(),
                        record.record_id.clone(),
                        record.last_modified_ms,
                    ));
                } else {
                    out.actions.creates.push(CreateAction {
                        idea_id: idea.id.clone(),
                        fields: to_remote_fields(idea, &stage_label(workflow, &idea.stage), fields),
                        version: idea.updated_at,
                    });
                }
            }
            Some(PendingOp::Update) => {
                if let Some(record) = found {
                    claimed.insert(record.record_id.clone());
                    if record.last_modified_ms > meta.map(|meta| meta.last_modified_ms).unwrap_or(0)
                    {
                        out.conflicts += 1;
                    }
                    out.actions.updates.push(UpdateAction {
                        idea_id: idea.id.clone(),
                        record_id: record.record_id.clone(),
                        fields: to_remote_fields(idea, &stage_label(workflow, &idea.stage), fields),
                        version: idea.updated_at,
                    });
                } else {
                    out.actions.creates.push(CreateAction {
                        idea_id: idea.id.clone(),
                        fields: to_remote_fields(idea, &stage_label(workflow, &idea.stage), fields),
                        version: idea.updated_at,
                    });
                }
            }
            None => {
                if let Some(record) = found {
                    claimed.insert(record.record_id.clone());
                    let baseline = meta.map(|meta| meta.last_modified_ms).unwrap_or(0);
                    if record.last_modified_ms > baseline {
                        out.remote_updates.push((idea.id.clone(), record.clone()));
                    }
                } else if meta.and_then(|meta| meta.record_id.as_ref()).is_some() {
                    out.local_removals.push(idea.id.clone());
                }
            }
        }
    }

    for pending in &state.pending_deletes {
        claimed.insert(pending.record_id.clone());
        out.actions.deletes.push(DeleteAction {
            idea_id: pending.idea_id.clone(),
            record_id: pending.record_id.clone(),
        });
    }

    for record in remote {
        if !claimed.contains(&record.record_id) {
            out.imports.push(record.clone());
        }
    }

    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::Estimate;
    use crate::domain::idea::STAGE_CAPTURE;
    use crate::domain::workflow::default_stages;
    use crate::feishu::mapping::{
        FieldDef, LOGICAL_FIELDS, default_field_type, default_name, resolve_fields,
        to_remote_fields,
    };
    use crate::store::RemoteRef;
    use chrono::TimeZone;

    fn fields() -> Fields {
        let defs: Vec<FieldDef> = LOGICAL_FIELDS
            .iter()
            .enumerate()
            .map(|(index, key)| FieldDef {
                id: format!("fld-{index}"),
                name: default_name(key).to_string(),
                is_primary: *key == crate::feishu::mapping::K_TITLE,
            })
            .collect();
        let ids = defs
            .iter()
            .zip(LOGICAL_FIELDS)
            .map(|(def, key)| (key.to_string(), def.id.clone()))
            .collect();
        resolve_fields(&defs, &ids).unwrap()
    }

    fn idea(id: &str) -> Idea {
        let now = Utc
            .timestamp_millis_opt(1_700_000_000_000)
            .single()
            .unwrap();
        Idea {
            id: id.into(),
            title: "做一个账本".into(),
            note: None,
            estimate: Some(Estimate {
                amount: 100,
                unit: "token".into(),
            }),
            stage: STAGE_CAPTURE.into(),
            link: None,
            shelved: false,
            stage_unconfirmed: false,
            created_at: now,
            updated_at: now,
        }
    }

    fn remote_for(idea: &Idea, record_id: &str, modified: i64) -> RemoteRecord {
        RemoteRecord {
            record_id: record_id.into(),
            fields: to_remote_fields(
                idea,
                &stage_label(&default_stages(), &idea.stage),
                &fields(),
            ),
            created_time_ms: Some(1_700_000_000_000),
            last_modified_ms: modified,
        }
    }

    #[test]
    fn imports_remote_only_records() {
        let remote = vec![remote_for(&idea("i1"), "rec-1", 10)];
        let plan = plan(
            &[],
            &remote,
            &FeishuState::default(),
            &fields(),
            &default_stages(),
        );
        assert_eq!(plan.imports.len(), 1);
        assert!(plan.actions.is_empty());
    }

    #[test]
    fn applies_newer_remote_without_pending() {
        let idea = idea("i1");
        let remote = vec![remote_for(&idea, "rec-1", 20)];
        let mut state = FeishuState::default();
        state.records.insert(
            "i1".into(),
            RemoteRef {
                record_id: Some("rec-1".into()),
                last_modified_ms: 10,
                pending: None,
                pushed_updated_at: None,
            },
        );
        let plan = plan(
            std::slice::from_ref(&idea),
            &remote,
            &state,
            &fields(),
            &default_stages(),
        );
        assert_eq!(plan.remote_updates.len(), 1);
        assert!(plan.actions.is_empty());
        assert_eq!(plan.conflicts, 0);
    }

    #[test]
    fn pending_update_wins_and_counts_conflict() {
        let idea = idea("i1");
        let remote = vec![remote_for(&idea, "rec-1", 20)];
        let mut state = FeishuState::default();
        state.records.insert(
            "i1".into(),
            RemoteRef {
                record_id: Some("rec-1".into()),
                last_modified_ms: 10,
                pending: Some(PendingOp::Update),
                pushed_updated_at: None,
            },
        );
        let plan = plan(
            std::slice::from_ref(&idea),
            &remote,
            &state,
            &fields(),
            &default_stages(),
        );
        assert_eq!(plan.actions.updates.len(), 1);
        assert_eq!(plan.remote_updates.len(), 0);
        assert_eq!(plan.conflicts, 1);
    }

    #[test]
    fn create_retry_claims_record_by_local_id() {
        let idea = idea("i1");
        let remote = vec![remote_for(&idea, "rec-1", 10)];
        let mut state = FeishuState::default();
        state.records.insert(
            "i1".into(),
            RemoteRef {
                record_id: None,
                last_modified_ms: 0,
                pending: Some(PendingOp::Create),
                pushed_updated_at: None,
            },
        );
        let plan = plan(
            std::slice::from_ref(&idea),
            &remote,
            &state,
            &fields(),
            &default_stages(),
        );
        assert!(plan.actions.is_empty());
        assert_eq!(plan.linked.len(), 1);
        assert!(plan.imports.is_empty());
    }

    #[test]
    fn delete_branches() {
        let idea = idea("i1");
        let fields = fields();
        let workflow = default_stages();

        let mut state = FeishuState::default();
        state.records.insert(
            "i1".into(),
            RemoteRef {
                record_id: Some("rec-1".into()),
                last_modified_ms: 10,
                pending: None,
                pushed_updated_at: None,
            },
        );
        assert!(state.queue_delete("i1"));
        let result = plan(std::slice::from_ref(&idea), &[], &state, &fields, &workflow);
        assert_eq!(result.actions.deletes.len(), 1);
        assert!(result.local_removals.is_empty());

        let mut state = FeishuState::default();
        state.records.insert(
            "i1".into(),
            RemoteRef {
                record_id: Some("rec-1".into()),
                last_modified_ms: 10,
                pending: None,
                pushed_updated_at: None,
            },
        );
        let result = plan(std::slice::from_ref(&idea), &[], &state, &fields, &workflow);
        assert_eq!(result.local_removals, vec!["i1".to_string()]);

        let mut state = FeishuState::default();
        state.records.insert(
            "i1".into(),
            RemoteRef {
                record_id: Some("rec-1".into()),
                last_modified_ms: 10,
                pending: Some(PendingOp::Update),
                pushed_updated_at: None,
            },
        );
        let result = plan(std::slice::from_ref(&idea), &[], &state, &fields, &workflow);
        assert_eq!(result.actions.creates.len(), 1);
    }

    #[test]
    fn default_field_types_are_stable() {
        assert_eq!(default_field_type(crate::feishu::mapping::K_AMOUNT), 2);
        assert_eq!(default_field_type(crate::feishu::mapping::K_SHELVED), 7);
        assert_eq!(default_field_type(crate::feishu::mapping::K_CREATED_AT), 5);
    }
}
