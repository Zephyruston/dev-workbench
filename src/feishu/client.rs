use std::time::Duration;

use base64::Engine;
use larksuite_oapi_sdk_rs::service::bitable::v1::{
    AppTable, AppTableRecord, BatchCreateRecordReqBody, BatchDeleteRecordReqBody,
    BatchUpdateRecordReqBody, CreateAppReqBody, CreateFieldReqBody, CreateTableReqBody,
    ListRecordQuery, UpdateFieldReqBody,
};
use larksuite_oapi_sdk_rs::{LarkClient, RequestOption};
use serde_json::{Value, json};

use super::config::FeishuConfig;
use super::mapping::{FieldDef, K_CREATED_AT, RemoteRecord, default_field_type, default_name};
use super::schema::SchemaApi;
use super::sync::{CreateAction, DeleteAction, UpdateAction};

const BATCH_LIMIT: usize = 200;

fn chunks<T>(items: &[T]) -> impl Iterator<Item = &[T]> {
    items.chunks(BATCH_LIMIT)
}

fn advance_page(has_more: bool, token: Option<String>) -> Option<String> {
    if has_more {
        token.filter(|value| !value.is_empty())
    } else {
        None
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorKind {
    Auth,
    Network,
    Permission,
    Schema,
    Api,
}

#[derive(Debug, Clone)]
pub struct ApiError {
    pub kind: ErrorKind,
    pub message: String,
}

impl ApiError {
    pub fn new(kind: ErrorKind, message: impl Into<String>) -> Self {
        Self {
            kind,
            message: message.into(),
        }
    }
}

impl std::fmt::Display for ApiError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{}", self.message)
    }
}

impl std::error::Error for ApiError {}

#[derive(Debug, Clone)]
pub struct DevicePrompt {
    pub verification_uri: String,
    pub user_code: String,
    pub device_code: String,
    pub interval_secs: u64,
    pub expires_in_secs: u64,
}

#[derive(Debug, Clone)]
pub struct AuthTokens {
    pub access_token: String,
    pub refresh_token: Option<String>,
    pub expires_in_secs: i64,
    pub refresh_expires_in_secs: Option<i64>,
}

#[derive(Debug, Clone)]
pub enum AuthPoll {
    Pending,
    SlowDown,
    Done(AuthTokens),
    Expired,
    Denied,
    Failed(ApiError),
}

#[derive(Debug, Clone)]
pub struct CreatedRecord {
    pub idea_id: String,
    pub record_id: String,
    pub last_modified_ms: i64,
}

pub trait FeishuApi: Send {
    fn begin_auth(&mut self, cfg: &FeishuConfig) -> Result<DevicePrompt, ApiError>;
    fn poll_auth(&mut self, cfg: &FeishuConfig, prompt: &DevicePrompt) -> AuthPoll;
    fn refresh(&mut self, cfg: &FeishuConfig, refresh_token: &str) -> Result<AuthTokens, ApiError>;
    fn ensure_schema(&mut self, cfg: &mut FeishuConfig, token: &str) -> Result<(), ApiError>;
    fn list_records(
        &mut self,
        cfg: &FeishuConfig,
        token: &str,
    ) -> Result<(Vec<RemoteRecord>, Vec<FieldDef>), ApiError>;
    fn create_records(
        &mut self,
        cfg: &FeishuConfig,
        token: &str,
        actions: &[CreateAction],
    ) -> Result<Vec<CreatedRecord>, ApiError>;
    fn update_records(
        &mut self,
        cfg: &FeishuConfig,
        token: &str,
        actions: &[UpdateAction],
    ) -> Result<Vec<(String, i64)>, ApiError>;
    fn delete_records(
        &mut self,
        cfg: &FeishuConfig,
        token: &str,
        actions: &[DeleteAction],
    ) -> Result<Vec<String>, ApiError>;
}

pub struct SdkApi {
    runtime: tokio::runtime::Runtime,
    agent: ureq::Agent,
}

impl SdkApi {
    pub fn new() -> Result<Self, ApiError> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|e| ApiError::new(ErrorKind::Api, format!("初始化网络运行时失败: {e}")))?;
        let agent = ureq::Agent::config_builder()
            .timeout_global(Some(Duration::from_secs(20)))
            // 飞书 OAuth 在等待用户授权时返回 400 + {"error":"authorization_pending"}。
            // 关掉“非 2xx 即错误”，才能读 body 继续轮询。
            .http_status_as_error(false)
            .build()
            .into();
        Ok(Self { runtime, agent })
    }

    fn client(&self, cfg: &FeishuConfig) -> Result<LarkClient, ApiError> {
        let mut builder = LarkClient::builder(cfg.app_id.clone(), cfg.app_secret.clone())
            .timeout(Duration::from_secs(20))
            .max_retries(1);
        if cfg.brand == "lark" {
            builder = builder
                .base_url("https://open.larksuite.com")
                .oauth_base_url("https://accounts.larksuite.com");
        }
        builder.build().map_err(map_sdk_error)
    }
}

fn user_opt(token: &str) -> RequestOption {
    RequestOption {
        user_access_token: Some(token.to_string()),
        ..Default::default()
    }
}

fn accounts_url(brand: &str) -> &'static str {
    if brand == "lark" {
        "https://accounts.larksuite.com"
    } else {
        "https://accounts.feishu.cn"
    }
}

fn map_sdk_error(err: larksuite_oapi_sdk_rs::LarkError) -> ApiError {
    let message = match &err {
        larksuite_oapi_sdk_rs::LarkError::Api(code_error) => {
            format!("飞书接口错误: {}", describe_code_error(code_error))
        }
        _ => format!("飞书接口错误: {err}"),
    };
    ApiError::new(classify_message(&message), message)
}

fn describe_code_error(err: &larksuite_oapi_sdk_rs::resp::CodeError) -> String {
    let mut log_id = None;
    if let Some(info) = &err.error {
        if let Some(violations) = &info.permission_violations {
            let subjects: Vec<&str> = violations
                .iter()
                .filter_map(|violation| violation.subject.as_deref())
                .filter(|subject| !subject.is_empty())
                .collect();
            if !subjects.is_empty() {
                let mut out = format!(
                    "缺少飞书用户权限: {}（code {}）",
                    subjects.join(", "),
                    err.code
                );
                if let Some(log_id) = &info.log_id {
                    out.push_str(&format!("；log_id: {log_id}"));
                }
                return out;
            }
        }
        log_id = info.log_id.as_deref();
    }
    let mut out = format!("code: {}, msg: {}", err.code, err.effective_message());
    if let Some(log_id) = log_id {
        out.push_str(&format!(", log_id: {log_id}"));
    }
    out
}

fn classify_message(message: &str) -> ErrorKind {
    let lower = message.to_lowercase();
    if lower.contains("缺少飞书用户权限")
        || lower.contains("permission")
        || lower.contains("forbidden")
        || lower.contains("99991679")
        || lower.contains("403")
        || lower.contains("1254302")
    {
        ErrorKind::Permission
    } else if lower.contains("401")
        || lower.contains("invalid access token")
        || lower.contains("access token expired")
        || lower.contains("99991661")
        || lower.contains("99991663")
        || lower.contains("authorization")
    {
        ErrorKind::Auth
    } else if lower.contains("timeout")
        || lower.contains("connect")
        || lower.contains("dns")
        || lower.contains("network")
        || lower.contains("connection")
    {
        ErrorKind::Network
    } else if lower.contains("field") || lower.contains("schema") {
        ErrorKind::Schema
    } else {
        ErrorKind::Api
    }
}

fn map_transport_error(err: ureq::Error) -> ApiError {
    let message = err.to_string();
    let lower = message.to_lowercase();
    let kind = if lower.contains("timeout")
        || lower.contains("connect")
        || lower.contains("dns")
        || lower.contains("network")
    {
        ErrorKind::Network
    } else {
        ErrorKind::Api
    };
    ApiError::new(kind, format!("请求飞书失败: {message}"))
}

fn parse_token_payload(value: &Value) -> AuthPoll {
    if let Some(token) = value.get("access_token").and_then(Value::as_str) {
        return AuthPoll::Done(AuthTokens {
            access_token: token.to_string(),
            refresh_token: value
                .get("refresh_token")
                .and_then(Value::as_str)
                .filter(|text| !text.is_empty())
                .map(str::to_string),
            expires_in_secs: value
                .get("expires_in")
                .and_then(Value::as_i64)
                .unwrap_or(7200),
            refresh_expires_in_secs: value
                .get("refresh_token_expires_in")
                .and_then(Value::as_i64),
        });
    }
    let error = value
        .get("error")
        .and_then(Value::as_str)
        .unwrap_or_default();
    match error {
        "authorization_pending" => AuthPoll::Pending,
        "slow_down" => AuthPoll::SlowDown,
        "expired_token" => AuthPoll::Expired,
        "access_denied" => AuthPoll::Denied,
        "" => AuthPoll::Failed(ApiError::new(
            ErrorKind::Api,
            value
                .get("error_description")
                .and_then(Value::as_str)
                .unwrap_or("飞书授权失败")
                .to_string(),
        )),
        other => AuthPoll::Failed(ApiError::new(
            ErrorKind::Auth,
            format!("飞书授权失败: {other}"),
        )),
    }
}

fn describe_auth_error(value: &Value) -> String {
    value
        .get("error_description")
        .and_then(Value::as_str)
        .or_else(|| value.get("error").and_then(Value::as_str))
        .or_else(|| value.get("msg").and_then(Value::as_str))
        .unwrap_or("飞书授权失败")
        .to_string()
}

fn sdk_field_def(
    field: larksuite_oapi_sdk_rs::service::bitable::v1::AppTableField,
) -> Option<FieldDef> {
    Some(FieldDef {
        id: field.field_id?,
        name: field.field_name?,
        is_primary: field.is_primary.unwrap_or(false),
    })
}

impl SchemaApi for SdkApi {
    fn create_base(&mut self, cfg: &FeishuConfig, token: &str) -> Result<String, ApiError> {
        let cfg = cfg.clone();
        let opt = user_opt(token);
        self.runtime.block_on(async {
            let client = self.client(&cfg)?;
            let resp = client
                .bitable()
                .app
                .create(
                    &CreateAppReqBody {
                        name: Some("Dev Workbench".into()),
                        time_zone: Some("Asia/Shanghai".into()),
                        ..Default::default()
                    },
                    &opt,
                )
                .await
                .map_err(map_sdk_error)?;
            resp.data
                .and_then(|data| data.app)
                .and_then(|app| app.app_token)
                .filter(|token| !token.is_empty())
                .ok_or_else(|| ApiError::new(ErrorKind::Api, "创建 Base 未返回 app_token"))
        })
    }

    fn list_tables(
        &mut self,
        cfg: &FeishuConfig,
        base_token: &str,
        token: &str,
    ) -> Result<Vec<(String, String)>, ApiError> {
        let cfg = cfg.clone();
        let base_token = base_token.to_string();
        let opt = user_opt(token);
        self.runtime.block_on(async {
            let client = self.client(&cfg)?;
            let resp = client
                .bitable()
                .table
                .list(&base_token, Some(100), None, &opt)
                .await
                .map_err(map_sdk_error)?;
            Ok(resp
                .data
                .map(|data| data.items)
                .unwrap_or_default()
                .into_iter()
                .filter_map(|table| Some((table.table_id?, table.name?)))
                .collect())
        })
    }

    fn create_table(
        &mut self,
        cfg: &FeishuConfig,
        base_token: &str,
        name: &str,
        token: &str,
    ) -> Result<String, ApiError> {
        let cfg = cfg.clone();
        let base_token = base_token.to_string();
        let name = name.to_string();
        let opt = user_opt(token);
        self.runtime.block_on(async {
            let client = self.client(&cfg)?;
            let mut table = AppTable::default();
            table.name = Some(name);
            let resp = client
                .bitable()
                .table
                .create(
                    &base_token,
                    &CreateTableReqBody { table: Some(table) },
                    &opt,
                )
                .await
                .map_err(map_sdk_error)?;
            resp.data
                .and_then(|data| data.table_id)
                .filter(|id| !id.is_empty())
                .ok_or_else(|| ApiError::new(ErrorKind::Api, "创建灵感表未返回 table_id"))
        })
    }

    fn list_fields(
        &mut self,
        cfg: &FeishuConfig,
        base_token: &str,
        table_id: &str,
        token: &str,
    ) -> Result<Vec<FieldDef>, ApiError> {
        let cfg = cfg.clone();
        let base_token = base_token.to_string();
        let table_id = table_id.to_string();
        let opt = user_opt(token);
        self.runtime.block_on(async {
            let client = self.client(&cfg)?;
            let resp = client
                .bitable()
                .field
                .list(
                    &base_token,
                    &table_id,
                    None,
                    None,
                    None,
                    None,
                    Some(100),
                    &opt,
                )
                .await
                .map_err(map_sdk_error)?;
            Ok(resp
                .data
                .map(|data| data.items)
                .unwrap_or_default()
                .into_iter()
                .filter_map(sdk_field_def)
                .collect())
        })
    }

    fn create_field(
        &mut self,
        cfg: &FeishuConfig,
        base_token: &str,
        table_id: &str,
        key: &str,
        token: &str,
    ) -> Result<FieldDef, ApiError> {
        let cfg = cfg.clone();
        let base_token = base_token.to_string();
        let table_id = table_id.to_string();
        let key = key.to_string();
        let opt = user_opt(token);
        self.runtime.block_on(async {
            let client = self.client(&cfg)?;
            let name = default_name(&key);
            let resp = client
                .bitable()
                .field
                .create(
                    &base_token,
                    &table_id,
                    &CreateFieldReqBody {
                        field_name: Some(name.into()),
                        type_: Some(default_field_type(&key)),
                        property: (key == K_CREATED_AT).then(|| {
                            json!({
                                "date_formatter": "yyyy/MM/dd HH:mm",
                                "auto_fill": false
                            })
                            .into()
                        }),
                        ..Default::default()
                    },
                    &opt,
                )
                .await
                .map_err(map_sdk_error)?;
            resp.data
                .and_then(|data| data.field)
                .and_then(sdk_field_def)
                .ok_or_else(|| {
                    ApiError::new(
                        ErrorKind::Schema,
                        format!("创建字段「{name}」未返回 field_id"),
                    )
                })
        })
    }

    fn rename_field(
        &mut self,
        cfg: &FeishuConfig,
        base_token: &str,
        table_id: &str,
        field_id: &str,
        name: &str,
        token: &str,
    ) -> Result<(), ApiError> {
        let cfg = cfg.clone();
        let base_token = base_token.to_string();
        let table_id = table_id.to_string();
        let field_id = field_id.to_string();
        let name = name.to_string();
        let opt = user_opt(token);
        self.runtime.block_on(async {
            let client = self.client(&cfg)?;
            client
                .bitable()
                .field
                .update(
                    &base_token,
                    &table_id,
                    &field_id,
                    &UpdateFieldReqBody {
                        field_name: Some(name),
                        type_: Some(1),
                        ..Default::default()
                    },
                    &opt,
                )
                .await
                .map_err(map_sdk_error)?;
            Ok(())
        })
    }
}

impl FeishuApi for SdkApi {
    fn begin_auth(&mut self, cfg: &FeishuConfig) -> Result<DevicePrompt, ApiError> {
        if !cfg.configured() {
            return Err(ApiError::new(ErrorKind::Auth, "未配置 app_id/app_secret"));
        }
        let basic = base64::engine::general_purpose::STANDARD
            .encode(format!("{}:{}", cfg.app_id, cfg.app_secret));
        let scope = "offline_access bitable:app base:app:create base:app:read base:table:create base:table:read \
                     base:field:create base:field:read base:field:update base:record:create base:record:read \
                     base:record:update base:record:delete";
        let url = format!("{}/oauth/v1/device_authorization", accounts_url(&cfg.brand));
        let mut response = self
            .agent
            .post(&url)
            .header("Authorization", &format!("Basic {basic}"))
            .send_form([("client_id", cfg.app_id.as_str()), ("scope", scope)])
            .map_err(map_transport_error)?;
        let text = response
            .body_mut()
            .read_to_string()
            .map_err(|e| ApiError::new(ErrorKind::Network, format!("读取授权响应失败: {e}")))?;
        let value: Value = serde_json::from_str(&text)
            .map_err(|e| ApiError::new(ErrorKind::Api, format!("解析授权响应失败: {e}")))?;
        let device_code = value
            .get("device_code")
            .and_then(Value::as_str)
            .ok_or_else(|| ApiError::new(ErrorKind::Auth, describe_auth_error(&value)))?;
        Ok(DevicePrompt {
            verification_uri: value
                .get("verification_uri_complete")
                .or_else(|| value.get("verification_uri"))
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            user_code: value
                .get("user_code")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string(),
            device_code: device_code.to_string(),
            interval_secs: value
                .get("interval")
                .and_then(Value::as_u64)
                .unwrap_or(5)
                .max(1),
            expires_in_secs: value
                .get("expires_in")
                .and_then(Value::as_u64)
                .unwrap_or(240),
        })
    }

    fn poll_auth(&mut self, cfg: &FeishuConfig, prompt: &DevicePrompt) -> AuthPoll {
        let url = format!("{}/oauth/v3/token", accounts_url(&cfg.brand));
        let result = self.agent.post(&url).send_form([
            ("grant_type", "urn:ietf:params:oauth:grant-type:device_code"),
            ("client_id", cfg.app_id.as_str()),
            ("client_secret", cfg.app_secret.as_str()),
            ("device_code", prompt.device_code.as_str()),
        ]);
        match result {
            Ok(mut response) => {
                let text = match response.body_mut().read_to_string() {
                    Ok(text) => text,
                    Err(e) => {
                        return AuthPoll::Failed(ApiError::new(
                            ErrorKind::Network,
                            format!("读取授权结果失败: {e}"),
                        ));
                    }
                };
                match serde_json::from_str::<Value>(&text) {
                    Ok(value) => parse_token_payload(&value),
                    Err(e) => AuthPoll::Failed(ApiError::new(
                        ErrorKind::Api,
                        format!("解析授权结果失败: {e}"),
                    )),
                }
            }
            Err(ureq::Error::StatusCode(code)) => AuthPoll::Failed(ApiError::new(
                ErrorKind::Auth,
                format!("授权轮询失败: HTTP {code}"),
            )),
            Err(err) => AuthPoll::Failed(map_transport_error(err)),
        }
    }

    fn refresh(&mut self, cfg: &FeishuConfig, refresh_token: &str) -> Result<AuthTokens, ApiError> {
        let url = format!("{}/oauth/v3/token", accounts_url(&cfg.brand));
        let mut response = self
            .agent
            .post(&url)
            .send_json(json!({
                "grant_type": "refresh_token",
                "refresh_token": refresh_token,
                "client_id": cfg.app_id,
                "client_secret": cfg.app_secret,
            }))
            .map_err(map_transport_error)?;
        let text = response
            .body_mut()
            .read_to_string()
            .map_err(|e| ApiError::new(ErrorKind::Network, format!("读取刷新结果失败: {e}")))?;
        let value: Value = serde_json::from_str(&text)
            .map_err(|e| ApiError::new(ErrorKind::Api, format!("解析刷新结果失败: {e}")))?;
        match parse_token_payload(&value) {
            AuthPoll::Done(tokens) => Ok(tokens),
            AuthPoll::Failed(err) => Err(err),
            _ => Err(ApiError::new(ErrorKind::Auth, describe_auth_error(&value))),
        }
    }

    fn ensure_schema(&mut self, cfg: &mut FeishuConfig, token: &str) -> Result<(), ApiError> {
        super::schema::ensure_schema(self, cfg, token)
    }

    fn list_records(
        &mut self,
        cfg: &FeishuConfig,
        token: &str,
    ) -> Result<(Vec<RemoteRecord>, Vec<FieldDef>), ApiError> {
        let cfg = cfg.clone();
        let opt = user_opt(token);
        self.runtime.block_on(async {
            let client = self.client(&cfg)?;
            let base_token = cfg
                .base_token
                .as_deref()
                .ok_or_else(|| ApiError::new(ErrorKind::Schema, "缺少 base_token"))?;
            let table_id = cfg
                .table_id
                .as_deref()
                .ok_or_else(|| ApiError::new(ErrorKind::Schema, "缺少 table_id"))?;
            let field_resp = client
                .bitable()
                .field
                .list(
                    base_token,
                    table_id,
                    None,
                    None,
                    None,
                    None,
                    Some(100),
                    &opt,
                )
                .await
                .map_err(map_sdk_error)?;
            let defs: Vec<FieldDef> = field_resp
                .data
                .map(|data| data.items)
                .unwrap_or_default()
                .into_iter()
                .filter_map(sdk_field_def)
                .collect();
            let mut records = Vec::new();
            let mut page_token: Option<String> = None;
            loop {
                let query = ListRecordQuery::new(base_token, table_id)
                    .page_size(Some(200))
                    .page_token(page_token.as_deref());
                let resp = client
                    .bitable()
                    .record
                    .list_by_query(&query, &opt)
                    .await
                    .map_err(map_sdk_error)?;
                let Some(data) = resp.data else {
                    break;
                };
                for record in data.items {
                    let Some(record_id) = record.record_id else {
                        continue;
                    };
                    records.push(RemoteRecord {
                        record_id,
                        fields: record
                            .fields
                            .unwrap_or_default()
                            .into_iter()
                            .map(|(key, value)| (key, value.into_value()))
                            .collect(),
                        created_time_ms: record.created_time,
                        last_modified_ms: record.last_modified_time.unwrap_or(0),
                    });
                }
                page_token = advance_page(data.has_more.unwrap_or(false), data.page_token);
                if page_token.is_none() {
                    break;
                }
            }
            Ok((records, defs))
        })
    }

    fn create_records(
        &mut self,
        cfg: &FeishuConfig,
        token: &str,
        actions: &[CreateAction],
    ) -> Result<Vec<CreatedRecord>, ApiError> {
        if actions.is_empty() {
            return Ok(Vec::new());
        }
        let cfg = cfg.clone();
        let opt = user_opt(token);
        self.runtime.block_on(async {
            let client = self.client(&cfg)?;
            let base_token = cfg
                .base_token
                .as_deref()
                .ok_or_else(|| ApiError::new(ErrorKind::Schema, "缺少 base_token"))?;
            let table_id = cfg
                .table_id
                .as_deref()
                .ok_or_else(|| ApiError::new(ErrorKind::Schema, "缺少 table_id"))?;
            let mut created = Vec::new();
            for chunk in chunks(actions) {
                let records: Vec<_> = chunk
                    .iter()
                    .map(|action| {
                        let mut record = AppTableRecord::default();
                        record.fields = Some(
                            action
                                .fields
                                .clone()
                                .into_iter()
                                .map(|(key, value)| (key, value.into()))
                                .collect(),
                        );
                        record
                    })
                    .collect();
                let body = BatchCreateRecordReqBody {
                    records: Some(records),
                };
                let resp = client
                    .bitable()
                    .record
                    .batch_create(base_token, table_id, &body, None, &opt)
                    .await
                    .map_err(map_sdk_error)?;
                let returned = resp.data.map(|data| data.records).unwrap_or_default();
                if returned.len() != chunk.len() {
                    return Err(ApiError::new(
                        ErrorKind::Api,
                        format!(
                            "批量创建返回 {} 条，预期 {} 条",
                            returned.len(),
                            chunk.len()
                        ),
                    ));
                }
                for (action, record) in chunk.iter().zip(returned) {
                    created.push(CreatedRecord {
                        idea_id: action.idea_id.clone(),
                        record_id: record.record_id.unwrap_or_default(),
                        last_modified_ms: record.last_modified_time.unwrap_or(0),
                    });
                }
            }
            Ok(created)
        })
    }

    fn update_records(
        &mut self,
        cfg: &FeishuConfig,
        token: &str,
        actions: &[UpdateAction],
    ) -> Result<Vec<(String, i64)>, ApiError> {
        if actions.is_empty() {
            return Ok(Vec::new());
        }
        let cfg = cfg.clone();
        let opt = user_opt(token);
        self.runtime.block_on(async {
            let client = self.client(&cfg)?;
            let base_token = cfg
                .base_token
                .as_deref()
                .ok_or_else(|| ApiError::new(ErrorKind::Schema, "缺少 base_token"))?;
            let table_id = cfg
                .table_id
                .as_deref()
                .ok_or_else(|| ApiError::new(ErrorKind::Schema, "缺少 table_id"))?;
            let mut updated = Vec::new();
            for chunk in chunks(actions) {
                let records: Vec<_> = chunk
                    .iter()
                    .map(|action| {
                        let mut record = AppTableRecord::default();
                        record.record_id = Some(action.record_id.clone());
                        record.fields = Some(
                            action
                                .fields
                                .clone()
                                .into_iter()
                                .map(|(key, value)| (key, value.into()))
                                .collect(),
                        );
                        record
                    })
                    .collect();
                let body = BatchUpdateRecordReqBody {
                    records: Some(records),
                };
                let resp = client
                    .bitable()
                    .record
                    .batch_update(base_token, table_id, &body, None, &opt)
                    .await
                    .map_err(map_sdk_error)?;
                let returned = resp.data.map(|data| data.records).unwrap_or_default();
                for (index, action) in chunk.iter().enumerate() {
                    let last_modified = returned
                        .get(index)
                        .and_then(|record| record.last_modified_time)
                        .unwrap_or(0);
                    updated.push((action.idea_id.clone(), last_modified));
                }
            }
            Ok(updated)
        })
    }

    fn delete_records(
        &mut self,
        cfg: &FeishuConfig,
        token: &str,
        actions: &[DeleteAction],
    ) -> Result<Vec<String>, ApiError> {
        if actions.is_empty() {
            return Ok(Vec::new());
        }
        let cfg = cfg.clone();
        let opt = user_opt(token);
        self.runtime.block_on(async {
            let client = self.client(&cfg)?;
            let base_token = cfg
                .base_token
                .as_deref()
                .ok_or_else(|| ApiError::new(ErrorKind::Schema, "缺少 base_token"))?;
            let table_id = cfg
                .table_id
                .as_deref()
                .ok_or_else(|| ApiError::new(ErrorKind::Schema, "缺少 table_id"))?;
            let mut deleted = Vec::new();
            for chunk in chunks(actions) {
                let body = BatchDeleteRecordReqBody {
                    records: Some(chunk.iter().map(|a| a.record_id.clone()).collect()),
                };
                match client
                    .bitable()
                    .record
                    .batch_delete(base_token, table_id, &body, &opt)
                    .await
                {
                    Ok(_) => deleted.extend(chunk.iter().map(|a| a.idea_id.clone())),
                    Err(err) => {
                        let message = err.to_string().to_lowercase();
                        if message.contains("not found") || message.contains("1254043") {
                            deleted.extend(chunk.iter().map(|a| a.idea_id.clone()));
                        } else {
                            return Err(map_sdk_error(err));
                        }
                    }
                }
            }
            Ok(deleted)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sdk_runtime_and_client_can_be_constructed_offline() {
        let api = SdkApi::new().unwrap();
        let cfg = FeishuConfig {
            app_id: "cli_test".into(),
            app_secret: "secret".into(),
            ..Default::default()
        };
        assert!(api.client(&cfg).is_ok());
    }

    #[test]
    fn permission_errors_list_missing_scopes() {
        let err: larksuite_oapi_sdk_rs::resp::CodeError = serde_json::from_value(json!({
            "code": 99991679,
            "msg": "Unauthorized",
            "error": {
                "log_id": "log-1",
                "permission_violations": [
                    {"type": "action_privilege_required", "subject": "base:app:create"}
                ]
            }
        }))
        .unwrap();
        let text = describe_code_error(&err);
        assert!(text.contains("base:app:create"), "{text}");
        assert!(text.contains("99991679"), "{text}");
        assert_eq!(classify_message(&text), ErrorKind::Permission);
    }

    #[test]
    fn pagination_stops_without_next_token() {
        assert_eq!(
            advance_page(true, Some("next".into())),
            Some("next".to_string())
        );
        assert_eq!(advance_page(true, None), None);
        assert_eq!(advance_page(true, Some(String::new())), None);
        assert_eq!(advance_page(false, Some("next".into())), None);
    }

    #[test]
    fn batches_are_chunked_at_200() {
        let actions: Vec<u16> = (0..450).collect();
        let sizes: Vec<usize> = chunks(&actions).map(<[u16]>::len).collect();
        assert_eq!(sizes, vec![200, 200, 50]);
    }

    #[test]
    fn token_payload_states_are_classified() {
        let done = parse_token_payload(&json!({
            "access_token": "a",
            "refresh_token": "r",
            "expires_in": 7200,
            "refresh_token_expires_in": 604800
        }));
        assert!(matches!(done, AuthPoll::Done(_)));
        assert!(matches!(
            parse_token_payload(&json!({"error": "authorization_pending"})),
            AuthPoll::Pending
        ));
        assert!(matches!(
            parse_token_payload(&json!({"error": "slow_down"})),
            AuthPoll::SlowDown
        ));
        assert!(matches!(
            parse_token_payload(&json!({"error": "expired_token"})),
            AuthPoll::Expired
        ));
        assert!(matches!(
            parse_token_payload(&json!({"error": "access_denied"})),
            AuthPoll::Denied
        ));
    }
}
