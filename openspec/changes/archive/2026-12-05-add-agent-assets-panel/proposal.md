# Proposal

## Why

`~/.agentctl` 已经集中存放了 AGENTS.md 与 skill 单元，但把其中几项落到新项目仍然要手工 `cp` 并记住目录结构。新项目启动工作台时，正需要一个不离开 TUI 就能挑选项目级资产并复制落地的入口。

## What Changes

- 新增「装备」主视图（第 5 个 Tab），扫描 `~/.agentctl/agentmd/*.md` 与 `~/.agentctl/skills/*/SKILL.md`，列出单元名称、简介与来源路径。
- AGENT.md 单元单选，skill 单元多选；空格切换选择，`c` 把选中项复制到当前工作目录。
- 复制落点固定：选中的 AGENT.md 写成项目根 `AGENTS.md`；选中的 skill 整目录复制到 `.agents/skills/<name>/`。
- 目标已存在时跳过该项并汇总提示，不覆盖任何已有文件。
- 进入装备视图时重新扫描；`r` 在装备视图内重新扫描资产库，其他视图仍保持刷新资讯。
- 数字键从 1-4 扩展为 1-5，Tab 在五个视图间循环；帮助浮层与 `docs/keymap.md` 同步更新。
- 不新增依赖，不修改 `state.json`  schema 与 `workflow.toml` 格式。

## Capabilities

### New Capabilities

- `agent-assets`: 浏览中央资产库中的 AGENT.md 与 skill 单元，按「AGENT.md 单选、skill 多选」的规则复制到当前项目，并处理目标冲突与结果汇总。

### Modified Capabilities

- `workbench-shell`: 主视图导航从四个视图扩展为五个，新增装备视图与数字键 5，Tab 循环范围同步。

## Impact

- `src/app.rs`：Tab 枚举、App 状态、键位分发、进入视图时的扫描与复制入口
- `src/assets.rs`（新增）：资产扫描、简介提取、目录/文件复制与冲突判定
- `src/ui/assets.rs`（新增）、`src/ui/mod.rs`：装备视图渲染与 Tab 注册
- `docs/keymap.md`：补充装备视图与数字键 5
- 测试：`src/assets.rs` 单元测试、`src/ui/mod.rs` 渲染测试、`tests/e2e.rs` 的导航断言
