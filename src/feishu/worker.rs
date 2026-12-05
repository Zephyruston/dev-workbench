use std::path::PathBuf;
use std::sync::mpsc::{Receiver, Sender, channel};
use std::time::{Duration as StdDuration, Instant};

use chrono::{DateTime, Duration, Utc};

use super::client::{
    ApiError, AuthPoll, CreatedRecord, DevicePrompt, ErrorKind, FeishuApi, SdkApi,
};
use super::config::{FeishuAuth, FeishuConfig};
use super::mapping::{FieldDef, RemoteRecord};
use super::sync::Actions;

#[derive(Debug)]
pub enum Command {
    Sync,
    Execute(Actions, usize),
    BeginAuth,
    CancelAuth,
    Shutdown,
}

#[derive(Debug, Clone, Default)]
pub struct ExecReport {
    pub created: Vec<CreatedRecord>,
    pub updated: Vec<(String, i64)>,
    pub deleted: Vec<String>,
    pub errors: Vec<String>,
}

#[derive(Debug, Clone)]
pub enum Event {
    RemoteSnapshot {
        records: Vec<RemoteRecord>,
        fields: Vec<FieldDef>,
    },
    ExecReport(ExecReport),
    SyncDone {
        conflicts: usize,
        error: Option<ApiError>,
    },
    AuthPrompt {
        url: String,
        code: String,
        expires_in: u64,
    },
    AuthDone(Result<(), String>),
    NeedAuth(String),
    Failed(ApiError),
}

pub struct Worker {
    data_dir: PathBuf,
    api: Box<dyn FeishuApi>,
    config: FeishuConfig,
    auth: FeishuAuth,
    access: Option<(String, DateTime<Utc>)>,
    auth_state: Option<AuthState>,
    rx: Receiver<Command>,
    tx: Sender<Event>,
}

struct AuthState {
    prompt: DevicePrompt,
    interval: StdDuration,
    next_poll: Instant,
}

pub fn spawn(data_dir: PathBuf) -> (Sender<Command>, Receiver<Event>) {
    let backend = match SdkApi::new() {
        Ok(api) => Box::new(api) as Box<dyn FeishuApi>,
        Err(err) => {
            let (cmd_tx, _cmd_rx) = channel();
            let (event_tx, event_rx) = channel();
            let _ = event_tx.send(Event::Failed(err));
            return (cmd_tx, event_rx);
        }
    };
    spawn_with_backend(data_dir, backend)
}

pub fn spawn_with_backend(
    data_dir: PathBuf,
    backend: Box<dyn FeishuApi>,
) -> (Sender<Command>, Receiver<Event>) {
    let (cmd_tx, cmd_rx) = channel();
    let (event_tx, event_rx) = channel();
    let config = FeishuConfig::load(&data_dir).unwrap_or_default();
    let auth = FeishuAuth::load(&data_dir).unwrap_or_default();
    let worker = Worker {
        data_dir,
        api: backend,
        config,
        auth,
        access: None,
        auth_state: None,
        rx: cmd_rx,
        tx: event_tx,
    };
    std::thread::Builder::new()
        .name("feishu-sync".into())
        .spawn(move || worker.run())
        .expect("spawn feishu worker");
    (cmd_tx, event_rx)
}

impl Worker {
    fn run(mut self) {
        loop {
            let command = if self.auth_state.is_some() {
                let wait = self
                    .auth_state
                    .as_ref()
                    .map(|state| state.next_poll.saturating_duration_since(Instant::now()))
                    .unwrap_or(StdDuration::from_secs(5));
                match self.rx.recv_timeout(wait) {
                    Ok(command) => command,
                    Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {
                        self.poll_auth();
                        continue;
                    }
                    Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
                }
            } else {
                match self.rx.recv() {
                    Ok(command) => command,
                    Err(_) => break,
                }
            };
            match command {
                Command::Shutdown => break,
                Command::Sync => self.sync(),
                Command::Execute(actions, conflicts) => self.execute(actions, conflicts),
                Command::BeginAuth => self.begin_auth(),
                Command::CancelAuth => {
                    if self.auth_state.take().is_some() {
                        let _ = self.tx.send(Event::AuthDone(Err("已取消授权".into())));
                    }
                }
            }
        }
    }

    fn reload(&mut self) {
        self.config = FeishuConfig::load(&self.data_dir).unwrap_or_default();
        self.auth = FeishuAuth::load(&self.data_dir).unwrap_or_default();
    }

    fn sync(&mut self) {
        self.reload();
        if !self.config.configured() {
            let _ = self.tx.send(Event::NeedAuth(
                "未配置飞书应用，请先填写 feishu.toml".into(),
            ));
            return;
        }
        let token = match self.token() {
            Ok(Some(token)) => token,
            Ok(None) => {
                let _ = self
                    .tx
                    .send(Event::NeedAuth("飞书未授权，请按 b 连接".into()));
                return;
            }
            Err(err) => {
                if err.kind == ErrorKind::Auth {
                    let _ = self
                        .tx
                        .send(Event::NeedAuth(format!("飞书授权已过期：{}", err.message)));
                } else {
                    let _ = self.tx.send(Event::Failed(err));
                }
                return;
            }
        };
        if let Err(err) = self.api.ensure_schema(&mut self.config, &token) {
            let _ = self.tx.send(Event::Failed(err));
            return;
        }
        if let Err(err) = self.config.save(&self.data_dir) {
            let _ = self
                .tx
                .send(Event::Failed(ApiError::new(ErrorKind::Schema, err)));
            return;
        }
        match self.api.list_records(&self.config, &token) {
            Ok((records, fields)) => {
                let _ = self.tx.send(Event::RemoteSnapshot { records, fields });
            }
            Err(err) => {
                if err.kind == ErrorKind::Auth {
                    let _ = self
                        .tx
                        .send(Event::NeedAuth(format!("飞书授权已过期：{}", err.message)));
                } else {
                    let _ = self.tx.send(Event::Failed(err));
                }
            }
        }
    }

    fn execute(&mut self, actions: Actions, conflicts: usize) {
        let token = match self.access.as_ref().map(|(token, _)| token.clone()) {
            Some(token) => token,
            None => {
                let _ = self.tx.send(Event::SyncDone {
                    conflicts,
                    error: Some(ApiError::new(ErrorKind::Auth, "同步令牌已失效")),
                });
                return;
            }
        };
        let mut report = ExecReport::default();
        let mut error: Option<ApiError> = None;

        if !actions.creates.is_empty() {
            match self
                .api
                .create_records(&self.config, &token, &actions.creates)
            {
                Ok(created) => report.created = created,
                Err(err) => error = Some(err),
            }
        }
        if error.is_none() && !actions.updates.is_empty() {
            match self
                .api
                .update_records(&self.config, &token, &actions.updates)
            {
                Ok(updated) => report.updated = updated,
                Err(err) => error = Some(err),
            }
        }
        if error.is_none() && !actions.deletes.is_empty() {
            match self
                .api
                .delete_records(&self.config, &token, &actions.deletes)
            {
                Ok(deleted) => report.deleted = deleted,
                Err(err) => error = Some(err),
            }
        }
        if let Some(err) = &error {
            report.errors.push(err.message.clone());
        }
        let _ = self.tx.send(Event::ExecReport(report));
        let _ = self.tx.send(Event::SyncDone { conflicts, error });
    }

    fn begin_auth(&mut self) {
        self.reload();
        if !self.config.configured() {
            let _ = self.tx.send(Event::AuthDone(Err(
                "未配置飞书应用：请先在 feishu.toml 填写 app_id 与 app_secret".into(),
            )));
            return;
        }
        match self.api.begin_auth(&self.config) {
            Ok(prompt) => {
                let _ = self.tx.send(Event::AuthPrompt {
                    url: prompt.verification_uri.clone(),
                    code: prompt.user_code.clone(),
                    expires_in: prompt.expires_in_secs,
                });
                let interval = StdDuration::from_secs(prompt.interval_secs.max(1));
                self.auth_state = Some(AuthState {
                    prompt,
                    interval,
                    next_poll: Instant::now(),
                });
            }
            Err(err) => {
                let _ = self.tx.send(Event::AuthDone(Err(err.message)));
            }
        }
    }

    fn poll_auth(&mut self) {
        let Some(state) = self.auth_state.as_mut() else {
            return;
        };
        let result = self.api.poll_auth(&self.config, &state.prompt);
        match result {
            AuthPoll::Pending => {
                state.next_poll = Instant::now() + state.interval;
            }
            AuthPoll::SlowDown => {
                state.interval =
                    (state.interval + StdDuration::from_secs(5)).min(StdDuration::from_secs(60));
                state.next_poll = Instant::now() + state.interval;
            }
            AuthPoll::Done(tokens) => {
                self.auth_state = None;
                self.access = Some((
                    tokens.access_token,
                    Utc::now() + Duration::seconds(tokens.expires_in_secs.max(60)),
                ));
                let now = Utc::now();
                self.auth.refresh_token = tokens.refresh_token;
                self.auth.refresh_expires_at = tokens
                    .refresh_expires_in_secs
                    .map(|seconds| now + Duration::seconds(seconds.max(60)));
                if let Err(err) = self.auth.save(&self.data_dir) {
                    let _ = self.tx.send(Event::AuthDone(Err(err)));
                } else {
                    let _ = self.tx.send(Event::AuthDone(Ok(())));
                }
            }
            AuthPoll::Expired => {
                self.auth_state = None;
                let _ = self
                    .tx
                    .send(Event::AuthDone(Err("用户码已过期，请重新发起授权".into())));
            }
            AuthPoll::Denied => {
                self.auth_state = None;
                let _ = self
                    .tx
                    .send(Event::AuthDone(Err("飞书拒绝了授权请求".into())));
            }
            AuthPoll::Failed(err) => {
                self.auth_state = None;
                let _ = self.tx.send(Event::AuthDone(Err(err.message)));
            }
        }
    }

    fn token(&mut self) -> Result<Option<String>, ApiError> {
        let now = Utc::now();
        if let Some((token, expires_at)) = &self.access
            && *expires_at > now + Duration::seconds(60)
        {
            return Ok(Some(token.clone()));
        }
        if !self.auth.refresh_valid(now) {
            return Ok(None);
        }
        let refresh = self
            .auth
            .refresh_token
            .clone()
            .ok_or_else(|| ApiError::new(ErrorKind::Auth, "缺少 refresh token"))?;
        let tokens = self.api.refresh(&self.config, &refresh)?;
        let expires_at = now + Duration::seconds(tokens.expires_in_secs.max(60));
        let access = tokens.access_token.clone();
        self.access = Some((access.clone(), expires_at));
        if let Some(new_refresh) = tokens.refresh_token {
            self.auth.refresh_token = Some(new_refresh);
        }
        self.auth.refresh_expires_at = tokens
            .refresh_expires_in_secs
            .map(|seconds| now + Duration::seconds(seconds.max(60)))
            .or(self.auth.refresh_expires_at);
        self.auth
            .save(&self.data_dir)
            .map_err(|err| ApiError::new(ErrorKind::Auth, err))?;
        Ok(Some(access))
    }
}

/// 兼容测试和未来的非阻塞轮询：尝试取一个事件而不等待。
pub fn try_recv(rx: &Receiver<Event>) -> Option<Event> {
    rx.try_recv().ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::feishu::client::{AuthTokens, CreatedRecord};
    use crate::feishu::mapping::FieldDef;
    use crate::feishu::sync::CreateAction;
    use std::sync::mpsc::Receiver;

    struct FakeApi {
        poll: AuthPoll,
        refresh_error: Option<ApiError>,
        records: Vec<RemoteRecord>,
    }

    impl FeishuApi for FakeApi {
        fn begin_auth(&mut self, _cfg: &FeishuConfig) -> Result<DevicePrompt, ApiError> {
            Ok(DevicePrompt {
                verification_uri: "https://example.test/device".into(),
                user_code: "ABCD-EFGH".into(),
                device_code: "device-code".into(),
                interval_secs: 1,
                expires_in_secs: 240,
            })
        }

        fn poll_auth(&mut self, _cfg: &FeishuConfig, _prompt: &DevicePrompt) -> AuthPoll {
            self.poll.clone()
        }

        fn refresh(
            &mut self,
            _cfg: &FeishuConfig,
            _refresh_token: &str,
        ) -> Result<AuthTokens, ApiError> {
            if let Some(err) = &self.refresh_error {
                return Err(err.clone());
            }
            Ok(AuthTokens {
                access_token: "access".into(),
                refresh_token: Some("refresh-2".into()),
                expires_in_secs: 7200,
                refresh_expires_in_secs: Some(604800),
            })
        }

        fn ensure_schema(&mut self, _cfg: &mut FeishuConfig, _token: &str) -> Result<(), ApiError> {
            Ok(())
        }

        fn list_records(
            &mut self,
            _cfg: &FeishuConfig,
            _token: &str,
        ) -> Result<(Vec<RemoteRecord>, Vec<FieldDef>), ApiError> {
            Ok((self.records.clone(), Vec::new()))
        }

        fn create_records(
            &mut self,
            _cfg: &FeishuConfig,
            _token: &str,
            actions: &[CreateAction],
        ) -> Result<Vec<CreatedRecord>, ApiError> {
            Ok(actions
                .iter()
                .map(|action| CreatedRecord {
                    idea_id: action.idea_id.clone(),
                    record_id: "rec-new".into(),
                    last_modified_ms: 99,
                })
                .collect())
        }

        fn update_records(
            &mut self,
            _cfg: &FeishuConfig,
            _token: &str,
            actions: &[crate::feishu::sync::UpdateAction],
        ) -> Result<Vec<(String, i64)>, ApiError> {
            Ok(actions
                .iter()
                .map(|action| (action.idea_id.clone(), 100))
                .collect())
        }

        fn delete_records(
            &mut self,
            _cfg: &FeishuConfig,
            _token: &str,
            actions: &[crate::feishu::sync::DeleteAction],
        ) -> Result<Vec<String>, ApiError> {
            Ok(actions
                .iter()
                .map(|action| action.idea_id.clone())
                .collect())
        }
    }

    fn setup(with_auth: bool) -> (tempfile::TempDir, Sender<Command>, Receiver<Event>) {
        let dir = tempfile::tempdir().unwrap();
        FeishuConfig {
            app_id: "cli_test".into(),
            app_secret: "secret".into(),
            base_token: Some("base".into()),
            table_id: Some("tbl".into()),
            ..Default::default()
        }
        .save(dir.path())
        .unwrap();
        if with_auth {
            FeishuAuth {
                refresh_token: Some("refresh".into()),
                refresh_expires_at: Some(Utc::now() + Duration::days(1)),
                user_name: None,
            }
            .save(dir.path())
            .unwrap();
        }
        let api = Box::new(FakeApi {
            poll: AuthPoll::Pending,
            refresh_error: None,
            records: Vec::new(),
        });
        let (tx, rx) = spawn_with_backend(dir.path().to_path_buf(), api);
        (dir, tx, rx)
    }

    fn recv(rx: &Receiver<Event>) -> Event {
        rx.recv_timeout(StdDuration::from_secs(5))
            .expect("worker event")
    }

    #[test]
    fn sync_emits_snapshot_exec_and_done_in_order() {
        let (_dir, tx, rx) = setup(true);
        tx.send(Command::Sync).unwrap();
        assert!(matches!(recv(&rx), Event::RemoteSnapshot { .. }));
        tx.send(Command::Execute(Actions::default(), 0)).unwrap();
        assert!(matches!(recv(&rx), Event::ExecReport(_)));
        match recv(&rx) {
            Event::SyncDone { conflicts, error } => {
                assert_eq!(conflicts, 0);
                assert!(error.is_none());
            }
            other => panic!("unexpected {other:?}"),
        }
        tx.send(Command::Shutdown).unwrap();
    }

    #[test]
    fn sync_without_auth_asks_for_login() {
        let (_dir, tx, rx) = setup(false);
        tx.send(Command::Sync).unwrap();
        assert!(matches!(recv(&rx), Event::NeedAuth(_)));
        tx.send(Command::Shutdown).unwrap();
    }

    #[test]
    fn refresh_failure_is_reported_as_need_auth() {
        let dir = tempfile::tempdir().unwrap();
        FeishuConfig {
            app_id: "cli".into(),
            app_secret: "sec".into(),
            ..Default::default()
        }
        .save(dir.path())
        .unwrap();
        FeishuAuth {
            refresh_token: Some("refresh".into()),
            refresh_expires_at: Some(Utc::now() + Duration::days(1)),
            user_name: None,
        }
        .save(dir.path())
        .unwrap();
        let api = Box::new(FakeApi {
            poll: AuthPoll::Pending,
            refresh_error: Some(ApiError::new(ErrorKind::Auth, "expired")),
            records: Vec::new(),
        });
        let (tx, rx) = spawn_with_backend(dir.path().to_path_buf(), api);
        tx.send(Command::Sync).unwrap();
        assert!(matches!(recv(&rx), Event::NeedAuth(_)));
        tx.send(Command::Shutdown).unwrap();
    }

    #[test]
    fn auth_prompt_success_and_cancel() {
        let dir = tempfile::tempdir().unwrap();
        FeishuConfig {
            app_id: "cli".into(),
            app_secret: "sec".into(),
            ..Default::default()
        }
        .save(dir.path())
        .unwrap();
        let api = Box::new(FakeApi {
            poll: AuthPoll::Done(AuthTokens {
                access_token: "access".into(),
                refresh_token: Some("refresh".into()),
                expires_in_secs: 7200,
                refresh_expires_in_secs: Some(604800),
            }),
            refresh_error: None,
            records: Vec::new(),
        });
        let (tx, rx) = spawn_with_backend(dir.path().to_path_buf(), api);
        tx.send(Command::BeginAuth).unwrap();
        match recv(&rx) {
            Event::AuthPrompt { code, .. } => assert_eq!(code, "ABCD-EFGH"),
            other => panic!("unexpected {other:?}"),
        }
        assert!(matches!(recv(&rx), Event::AuthDone(Ok(()))));
        tx.send(Command::Shutdown).unwrap();
    }

    #[test]
    fn auth_can_be_cancelled() {
        let (_dir, tx, rx) = setup(true);
        tx.send(Command::BeginAuth).unwrap();
        assert!(matches!(recv(&rx), Event::AuthPrompt { .. }));
        tx.send(Command::CancelAuth).unwrap();
        assert!(matches!(recv(&rx), Event::AuthDone(Err(_))));
        tx.send(Command::Shutdown).unwrap();
    }

    #[test]
    fn auth_expired_reports_error() {
        let dir = tempfile::tempdir().unwrap();
        FeishuConfig {
            app_id: "cli".into(),
            app_secret: "sec".into(),
            ..Default::default()
        }
        .save(dir.path())
        .unwrap();
        let api = Box::new(FakeApi {
            poll: AuthPoll::Expired,
            refresh_error: None,
            records: Vec::new(),
        });
        let (tx, rx) = spawn_with_backend(dir.path().to_path_buf(), api);
        tx.send(Command::BeginAuth).unwrap();
        assert!(matches!(recv(&rx), Event::AuthPrompt { .. }));
        match recv(&rx) {
            Event::AuthDone(Err(message)) => assert!(message.contains("过期")),
            other => panic!("unexpected {other:?}"),
        }
        tx.send(Command::Shutdown).unwrap();
    }
}
