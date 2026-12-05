use std::collections::BTreeMap;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

use chrono::{DateTime, Utc};
use serde::{Deserialize, Serialize};

pub const CONFIG_FILE: &str = "feishu.toml";
pub const AUTH_FILE: &str = "feishu-auth.json";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FeishuConfig {
    #[serde(default)]
    pub app_id: String,
    #[serde(default)]
    pub app_secret: String,
    #[serde(default = "default_brand")]
    pub brand: String,
    #[serde(default)]
    pub base_token: Option<String>,
    #[serde(default)]
    pub table_id: Option<String>,
    /// 逻辑字段 -> 飞书 field_id；建表后写回，改名后仍能定位。
    #[serde(default)]
    pub field_ids: BTreeMap<String, String>,
}

fn default_brand() -> String {
    "feishu".to_string()
}

impl Default for FeishuConfig {
    fn default() -> Self {
        Self {
            app_id: String::new(),
            app_secret: String::new(),
            brand: default_brand(),
            base_token: None,
            table_id: None,
            field_ids: BTreeMap::new(),
        }
    }
}

impl FeishuConfig {
    pub fn configured(&self) -> bool {
        !self.app_id.trim().is_empty() && !self.app_secret.trim().is_empty()
    }

    pub fn connected(&self) -> bool {
        self.base_token.as_deref().is_some_and(|v| !v.is_empty())
            && self.table_id.as_deref().is_some_and(|v| !v.is_empty())
    }

    pub fn path(data_dir: &Path) -> PathBuf {
        data_dir.join(CONFIG_FILE)
    }

    pub fn load(data_dir: &Path) -> Result<Self, String> {
        let path = Self::path(data_dir);
        match fs::read_to_string(&path) {
            Ok(text) => {
                toml::from_str(&text).map_err(|e| format!("解析 {} 失败: {e}", path.display()))
            }
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(err) => Err(format!("读取 {} 失败: {err}", path.display())),
        }
    }

    pub fn save(&self, data_dir: &Path) -> Result<(), String> {
        let path = Self::path(data_dir);
        let text = toml::to_string_pretty(self).map_err(|e| format!("序列化飞书配置失败: {e}"))?;
        write_private(&path, text.as_bytes())
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct FeishuAuth {
    #[serde(default)]
    pub refresh_token: Option<String>,
    #[serde(default)]
    pub refresh_expires_at: Option<DateTime<Utc>>,
    #[serde(default)]
    pub user_name: Option<String>,
}

impl FeishuAuth {
    pub fn path(data_dir: &Path) -> PathBuf {
        data_dir.join(AUTH_FILE)
    }

    pub fn load(data_dir: &Path) -> Result<Self, String> {
        let path = Self::path(data_dir);
        match fs::read(&path) {
            Ok(bytes) => serde_json::from_slice(&bytes)
                .map_err(|e| format!("解析 {} 失败: {e}", path.display())),
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Self::default()),
            Err(err) => Err(format!("读取 {} 失败: {err}", path.display())),
        }
    }

    pub fn refresh_valid(&self, now: DateTime<Utc>) -> bool {
        match (&self.refresh_token, self.refresh_expires_at) {
            (Some(token), Some(at)) if !token.is_empty() => at > now,
            (Some(token), None) if !token.is_empty() => true,
            _ => false,
        }
    }

    pub fn save(&self, data_dir: &Path) -> Result<(), String> {
        let path = Self::path(data_dir);
        let bytes =
            serde_json::to_vec_pretty(self).map_err(|e| format!("序列化飞书凭证失败: {e}"))?;
        write_private(&path, &bytes)
    }
}

fn write_private(path: &Path, data: &[u8]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent).map_err(|e| format!("创建数据目录失败: {e}"))?;
    }
    let tmp = path.with_extension("tmp");
    {
        let mut options = fs::OpenOptions::new();
        options.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options
            .open(&tmp)
            .map_err(|e| format!("写入 {} 失败: {e}", tmp.display()))?;
        file.write_all(data)
            .map_err(|e| format!("写入 {} 失败: {e}", tmp.display()))?;
        file.sync_all()
            .map_err(|e| format!("同步 {} 失败: {e}", tmp.display()))?;
    }
    fs::rename(&tmp, path).map_err(|e| {
        let _ = fs::remove_file(&tmp);
        format!("替换 {} 失败: {e}", path.display())
    })?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(0o600))
            .map_err(|e| format!("设置 {} 权限失败: {e}", path.display()))?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn config_round_trip_and_missing_default() {
        let dir = tempfile::tempdir().unwrap();
        assert!(!FeishuConfig::load(dir.path()).unwrap().configured());

        let cfg = FeishuConfig {
            app_id: "cli_x".into(),
            app_secret: "secret".into(),
            brand: "feishu".into(),
            base_token: Some("base-1".into()),
            table_id: Some("tbl-1".into()),
            field_ids: BTreeMap::from([("title".into(), "fld-1".into())]),
        };
        cfg.save(dir.path()).unwrap();
        let loaded = FeishuConfig::load(dir.path()).unwrap();
        assert!(loaded.configured());
        assert!(loaded.connected());
        assert_eq!(
            loaded.field_ids.get("title").map(String::as_str),
            Some("fld-1")
        );
    }

    #[test]
    fn auth_round_trip_and_expiry() {
        let dir = tempfile::tempdir().unwrap();
        let now = Utc::now();
        let auth = FeishuAuth {
            refresh_token: Some("refresh".into()),
            refresh_expires_at: Some(now + chrono::Duration::days(1)),
            user_name: Some("用户".into()),
        };
        auth.save(dir.path()).unwrap();
        let loaded = FeishuAuth::load(dir.path()).unwrap();
        assert!(loaded.refresh_valid(now));
        assert_eq!(loaded.user_name.as_deref(), Some("用户"));

        let expired = FeishuAuth {
            refresh_token: Some("refresh".into()),
            refresh_expires_at: Some(now - chrono::Duration::seconds(1)),
            user_name: None,
        };
        assert!(!expired.refresh_valid(now));
    }

    #[cfg(unix)]
    #[test]
    fn credential_files_are_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        FeishuConfig::default().save(dir.path()).unwrap();
        FeishuAuth::default().save(dir.path()).unwrap();
        for path in [FeishuConfig::path(dir.path()), FeishuAuth::path(dir.path())] {
            let mode = fs::metadata(&path).unwrap().permissions().mode() & 0o777;
            assert_eq!(mode, 0o600, "{} mode {mode:o}", path.display());
        }
    }
}
