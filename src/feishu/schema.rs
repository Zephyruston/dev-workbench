use super::client::ApiError;
use super::config::FeishuConfig;
use super::mapping::{FieldDef, K_TITLE, LOGICAL_FIELDS, default_name};

pub trait SchemaApi {
    fn create_base(&mut self, cfg: &FeishuConfig, token: &str) -> Result<String, ApiError>;
    fn list_tables(
        &mut self,
        cfg: &FeishuConfig,
        base_token: &str,
        token: &str,
    ) -> Result<Vec<(String, String)>, ApiError>;
    fn create_table(
        &mut self,
        cfg: &FeishuConfig,
        base_token: &str,
        name: &str,
        token: &str,
    ) -> Result<String, ApiError>;
    fn list_fields(
        &mut self,
        cfg: &FeishuConfig,
        base_token: &str,
        table_id: &str,
        token: &str,
    ) -> Result<Vec<FieldDef>, ApiError>;
    fn create_field(
        &mut self,
        cfg: &FeishuConfig,
        base_token: &str,
        table_id: &str,
        key: &str,
        token: &str,
    ) -> Result<FieldDef, ApiError>;
    fn rename_field(
        &mut self,
        cfg: &FeishuConfig,
        base_token: &str,
        table_id: &str,
        field_id: &str,
        name: &str,
        token: &str,
    ) -> Result<(), ApiError>;
}

/// 在本地副本上完成建表/补字段，只有全部成功才写回配置。
pub fn ensure_schema(
    api: &mut dyn SchemaApi,
    cfg: &mut FeishuConfig,
    token: &str,
) -> Result<(), ApiError> {
    let mut next = cfg.clone();
    let base_token = match next.base_token.clone().filter(|value| !value.is_empty()) {
        Some(token) => token,
        None => api.create_base(&next, token)?,
    };
    let (table_id, table_created) = match next.table_id.clone().filter(|value| !value.is_empty()) {
        Some(id) => (id, false),
        None => {
            let tables = api.list_tables(&next, &base_token, token)?;
            match tables
                .into_iter()
                .find(|(_, name)| name == "灵感")
                .map(|(id, _)| id)
            {
                Some(id) => (id, false),
                None => (api.create_table(&next, &base_token, "灵感", token)?, true),
            }
        }
    };
    let mut defs = api.list_fields(&next, &base_token, &table_id, token)?;

    if table_created
        && let Some(primary) = defs.iter().find(|def| def.is_primary).cloned()
        && primary.name != default_name(K_TITLE)
    {
        api.rename_field(
            &next,
            &base_token,
            &table_id,
            &primary.id,
            default_name(K_TITLE),
            token,
        )?;
        if let Some(def) = defs.iter_mut().find(|def| def.id == primary.id) {
            def.name = default_name(K_TITLE).into();
        }
    }

    for key in LOGICAL_FIELDS {
        if next
            .field_ids
            .get(key)
            .filter(|id| !id.is_empty())
            .is_some_and(|id| defs.iter().any(|def| &def.id == id))
        {
            continue;
        }
        let found = defs
            .iter()
            .find(|def| def.name == default_name(key))
            .cloned()
            .or_else(|| {
                (key == K_TITLE)
                    .then(|| defs.iter().find(|def| def.is_primary).cloned())
                    .flatten()
            });
        if let Some(def) = found {
            next.field_ids.insert(key.to_string(), def.id);
        } else {
            let def = api.create_field(&next, &base_token, &table_id, key, token)?;
            defs.push(def.clone());
            next.field_ids.insert(key.to_string(), def.id);
        }
    }

    next.base_token = Some(base_token);
    next.table_id = Some(table_id);
    *cfg = next;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::feishu::client::ErrorKind;
    use std::collections::BTreeMap;

    #[derive(Default)]
    struct FakeSchema {
        tables: Vec<(String, String)>,
        fields: Vec<FieldDef>,
        calls: Vec<String>,
        fail_base: Option<ApiError>,
    }

    impl SchemaApi for FakeSchema {
        fn create_base(&mut self, _cfg: &FeishuConfig, _token: &str) -> Result<String, ApiError> {
            self.calls.push("create_base".into());
            if let Some(err) = &self.fail_base {
                return Err(err.clone());
            }
            Ok("base-new".into())
        }

        fn list_tables(
            &mut self,
            _cfg: &FeishuConfig,
            _base_token: &str,
            _token: &str,
        ) -> Result<Vec<(String, String)>, ApiError> {
            self.calls.push("list_tables".into());
            Ok(self.tables.clone())
        }

        fn create_table(
            &mut self,
            _cfg: &FeishuConfig,
            _base_token: &str,
            name: &str,
            _token: &str,
        ) -> Result<String, ApiError> {
            self.calls.push(format!("create_table:{name}"));
            self.fields.push(FieldDef {
                id: "fld-primary".into(),
                name: "文本".into(),
                is_primary: true,
            });
            Ok("tbl-new".into())
        }

        fn list_fields(
            &mut self,
            _cfg: &FeishuConfig,
            _base_token: &str,
            _table_id: &str,
            _token: &str,
        ) -> Result<Vec<FieldDef>, ApiError> {
            self.calls.push("list_fields".into());
            Ok(self.fields.clone())
        }

        fn create_field(
            &mut self,
            _cfg: &FeishuConfig,
            _base_token: &str,
            _table_id: &str,
            key: &str,
            _token: &str,
        ) -> Result<FieldDef, ApiError> {
            self.calls.push(format!("create_field:{key}"));
            let def = FieldDef {
                id: format!("fld-{key}"),
                name: default_name(key).into(),
                is_primary: key == K_TITLE,
            };
            self.fields.push(def.clone());
            Ok(def)
        }

        fn rename_field(
            &mut self,
            _cfg: &FeishuConfig,
            _base_token: &str,
            _table_id: &str,
            field_id: &str,
            name: &str,
            _token: &str,
        ) -> Result<(), ApiError> {
            self.calls.push(format!("rename_field:{field_id}:{name}"));
            if let Some(def) = self.fields.iter_mut().find(|def| def.id == field_id) {
                def.name = name.into();
            }
            Ok(())
        }
    }

    fn full_fields() -> Vec<FieldDef> {
        LOGICAL_FIELDS
            .iter()
            .map(|key| FieldDef {
                id: format!("fld-{key}"),
                name: default_name(key).into(),
                is_primary: *key == K_TITLE,
            })
            .collect()
    }

    #[test]
    fn creates_base_table_and_all_fields() {
        let mut api = FakeSchema::default();
        let mut cfg = FeishuConfig::default();
        ensure_schema(&mut api, &mut cfg, "token").unwrap();
        assert_eq!(cfg.base_token.as_deref(), Some("base-new"));
        assert_eq!(cfg.table_id.as_deref(), Some("tbl-new"));
        assert_eq!(cfg.field_ids.len(), LOGICAL_FIELDS.len());
        assert!(api.calls.iter().any(|call| call == "create_base"));
        assert!(api.calls.iter().any(|call| call == "create_table:灵感"));
        assert!(api.calls.iter().any(|call| call == "create_field:local_id"));
    }

    #[test]
    fn reuses_existing_base_and_complete_fields() {
        let mut api = FakeSchema {
            tables: vec![("tbl-old".into(), "灵感".into())],
            fields: full_fields(),
            ..Default::default()
        };
        let mut cfg = FeishuConfig {
            base_token: Some("base-old".into()),
            ..Default::default()
        };
        ensure_schema(&mut api, &mut cfg, "token").unwrap();
        assert_eq!(cfg.table_id.as_deref(), Some("tbl-old"));
        assert!(!api.calls.iter().any(|call| call.starts_with("create_")));
        assert!(!api.calls.iter().any(|call| call.starts_with("rename_")));
    }

    #[test]
    fn fills_only_missing_fields() {
        let mut fields = full_fields();
        fields.retain(|field| field.name != default_name("unit"));
        let mut api = FakeSchema {
            fields,
            ..Default::default()
        };
        let mut cfg = FeishuConfig {
            base_token: Some("base".into()),
            table_id: Some("tbl".into()),
            field_ids: BTreeMap::new(),
            ..Default::default()
        };
        ensure_schema(&mut api, &mut cfg, "token").unwrap();
        let creates: Vec<_> = api
            .calls
            .iter()
            .filter(|call| call.starts_with("create_field:"))
            .collect();
        assert_eq!(creates, vec!["create_field:unit"]);
    }

    #[test]
    fn new_table_renames_primary_field() {
        let mut api = FakeSchema::default();
        let mut cfg = FeishuConfig::default();
        ensure_schema(&mut api, &mut cfg, "token").unwrap();
        assert!(
            api.calls
                .iter()
                .any(|call| call.starts_with("rename_field:") && call.ends_with(":标题"))
        );
    }

    #[test]
    fn existing_primary_name_is_kept() {
        let mut fields = full_fields();
        if let Some(primary) = fields.iter_mut().find(|field| field.is_primary) {
            primary.name = "想法".into();
        }
        let mut api = FakeSchema {
            fields,
            ..Default::default()
        };
        let mut cfg = FeishuConfig {
            base_token: Some("base".into()),
            table_id: Some("tbl".into()),
            field_ids: BTreeMap::new(),
            ..Default::default()
        };
        ensure_schema(&mut api, &mut cfg, "token").unwrap();
        assert!(!api.calls.iter().any(|call| call.starts_with("rename_")));
        let title_id = cfg.field_ids.get(K_TITLE).unwrap();
        assert_eq!(title_id, "fld-title");
    }

    #[test]
    fn permission_failure_leaves_config_untouched() {
        let mut api = FakeSchema {
            fail_base: Some(ApiError::new(ErrorKind::Permission, "无权限")),
            ..Default::default()
        };
        let mut cfg = FeishuConfig::default();
        let err = ensure_schema(&mut api, &mut cfg, "token").unwrap_err();
        assert_eq!(err.kind, ErrorKind::Permission);
        assert!(cfg.base_token.is_none());
        assert!(cfg.table_id.is_none());
        assert!(cfg.field_ids.is_empty());
    }
}
