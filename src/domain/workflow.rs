use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

pub const DEFAULT_WORKFLOW: &str = include_str!("../../assets/workflow.toml");

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WorkflowStage {
    pub id: String,
    pub name: String,
    pub purpose: String,
    #[serde(default)]
    pub tools: Vec<String>,
    #[serde(default)]
    pub skills: Vec<String>,
    #[serde(default)]
    pub manages: Vec<String>,
    pub exit: String,
}

#[derive(Debug, Deserialize)]
struct WorkflowFile {
    stages: Vec<WorkflowStage>,
}

pub fn default_stages() -> Vec<WorkflowStage> {
    toml::from_str::<WorkflowFile>(DEFAULT_WORKFLOW)
        .expect("bundled workflow.toml is valid")
        .stages
}

pub fn load_override(path: &Path) -> Result<Vec<WorkflowStage>, String> {
    let text = fs::read_to_string(path).map_err(|e| format!("读取流程配置失败: {e}"))?;
    let file: WorkflowFile = toml::from_str(&text).map_err(|e| format!("解析流程配置失败: {e}"))?;
    validate(&file.stages)?;
    Ok(file.stages)
}

pub fn validate(stages: &[WorkflowStage]) -> Result<(), String> {
    if stages.is_empty() {
        return Err("流程配置至少需要一个阶段".to_string());
    }
    let mut seen = std::collections::HashSet::new();
    for stage in stages {
        if stage.id.trim().is_empty() || stage.name.trim().is_empty() {
            return Err("阶段的 id 与 name 不能为空".to_string());
        }
        if !seen.insert(stage.id.as_str()) {
            return Err(format!("阶段 id 重复: {}", stage.id));
        }
    }
    Ok(())
}

pub fn stage_name<'a>(stages: &'a [WorkflowStage], id: &'a str) -> &'a str {
    stages
        .iter()
        .find(|s| s.id == id)
        .map(|s| s.name.as_str())
        .unwrap_or(id)
}

pub fn stage_index(stages: &[WorkflowStage], id: &str) -> Option<usize> {
    stages.iter().position(|s| s.id == id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_has_seven_stages_in_order() {
        let stages = default_stages();
        let ids: Vec<&str> = stages.iter().map(|s| s.id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                "stocktake",
                "capture",
                "triage",
                "plan",
                "execute",
                "verify",
                "archive"
            ]
        );
        assert!(
            stages
                .iter()
                .all(|s| !s.purpose.is_empty() && !s.exit.is_empty())
        );
    }

    #[test]
    fn valid_override_loads() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workflow.toml");
        fs::write(
            &path,
            r#"
[[stages]]
id = "capture"
name = "捕获"
purpose = "记录想法"
exit = "已记录"
"#,
        )
        .unwrap();
        let stages = load_override(&path).unwrap();
        assert_eq!(stages.len(), 1);
        assert_eq!(stages[0].name, "捕获");
        assert!(stages[0].tools.is_empty());
    }

    #[test]
    fn duplicate_ids_are_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workflow.toml");
        fs::write(
            &path,
            r#"
[[stages]]
id = "a"
name = "A"
purpose = "p"
exit = "e"

[[stages]]
id = "a"
name = "B"
purpose = "p"
exit = "e"
"#,
        )
        .unwrap();
        assert!(load_override(&path).is_err());
    }

    #[test]
    fn missing_required_field_is_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("workflow.toml");
        fs::write(
            &path,
            r#"
[[stages]]
id = "a"
name = "A"
purpose = "p"
"#,
        )
        .unwrap();
        assert!(load_override(&path).is_err());
    }
}
