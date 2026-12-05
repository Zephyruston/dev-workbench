use std::collections::BTreeMap;

use chrono::{DateTime, TimeZone, Utc};
use serde_json::{Map, Value};

use crate::domain::idea::STAGE_CAPTURE;
use crate::domain::workflow::WorkflowStage;
use crate::domain::{Estimate, Idea};

pub const K_TITLE: &str = "title";
pub const K_NOTE: &str = "note";
pub const K_AMOUNT: &str = "amount";
pub const K_UNIT: &str = "unit";
pub const K_STAGE: &str = "stage";
pub const K_SHELVED: &str = "shelved";
pub const K_LINK: &str = "link";
pub const K_CREATED_AT: &str = "created_at";
pub const K_LOCAL_ID: &str = "local_id";

pub const LOGICAL_FIELDS: [&str; 9] = [
    K_TITLE,
    K_NOTE,
    K_AMOUNT,
    K_UNIT,
    K_STAGE,
    K_SHELVED,
    K_LINK,
    K_CREATED_AT,
    K_LOCAL_ID,
];

pub fn default_name(key: &str) -> &'static str {
    match key {
        K_TITLE => "标题",
        K_NOTE => "内容",
        K_AMOUNT => "预估数量",
        K_UNIT => "预估单位",
        K_STAGE => "阶段",
        K_SHELVED => "搁置",
        K_LINK => "关联变更",
        K_CREATED_AT => "创建时间",
        K_LOCAL_ID => "本机编号",
        _ => "",
    }
}

pub fn default_field_type(key: &str) -> i32 {
    match key {
        K_AMOUNT => 2,
        K_SHELVED => 7,
        K_CREATED_AT => 5,
        _ => 1,
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FieldDef {
    pub id: String,
    pub name: String,
    pub is_primary: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Fields {
    names: BTreeMap<String, String>,
}

impl Fields {
    pub fn from_names(names: BTreeMap<String, String>) -> Self {
        Self { names }
    }

    pub fn name(&self, key: &str) -> Result<&str, String> {
        self.names
            .get(key)
            .map(String::as_str)
            .ok_or_else(|| format!("缺少字段 {}", default_name(key)))
    }

    pub fn keys(&self) -> impl Iterator<Item = (&str, &str)> {
        self.names.iter().map(|(k, v)| (k.as_str(), v.as_str()))
    }
}

/// 按本地保存的 field_id 找到当前列名；没有 id 时按默认列名识别。
pub fn resolve_fields(defs: &[FieldDef], ids: &BTreeMap<String, String>) -> Result<Fields, String> {
    let mut names = BTreeMap::new();
    for key in LOGICAL_FIELDS {
        let def = if let Some(id) = ids.get(key).filter(|id| !id.is_empty()) {
            defs.iter().find(|def| &def.id == id).ok_or_else(|| {
                format!(
                    "字段「{}」已被删除，请恢复或清空字段配置",
                    default_name(key)
                )
            })?
        } else {
            defs.iter()
                .find(|def| def.name == default_name(key))
                .ok_or_else(|| format!("缺少字段「{}」", default_name(key)))?
        };
        names.insert(key.to_string(), def.name.clone());
    }
    let mut seen = BTreeMap::new();
    for (key, name) in &names {
        if let Some(other) = seen.insert(name.clone(), key.clone()) {
            return Err(format!(
                "字段重名「{name}」：{} 与 {} 指向同一列",
                default_name(&other),
                default_name(key)
            ));
        }
    }
    Ok(Fields { names })
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct RemoteRecord {
    pub record_id: String,
    pub fields: Map<String, Value>,
    pub created_time_ms: Option<i64>,
    pub last_modified_ms: i64,
}

pub fn to_remote_fields(idea: &Idea, stage_label: &str, fields: &Fields) -> Map<String, Value> {
    let mut out = Map::new();
    out.insert(
        fields.name(K_TITLE).expect("resolved field").to_string(),
        Value::String(idea.title.clone()),
    );
    out.insert(
        fields.name(K_NOTE).expect("resolved field").to_string(),
        idea.note.clone().map(Value::String).unwrap_or(Value::Null),
    );
    let (amount, unit) = match &idea.estimate {
        Some(estimate) => (
            Value::Number(estimate.amount.into()),
            Value::String(estimate.unit.clone()),
        ),
        None => (Value::Null, Value::Null),
    };
    out.insert(
        fields.name(K_AMOUNT).expect("resolved field").to_string(),
        amount,
    );
    out.insert(
        fields.name(K_UNIT).expect("resolved field").to_string(),
        unit,
    );
    out.insert(
        fields.name(K_STAGE).expect("resolved field").to_string(),
        Value::String(stage_label.to_string()),
    );
    out.insert(
        fields.name(K_SHELVED).expect("resolved field").to_string(),
        Value::Bool(idea.shelved),
    );
    out.insert(
        fields.name(K_LINK).expect("resolved field").to_string(),
        idea.link.clone().map(Value::String).unwrap_or(Value::Null),
    );
    out.insert(
        fields
            .name(K_CREATED_AT)
            .expect("resolved field")
            .to_string(),
        Value::Number(idea.created_at.timestamp_millis().into()),
    );
    out.insert(
        fields.name(K_LOCAL_ID).expect("resolved field").to_string(),
        Value::String(idea.id.clone()),
    );
    out
}

pub fn from_remote(
    record: &RemoteRecord,
    fields: &Fields,
    workflow: &[WorkflowStage],
    now: DateTime<Utc>,
) -> Idea {
    let mut note = text_field(record, fields, K_NOTE).filter(|text| !text.is_empty());
    let mut title = text_field(record, fields, K_TITLE).unwrap_or_default();
    if title.trim().is_empty()
        && let Some(text) = note.take()
    {
        let mut lines = text.lines();
        title = lines.next().unwrap_or("").trim().to_string();
        let rest = lines.collect::<Vec<_>>().join("\n");
        note = (!rest.trim().is_empty()).then_some(rest);
    }
    let amount = number_field(record, fields, K_AMOUNT);
    let unit = text_field(record, fields, K_UNIT).unwrap_or_default();
    let estimate = match amount {
        Some(amount) if amount > 0 && !unit.trim().is_empty() => Some(Estimate {
            amount,
            unit: unit.trim().to_string(),
        }),
        _ => None,
    };
    let raw_stage = text_field(record, fields, K_STAGE).unwrap_or_default();
    let (stage, stage_unconfirmed) = map_stage(&raw_stage, workflow);
    let created_at = number_field(record, fields, K_CREATED_AT)
        .and_then(ms_to_datetime)
        .or_else(|| record.created_time_ms.and_then(ms_to_datetime))
        .unwrap_or(now);
    let updated_at = if record.last_modified_ms > 0 {
        ms_to_datetime(record.last_modified_ms).unwrap_or(created_at)
    } else {
        created_at
    };
    let local_id = text_field(record, fields, K_LOCAL_ID).unwrap_or_default();
    let id = if local_id.trim().is_empty() {
        format!("fs-{}", record.record_id)
    } else {
        local_id
    };
    Idea {
        id,
        title,
        note,
        estimate,
        stage,
        link: text_field(record, fields, K_LINK).filter(|value| !value.is_empty()),
        shelved: bool_field(record, fields, K_SHELVED),
        stage_unconfirmed,
        created_at,
        updated_at,
    }
}

pub fn record_local_id(record: &RemoteRecord, fields: &Fields) -> Option<String> {
    text_field(record, fields, K_LOCAL_ID).filter(|id| !id.trim().is_empty())
}

pub fn stage_label(workflow: &[WorkflowStage], id: &str) -> String {
    workflow
        .iter()
        .find(|stage| stage.id == id)
        .map(|stage| stage.name.clone())
        .unwrap_or_else(|| id.to_string())
}

pub fn map_stage(raw: &str, workflow: &[WorkflowStage]) -> (String, bool) {
    let raw = raw.trim();
    if raw.is_empty() {
        return (STAGE_CAPTURE.to_string(), false);
    }
    if let Some(stage) = workflow.iter().find(|stage| stage.name == raw) {
        return (stage.id.clone(), false);
    }
    if workflow.iter().any(|stage| stage.id == raw) {
        return (raw.to_string(), false);
    }
    (STAGE_CAPTURE.to_string(), true)
}

fn text_field(record: &RemoteRecord, fields: &Fields, key: &str) -> Option<String> {
    let name = fields.name(key).ok()?;
    let value = record.fields.get(name)?;
    match value {
        Value::String(text) => Some(text.clone()),
        Value::Array(items) => {
            let mut out = String::new();
            for item in items {
                match item {
                    Value::String(text) => out.push_str(text),
                    Value::Object(object) => {
                        if let Some(Value::String(text)) = object.get("text") {
                            out.push_str(text);
                        }
                    }
                    _ => {}
                }
            }
            Some(out)
        }
        Value::Null => None,
        other => Some(other.to_string()),
    }
}

fn number_field(record: &RemoteRecord, fields: &Fields, key: &str) -> Option<i64> {
    let name = fields.name(key).ok()?;
    match record.fields.get(name)? {
        Value::Number(number) => number
            .as_i64()
            .or_else(|| number.as_f64().map(|v| v as i64)),
        Value::String(text) => text.parse().ok(),
        _ => None,
    }
}

fn bool_field(record: &RemoteRecord, fields: &Fields, key: &str) -> bool {
    let Ok(name) = fields.name(key) else {
        return false;
    };
    matches!(record.fields.get(name), Some(Value::Bool(true)))
}

fn ms_to_datetime(ms: i64) -> Option<DateTime<Utc>> {
    Utc.timestamp_millis_opt(ms).single()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::idea::{STAGE_CAPTURE, STAGE_TRIAGE};
    use crate::domain::workflow::default_stages;

    fn fields() -> Fields {
        let defs: Vec<FieldDef> = LOGICAL_FIELDS
            .iter()
            .enumerate()
            .map(|(index, key)| FieldDef {
                id: format!("fld-{index}"),
                name: default_name(key).to_string(),
                is_primary: *key == K_TITLE,
            })
            .collect();
        let ids = defs
            .iter()
            .zip(LOGICAL_FIELDS)
            .map(|(def, key)| (key.to_string(), def.id.clone()))
            .collect();
        resolve_fields(&defs, &ids).unwrap()
    }

    fn idea() -> Idea {
        Idea {
            id: "idea-1".into(),
            title: "做一个账本".into(),
            note: Some("先记着".into()),
            estimate: Some(Estimate {
                amount: 80_000,
                unit: "token".into(),
            }),
            stage: STAGE_TRIAGE.into(),
            link: Some("add-ledger".into()),
            shelved: true,
            stage_unconfirmed: false,
            created_at: Utc
                .timestamp_millis_opt(1_700_000_000_000)
                .single()
                .unwrap(),
            updated_at: Utc
                .timestamp_millis_opt(1_700_000_100_000)
                .single()
                .unwrap(),
        }
    }

    #[test]
    fn round_trips_complete_idea() {
        let names = fields();
        let remote_fields = to_remote_fields(&idea(), "分诊", &names);
        let record = RemoteRecord {
            record_id: "rec-1".into(),
            fields: remote_fields,
            created_time_ms: Some(1_700_000_000_000),
            last_modified_ms: 1_700_000_200_000,
        };
        let back = from_remote(&record, &names, &default_stages(), Utc::now());
        assert_eq!(back.id, "idea-1");
        assert_eq!(back.title, "做一个账本");
        assert_eq!(back.note.as_deref(), Some("先记着"));
        assert_eq!(back.estimate.as_ref().unwrap().amount, 80_000);
        assert_eq!(back.estimate.as_ref().unwrap().unit, "token");
        assert_eq!(back.stage, STAGE_TRIAGE);
        assert!(back.shelved);
        assert_eq!(back.link.as_deref(), Some("add-ledger"));
        assert!(!back.stage_unconfirmed);
        assert_eq!(back.created_at.timestamp_millis(), 1_700_000_000_000);
    }

    #[test]
    fn empty_optionals_degrade() {
        let mut source = idea();
        source.note = None;
        source.estimate = None;
        source.link = None;
        source.shelved = false;
        let names = fields();
        let record = RemoteRecord {
            record_id: "rec-2".into(),
            fields: to_remote_fields(&source, "分诊", &names),
            created_time_ms: None,
            last_modified_ms: 0,
        };
        let back = from_remote(&record, &names, &default_stages(), Utc::now());
        assert!(back.note.is_none());
        assert!(back.estimate.is_none());
        assert!(back.link.is_none());
        assert!(!back.shelved);
    }

    #[test]
    fn missing_title_uses_first_note_line() {
        let names = fields();
        let mut source = idea();
        source.title = String::new();
        source.note = Some("第一行\n第二行".into());
        let record = RemoteRecord {
            record_id: "rec-3".into(),
            fields: to_remote_fields(&source, "分诊", &names),
            created_time_ms: None,
            last_modified_ms: 0,
        };
        let back = from_remote(&record, &names, &default_stages(), Utc::now());
        assert_eq!(back.title, "第一行");
        assert_eq!(back.note.as_deref(), Some("第二行"));
    }

    #[test]
    fn unknown_stage_falls_back_to_capture_with_flag() {
        let names = fields();
        let record = RemoteRecord {
            record_id: "rec-4".into(),
            fields: to_remote_fields(&idea(), "不存在的阶段", &names),
            created_time_ms: None,
            last_modified_ms: 0,
        };
        let back = from_remote(&record, &names, &default_stages(), Utc::now());
        assert_eq!(back.stage, STAGE_CAPTURE);
        assert!(back.stage_unconfirmed);
    }

    #[test]
    fn negative_estimate_is_dropped() {
        let mut source = idea();
        source.estimate = Some(Estimate {
            amount: -1,
            unit: "token".into(),
        });
        let names = fields();
        let record = RemoteRecord {
            record_id: "rec-5".into(),
            fields: to_remote_fields(&source, "分诊", &names),
            created_time_ms: None,
            last_modified_ms: 0,
        };
        let back = from_remote(&record, &names, &default_stages(), Utc::now());
        assert!(back.estimate.is_none());
    }

    #[test]
    fn resolves_renamed_field_by_id() {
        let defs = vec![
            FieldDef {
                id: "fld-0".into(),
                name: "想法".into(),
                is_primary: true,
            },
            FieldDef {
                id: "fld-1".into(),
                name: "内容".into(),
                is_primary: false,
            },
            FieldDef {
                id: "fld-2".into(),
                name: "预估数量".into(),
                is_primary: false,
            },
            FieldDef {
                id: "fld-3".into(),
                name: "预估单位".into(),
                is_primary: false,
            },
            FieldDef {
                id: "fld-4".into(),
                name: "阶段".into(),
                is_primary: false,
            },
            FieldDef {
                id: "fld-5".into(),
                name: "搁置".into(),
                is_primary: false,
            },
            FieldDef {
                id: "fld-6".into(),
                name: "关联变更".into(),
                is_primary: false,
            },
            FieldDef {
                id: "fld-7".into(),
                name: "创建时间".into(),
                is_primary: false,
            },
            FieldDef {
                id: "fld-8".into(),
                name: "本机编号".into(),
                is_primary: false,
            },
        ];
        let ids = LOGICAL_FIELDS
            .iter()
            .enumerate()
            .map(|(index, key)| (key.to_string(), format!("fld-{index}")))
            .collect();
        let fields = resolve_fields(&defs, &ids).unwrap();
        assert_eq!(fields.name(K_TITLE).unwrap(), "想法");
    }

    #[test]
    fn missing_or_duplicate_fields_are_errors() {
        let defs = vec![FieldDef {
            id: "fld-0".into(),
            name: "标题".into(),
            is_primary: true,
        }];
        let ids = BTreeMap::new();
        let err = resolve_fields(&defs, &ids).unwrap_err();
        assert!(err.contains("缺少字段"));

        let mut defs = Vec::new();
        for key in LOGICAL_FIELDS {
            defs.push(FieldDef {
                id: format!("id-{key}"),
                name: default_name(key).to_string(),
                is_primary: key == K_TITLE,
            });
        }
        defs[1].name = defs[0].name.clone();
        let ids = defs
            .iter()
            .zip(LOGICAL_FIELDS)
            .map(|(def, key)| (key.to_string(), def.id.clone()))
            .collect();
        let err = resolve_fields(&defs, &ids).unwrap_err();
        assert!(err.contains("重名"));
    }
}
