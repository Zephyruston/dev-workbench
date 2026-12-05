# Tasks

## 1. 资产扫描与简介

- [x] 1.1 新增 `src/assets.rs`，定义 `AssetKind`、`AssetUnit`、扫描结果类型，并实现 `~/.agentctl/agentmd` 与 `~/.agentctl/skills` 的扫描（只收 `.md` 文件与含 `SKILL.md` 的目录，按名称排序）；在 `src/lib.rs` 注册模块；用 `tempfile` 覆盖缺目录、空库、有效单元与无效子目录，运行 `cargo test assets::` 通过
- [x] 1.2 实现单元简介提取：skill 读取开头 frontmatter 的 `description:` 行，AGENT.md 取第一条有效正文，缺失时返回 `None`；为带引号、带标题前缀、无简介三种输入补单测并运行 `cargo test assets::` 通过

## 2. 复制引擎

- [x] 2.1 实现目标路径计算与冲突预检：AGENT.md 目标为 `<project>/AGENTS.md`，skill 目标为 `<project>/.agents/skills/<name>/`；目标已存在时进入跳过列表；用临时目录验证两种冲突都被识别且不触碰已有文件
- [x] 2.2 实现 AGENT.md 复制：用 `create_new` 打开目标，失败即跳过；写入或 flush 失败时删除半成品并记入失败；补单测验证成功内容、已存在跳过、写入失败后无残留
- [x] 2.3 实现 skill 递归复制：先复制到 `.agents/skills/.tmp-<name>-<pid>/`，成功后 rename 到最终目录；按需创建父目录；遇到符号链接让该单元失败；单项失败后继续处理其余项；补单测覆盖完整文件树、`.agents` 为普通文件时的失败不中断、符号链接失败
- [x] 2.4 实现 `CopyReport` 汇总（成功/跳过/失败及名称）并补单测，确认混合结果的数量与名称准确

## 3. App 状态与键位

- [x] 3.1 增加 `Tab::Assets`，同步 `Tab::ALL`、`title`、`next`、`prev`，并补齐所有 `match self.tab` 分支；`cargo check` 通过且现有测试不回归
- [x] 3.2 为 `App` 增加 `asset_store`、`project_dir`、资产列表、光标、单选/多选集合、上次复制结果字段；`App::load` 与 `for_test` 初始化这些字段；`cargo check` 通过
- [x] 3.3 实现进入装备视图时重新扫描、`r` 手动重扫、空格切换选择、`c` 执行复制，并更新 `list_len`、`clamp_selection`、`move_selection`；补单测验证 AGENT.md 单选替换、skill 多选累积、空选择不写文件、重扫保留仍存在的选择
- [x] 3.4 更新 `KEYMAP` 与 `docs/keymap.md`：`1-5`、`c`、`r` 在装备视图的含义、空格的双重语义；运行 `cargo test ui::tests::keymap_doc_matches_runtime_keymap` 通过

## 4. 装备视图渲染

- [x] 4.1 新增 `src/ui/assets.rs`：左侧按类型分组的列表（单选/多选标记、名称、简介），右侧详情（来源路径、目标路径、简介），底部复制结果区；在 `src/ui/mod.rs` 注册并分发 `Tab::Assets`；用 `TestBackend` 在 80/100/120 列验证分组标题、选择标记与空状态可见
- [x] 4.2 更新头部与底部提示为 `1-5`，并把选择/复制/重扫提示纳入装备视图上下文；扩展 `renders_every_tab_at_three_widths` 覆盖五个视图并运行 `cargo test ui::` 通过

## 5. 集成验证

- [x] 5.1 在 `tests/e2e.rs` 增加临时 store 与临时 project 的复制流程：进入装备视图、选一个 AGENT.md 与两个 skill、执行复制、断言 `AGENTS.md` 与两个 skill 文件树；再次复制断言全部跳过
- [x] 5.2 运行 `cargo fmt --check`、`cargo clippy --all-targets -- -D warnings`、`cargo test` 全部通过，并运行 `openspec validate add-agent-assets-panel --strict` 通过

## Workflow follow-up

- 评审通过后归档该 change，并确认归档后的 `agent-assets` 主规格与 `workbench-shell` 导航规格内容一致。
