use std::collections::BTreeSet;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssetKind {
    AgentMd,
    Skill,
}

impl AssetKind {
    pub fn label(self) -> &'static str {
        match self {
            AssetKind::AgentMd => "AGENT.md",
            AssetKind::Skill => "skill",
        }
    }
}

#[derive(Debug, Clone)]
pub struct AssetUnit {
    pub name: String,
    pub kind: AssetKind,
    pub source: PathBuf,
    pub summary: Option<String>,
}

#[derive(Debug, Clone, Default)]
pub struct CopyReport {
    pub copied: Vec<String>,
    pub skipped: Vec<(String, String)>,
    pub failed: Vec<(String, String)>,
}

impl CopyReport {
    pub fn summary(&self) -> String {
        format!(
            "复制完成：{} 成功 / {} 跳过 / {} 失败",
            self.copied.len(),
            self.skipped.len(),
            self.failed.len()
        )
    }

    pub fn details(&self) -> Vec<String> {
        let mut lines = Vec::new();
        for (name, reason) in &self.skipped {
            lines.push(format!("跳过 {name}：{reason}"));
        }
        for (name, reason) in &self.failed {
            lines.push(format!("失败 {name}：{reason}"));
        }
        lines
    }
}

pub fn default_store() -> PathBuf {
    dirs::home_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join(".agentctl")
}

pub fn scan_store(root: &Path) -> Vec<AssetUnit> {
    let mut units = Vec::new();

    if let Ok(entries) = fs::read_dir(root.join("agentmd")) {
        let mut found = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_file()
                || !path
                    .extension()
                    .is_some_and(|ext| ext.eq_ignore_ascii_case("md"))
            {
                continue;
            }
            let Some(name) = path
                .file_stem()
                .and_then(|name| name.to_str())
                .map(str::to_string)
            else {
                continue;
            };
            let summary = read_agentmd_summary(&path);
            found.push(AssetUnit {
                name,
                kind: AssetKind::AgentMd,
                source: path,
                summary,
            });
        }
        found.sort_by(|a, b| a.name.cmp(&b.name));
        units.extend(found);
    }

    if let Ok(entries) = fs::read_dir(root.join("skills")) {
        let mut found = Vec::new();
        for entry in entries.flatten() {
            let path = entry.path();
            if !path.is_dir() || !path.join("SKILL.md").is_file() {
                continue;
            }
            let Some(name) = path
                .file_name()
                .and_then(|name| name.to_str())
                .map(str::to_string)
            else {
                continue;
            };
            let summary = read_skill_summary(&path.join("SKILL.md"));
            found.push(AssetUnit {
                name,
                kind: AssetKind::Skill,
                source: path,
                summary,
            });
        }
        found.sort_by(|a, b| a.name.cmp(&b.name));
        units.extend(found);
    }

    units
}

pub fn target_path(project_dir: &Path, unit: &AssetUnit) -> PathBuf {
    match unit.kind {
        AssetKind::AgentMd => project_dir.join("AGENTS.md"),
        AssetKind::Skill => project_dir.join(".agents").join("skills").join(&unit.name),
    }
}

pub fn copy_selected(
    project_dir: &Path,
    units: &[AssetUnit],
    agentmd: Option<&str>,
    skills: &BTreeSet<String>,
) -> CopyReport {
    let mut report = CopyReport::default();

    if let Some(name) = agentmd {
        match units
            .iter()
            .find(|unit| unit.kind == AssetKind::AgentMd && unit.name == name)
        {
            Some(unit) => copy_agentmd(project_dir, unit, &mut report),
            None => report
                .failed
                .push((name.to_string(), "资产不存在".to_string())),
        }
    }

    for name in skills {
        match units
            .iter()
            .find(|unit| unit.kind == AssetKind::Skill && &unit.name == name)
        {
            Some(unit) => copy_skill(project_dir, unit, &mut report),
            None => report.failed.push((name.clone(), "资产不存在".to_string())),
        }
    }

    report
}

fn copy_agentmd(project_dir: &Path, unit: &AssetUnit, report: &mut CopyReport) {
    let target = target_path(project_dir, unit);
    if target.exists() {
        report
            .skipped
            .push((unit.name.clone(), "AGENTS.md 已存在".to_string()));
        return;
    }

    let mut source = match File::open(&unit.source) {
        Ok(file) => file,
        Err(err) => {
            report.failed.push((unit.name.clone(), err.to_string()));
            return;
        }
    };
    let mut target_file = match OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&target)
    {
        Ok(file) => file,
        Err(err) if err.kind() == io::ErrorKind::AlreadyExists => {
            report
                .skipped
                .push((unit.name.clone(), "AGENTS.md 已存在".to_string()));
            return;
        }
        Err(err) => {
            report.failed.push((unit.name.clone(), err.to_string()));
            return;
        }
    };

    if let Err(err) = io::copy(&mut source, &mut target_file).and_then(|_| target_file.flush()) {
        drop(target_file);
        let _ = fs::remove_file(&target);
        report.failed.push((unit.name.clone(), err.to_string()));
    } else {
        report.copied.push(unit.name.clone());
    }
}

fn copy_skill(project_dir: &Path, unit: &AssetUnit, report: &mut CopyReport) {
    let target = target_path(project_dir, unit);
    if target.exists() {
        report
            .skipped
            .push((unit.name.clone(), "目标已存在".to_string()));
        return;
    }

    let skills_dir = project_dir.join(".agents").join("skills");
    if let Err(err) = fs::create_dir_all(&skills_dir) {
        report.failed.push((unit.name.clone(), err.to_string()));
        return;
    }

    let staging = skills_dir.join(format!(".tmp-{}-{}", unit.name, std::process::id()));
    if staging.exists()
        && let Err(err) = fs::remove_dir_all(&staging)
    {
        report
            .failed
            .push((unit.name.clone(), format!("清理临时目录失败：{err}")));
        return;
    }

    match copy_tree(&unit.source, &staging) {
        Ok(()) => match fs::rename(&staging, &target) {
            Ok(()) => report.copied.push(unit.name.clone()),
            Err(err) => {
                let _ = fs::remove_dir_all(&staging);
                if matches!(
                    err.kind(),
                    io::ErrorKind::AlreadyExists | io::ErrorKind::DirectoryNotEmpty
                ) {
                    report
                        .skipped
                        .push((unit.name.clone(), "目标已存在".to_string()));
                } else {
                    report.failed.push((unit.name.clone(), err.to_string()));
                }
            }
        },
        Err(err) => {
            let _ = fs::remove_dir_all(&staging);
            report.failed.push((unit.name.clone(), err.to_string()));
        }
    }
}

fn copy_tree(source: &Path, target: &Path) -> io::Result<()> {
    fs::create_dir_all(target)?;
    for entry in fs::read_dir(source)? {
        let entry = entry?;
        let file_type = entry.file_type()?;
        let destination = target.join(entry.file_name());
        if file_type.is_symlink() {
            return Err(io::Error::other(format!(
                "包含符号链接：{}",
                entry.path().display()
            )));
        }
        if file_type.is_dir() {
            copy_tree(&entry.path(), &destination)?;
        } else if file_type.is_file() {
            fs::copy(entry.path(), &destination)?;
        } else {
            return Err(io::Error::other(format!(
                "不支持的文件类型：{}",
                entry.path().display()
            )));
        }
    }
    Ok(())
}

fn read_agentmd_summary(path: &Path) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    text.lines().find_map(|line| {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed == "---" || trimmed.starts_with("```") {
            return None;
        }
        let cleaned = trimmed.trim_start_matches('#').trim_start();
        let cleaned = cleaned.trim_start_matches(['-', '*', '>']).trim_start();
        let cleaned = strip_ordered_marker(cleaned).trim();
        if cleaned.is_empty() {
            None
        } else {
            Some(cleaned.to_string())
        }
    })
}

fn strip_ordered_marker(text: &str) -> &str {
    let digits = text.chars().take_while(|ch| ch.is_ascii_digit()).count();
    if digits == 0 {
        return text;
    }
    let rest = &text[digits..];
    match rest.strip_prefix('.').or_else(|| rest.strip_prefix(')')) {
        Some(rest) => rest.trim_start(),
        None => text,
    }
}

fn read_skill_summary(path: &Path) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    let mut lines = text.lines().peekable();
    if lines.next().is_none_or(|line| line.trim() != "---") {
        return None;
    }
    while let Some(line) = lines.next() {
        let trimmed = line.trim();
        if trimmed == "---" {
            break;
        }
        let Some(value) = trimmed.strip_prefix("description:") else {
            continue;
        };
        let value = value.trim();
        if matches!(value, ">" | ">-" | "|" | "|-") {
            let mut parts = Vec::new();
            while let Some(next) = lines.peek() {
                if !next.starts_with(|ch: char| ch.is_whitespace()) {
                    break;
                }
                let part = next.trim();
                if !part.is_empty() {
                    parts.push(part.to_string());
                }
                lines.next();
            }
            let joined = parts.join(" ");
            return (!joined.is_empty()).then_some(joined);
        }
        let value = unquote(value);
        return (!value.is_empty()).then(|| value.to_string());
    }
    None
}

fn unquote(value: &str) -> &str {
    for quote in ['"', '\''] {
        if let Some(inner) = value
            .strip_prefix(quote)
            .and_then(|value| value.strip_suffix(quote))
        {
            return inner;
        }
    }
    value
}

#[cfg(test)]
mod tests {
    use super::*;
    use tempfile::tempdir;

    fn write(path: &Path, content: &str) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).unwrap();
        }
        fs::write(path, content).unwrap();
    }

    fn names(units: &[AssetUnit]) -> Vec<&str> {
        units.iter().map(|unit| unit.name.as_str()).collect()
    }

    #[test]
    fn scan_missing_store_is_empty() {
        let dir = tempdir().unwrap();
        assert!(scan_store(&dir.path().join("missing")).is_empty());
    }

    #[test]
    fn scan_lists_agentmd_and_valid_skills_sorted() {
        let dir = tempdir().unwrap();
        let root = dir.path();
        write(&root.join("agentmd/zeta.md"), "zeta body");
        write(&root.join("agentmd/alpha.md"), "alpha body");
        write(&root.join("agentmd/ignore.txt"), "not a unit");
        write(&root.join("skills/beta/SKILL.md"), "---\nname: beta\n---\n");
        write(
            &root.join("skills/alpha/SKILL.md"),
            "---\nname: alpha\n---\n",
        );
        fs::create_dir_all(root.join("skills/not-a-skill")).unwrap();

        let units = scan_store(root);
        assert_eq!(names(&units), vec!["alpha", "zeta", "alpha", "beta"]);
        assert_eq!(units[0].kind, AssetKind::AgentMd);
        assert_eq!(units[2].kind, AssetKind::Skill);
        assert!(!units.iter().any(|unit| unit.name == "ignore"));
        assert!(!units.iter().any(|unit| unit.name == "not-a-skill"));
    }

    #[test]
    fn skill_summary_reads_quoted_description() {
        let dir = tempdir().unwrap();
        let skil_md = dir.path().join("skills/demo/SKILL.md");
        write(
            &skil_md,
            "---\nname: demo\ndescription: \"一段带引号的说明\"\n---\n# Demo\n",
        );
        assert_eq!(
            read_skill_summary(&skil_md).as_deref(),
            Some("一段带引号的说明")
        );
    }

    #[test]
    fn skill_summary_without_description_is_none() {
        let dir = tempdir().unwrap();
        let skil_md = dir.path().join("skills/demo/SKILL.md");
        write(&skil_md, "---\nname: demo\n---\n# Demo\n");
        assert!(read_skill_summary(&skil_md).is_none());
    }

    #[test]
    fn agentmd_summary_strips_heading_and_list_markers() {
        let dir = tempdir().unwrap();
        let heading = dir.path().join("heading.md");
        write(&heading, "# 标题\n正文\n");
        assert_eq!(read_agentmd_summary(&heading).as_deref(), Some("标题"));

        let listed = dir.path().join("listed.md");
        write(&listed, "\n\n1. 与用户中文对话\n2. 使用 fd\n");
        assert_eq!(
            read_agentmd_summary(&listed).as_deref(),
            Some("与用户中文对话")
        );

        let empty = dir.path().join("empty.md");
        write(&empty, "---\n---\n");
        assert!(read_agentmd_summary(&empty).is_none());
    }

    fn asset(name: &str, kind: AssetKind, source: PathBuf) -> AssetUnit {
        AssetUnit {
            name: name.to_string(),
            kind,
            source,
            summary: None,
        }
    }

    #[test]
    fn copy_agentmd_creates_agents_md() {
        let dir = tempdir().unwrap();
        let source = dir.path().join("store/agentmd/one.md");
        write(&source, "agent body");
        let units = vec![asset("one", AssetKind::AgentMd, source)];
        let project = dir.path().join("project");
        fs::create_dir_all(&project).unwrap();

        let report = copy_selected(&project, &units, Some("one"), &BTreeSet::new());

        assert_eq!(report.copied, vec!["one"]);
        assert!(report.skipped.is_empty());
        assert!(report.failed.is_empty());
        assert_eq!(
            fs::read_to_string(project.join("AGENTS.md")).unwrap(),
            "agent body"
        );
    }

    #[test]
    fn agentmd_write_failure_leaves_no_partial_file() {
        let dir = tempdir().unwrap();
        let source = dir.path().join("store/agentmd/one.md");
        fs::create_dir_all(&source).unwrap();
        let units = vec![asset("one", AssetKind::AgentMd, source)];
        let project = dir.path().join("project");
        fs::create_dir_all(&project).unwrap();

        let report = copy_selected(&project, &units, Some("one"), &BTreeSet::new());

        assert!(report.copied.is_empty());
        assert_eq!(report.failed.len(), 1);
        assert!(!project.join("AGENTS.md").exists());
    }

    #[test]
    fn copy_agentmd_skips_existing_without_touching() {
        let dir = tempdir().unwrap();
        let source = dir.path().join("store/agentmd/one.md");
        write(&source, "new body");
        let units = vec![asset("one", AssetKind::AgentMd, source)];
        let project = dir.path().join("project");
        fs::create_dir_all(&project).unwrap();
        fs::write(project.join("AGENTS.md"), "keep me").unwrap();

        let report = copy_selected(&project, &units, Some("one"), &BTreeSet::new());

        assert!(report.copied.is_empty());
        assert_eq!(report.skipped.len(), 1);
        assert_eq!(report.skipped[0].0, "one");
        assert_eq!(
            fs::read_to_string(project.join("AGENTS.md")).unwrap(),
            "keep me"
        );
    }

    #[test]
    fn copy_skill_copies_full_tree() {
        let dir = tempdir().unwrap();
        let source = dir.path().join("store/skills/alpha");
        write(&source.join("SKILL.md"), "skill body");
        write(&source.join("assets/note.txt"), "asset");
        write(&source.join("references/ref.md"), "reference");
        write(&source.join("scripts/run.sh"), "echo run");
        let units = vec![asset("alpha", AssetKind::Skill, source)];
        let project = dir.path().join("project");
        fs::create_dir_all(&project).unwrap();
        let mut skills = BTreeSet::new();
        skills.insert("alpha".to_string());

        let report = copy_selected(&project, &units, None, &skills);

        assert_eq!(report.copied, vec!["alpha"]);
        let target = project.join(".agents/skills/alpha");
        assert_eq!(
            fs::read_to_string(target.join("SKILL.md")).unwrap(),
            "skill body"
        );
        assert_eq!(
            fs::read_to_string(target.join("assets/note.txt")).unwrap(),
            "asset"
        );
        assert_eq!(
            fs::read_to_string(target.join("references/ref.md")).unwrap(),
            "reference"
        );
        assert_eq!(
            fs::read_to_string(target.join("scripts/run.sh")).unwrap(),
            "echo run"
        );
    }

    #[test]
    fn copy_skill_skips_existing_target() {
        let dir = tempdir().unwrap();
        let source = dir.path().join("store/skills/alpha");
        write(&source.join("SKILL.md"), "new");
        let units = vec![asset("alpha", AssetKind::Skill, source)];
        let project = dir.path().join("project");
        let existing = project.join(".agents/skills/alpha");
        fs::create_dir_all(&existing).unwrap();
        fs::write(existing.join("SKILL.md"), "keep").unwrap();
        let mut skills = BTreeSet::new();
        skills.insert("alpha".to_string());

        let report = copy_selected(&project, &units, None, &skills);

        assert!(report.copied.is_empty());
        assert_eq!(report.skipped.len(), 1);
        assert_eq!(report.skipped[0].0, "alpha");
        assert_eq!(
            fs::read_to_string(existing.join("SKILL.md")).unwrap(),
            "keep"
        );
    }

    #[test]
    fn agents_file_blocks_skills_but_agentmd_still_copies() {
        let dir = tempdir().unwrap();
        let agent_source = dir.path().join("store/agentmd/one.md");
        let skill_source = dir.path().join("store/skills/alpha");
        write(&agent_source, "agent");
        write(&skill_source.join("SKILL.md"), "skill");
        let units = vec![
            asset("one", AssetKind::AgentMd, agent_source),
            asset("alpha", AssetKind::Skill, skill_source),
        ];
        let project = dir.path().join("project");
        fs::create_dir_all(&project).unwrap();
        fs::write(project.join(".agents"), "not a directory").unwrap();
        let mut skills = BTreeSet::new();
        skills.insert("alpha".to_string());

        let report = copy_selected(&project, &units, Some("one"), &skills);

        assert_eq!(report.copied, vec!["one"]);
        assert_eq!(report.failed.len(), 1);
        assert_eq!(report.failed[0].0, "alpha");
        assert_eq!(
            fs::read_to_string(project.join("AGENTS.md")).unwrap(),
            "agent"
        );
        assert!(!project.join(".agents/skills/alpha").exists());
    }

    #[cfg(unix)]
    #[test]
    fn skill_with_symlink_fails_without_partial_target() {
        use std::os::unix::fs::symlink;

        let dir = tempdir().unwrap();
        let source = dir.path().join("store/skills/alpha");
        write(&source.join("SKILL.md"), "skill");
        symlink("SKILL.md", source.join("link.md")).unwrap();
        let units = vec![asset("alpha", AssetKind::Skill, source)];
        let project = dir.path().join("project");
        fs::create_dir_all(&project).unwrap();
        let mut skills = BTreeSet::new();
        skills.insert("alpha".to_string());

        let report = copy_selected(&project, &units, None, &skills);

        assert!(report.copied.is_empty());
        assert_eq!(report.failed.len(), 1);
        assert_eq!(report.failed[0].0, "alpha");
        assert!(!project.join(".agents/skills/alpha").exists());
    }

    #[test]
    fn copy_mixed_results_lists_every_item() {
        let dir = tempdir().unwrap();
        let agent_source = dir.path().join("store/agentmd/one.md");
        let skill_source = dir.path().join("store/skills/alpha");
        let broken_source = dir.path().join("store/skills/broken-is-file");
        write(&agent_source, "agent");
        write(&skill_source.join("SKILL.md"), "skill");
        write(&broken_source, "not a directory");
        let units = vec![
            asset("one", AssetKind::AgentMd, agent_source),
            asset("alpha", AssetKind::Skill, skill_source),
            asset("broken", AssetKind::Skill, broken_source),
        ];
        let project = dir.path().join("project");
        let existing = project.join(".agents/skills/alpha");
        fs::create_dir_all(&existing).unwrap();
        let mut skills = BTreeSet::new();
        skills.insert("alpha".to_string());
        skills.insert("broken".to_string());

        let report = copy_selected(&project, &units, Some("one"), &skills);

        assert_eq!(report.copied, vec!["one"]);
        assert_eq!(report.skipped.len(), 1);
        assert_eq!(report.skipped[0].0, "alpha");
        assert_eq!(report.failed.len(), 1);
        assert_eq!(report.failed[0].0, "broken");
        assert_eq!(report.summary(), "复制完成：1 成功 / 1 跳过 / 1 失败");
        let details = report.details();
        assert_eq!(details.len(), 2);
        assert!(details[0].starts_with("跳过 alpha"));
        assert!(details[1].starts_with("失败 broken"));
    }

    #[test]
    fn copy_report_counts_and_lists_names() {
        let report = CopyReport {
            copied: vec!["a".into()],
            skipped: vec![("b".into(), "exists".into())],
            failed: vec![("c".into(), "io".into())],
        };
        assert_eq!(report.summary(), "复制完成：1 成功 / 1 跳过 / 1 失败");
        assert_eq!(
            report.details(),
            vec!["跳过 b：exists".to_string(), "失败 c：io".to_string()]
        );
    }
}
