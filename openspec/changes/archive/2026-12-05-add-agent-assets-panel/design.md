# Design

## Context

工作台当前是四个主视图的键盘 TUI：`Tab` 枚举与键位分发在 `src/app.rs`，每个视图一个 `src/ui/*.rs` 文件，`src/ui/mod.rs` 负责分发与帮助浮层。现有测试用 `TestBackend` 做 80/100/120 列渲染，用 `tempfile` 做文件系统测试，`KEYMAP` 与 `docs/keymap.md` 由测试强制同步。

资产库是工作台之外的普通目录：`~/.agentctl/agentmd/<name>.md` 与 `~/.agentctl/skills/<name>/SKILL.md`，skill 目录还可能包含 `assets/`、`references/`、`scripts/`。资产选择是会话级状态，不需要写入 `state.json`。

约束：不新增依赖；领域层不依赖终端；不改变 `state.json` schema；复制绝不覆盖已有文件。

## Goals / Non-Goals

**Goals:**

- 在 TUI 内完成「浏览资产库 → 选择 → 复制到当前项目」的闭环，全程键盘操作。
- 扫描与复制逻辑可脱离 TUI 单测，测试不读写真实的 `~/.agentctl`。
- 冲突、I/O 失败与部分成功都有确定、可观察的结果。

**Non-Goals:**

- 不调用 `agentctl` CLI，不做 link/软链，不与 store 双向同步。
- 不生成 `CLAUDE.md`、`.claude/skills/` 或其他镜像落点。
- 不编辑资产库内容，不持久化选择，不监听文件系统变化。
- 不支持一次复制多个 AGENT.md 单元。

## Decisions

### 1. 直接读文件，不包一层 agentctl

`agentctl` 的 `list` 没有 JSON 输出，`apply` 一次只接受一个单元，且本需求只要 copy。直接扫描两个约定目录更简单、离线可用，也不会把 TUI 绑到另一个 CLI 的参数上。备选方案是 `Command::new("agentctl")`，但它需要解析人类可读输出，且无法在一次操作里完成多选复制，因此放弃。

### 2. 新增 `src/assets.rs`，UI 仍单列

`src/assets.rs` 只做文件系统 I/O 与纯数据：扫描、简介提取、冲突判定、复制、结果汇总。它不依赖 ratatui，也不进入 `src/domain/`（那里是业务规则，不应碰文件系统）。`src/ui/assets.rs` 只负责渲染，遵循现有「一个视图一个文件」的结构。

核心类型：

```rust
pub enum AssetKind { AgentMd, Skill }

pub struct AssetUnit {
    pub name: String,
    pub kind: AssetKind,
    pub source: PathBuf,
    pub summary: Option<String>,
}

pub struct CopyReport {
    pub copied: Vec<String>,
    pub skipped: Vec<(String, String)>, // 名称 + 原因
    pub failed: Vec<(String, String)>,  // 名称 + 错误
}
```

### 3. 源根与目标根注入 App

`App` 增加两个路径字段：`asset_store: PathBuf`（真实运行取 `dirs::home_dir()/.agentctl`）与 `project_dir: PathBuf`（真实运行取 `std::env::current_dir()`）。`App::for_test` 把两者指向不存在或临时目录，测试可显式覆盖，避免依赖开发机的家目录。v1 不读取 `AGENTCTL_HOME`；当前使用场景就是默认库路径，等有实际需要再加。

### 4. 一条扁平光标，按类型分组渲染

扫描结果按「AGENT.md 在前、skill 在后，各自按名称排序」组成一个 `Vec<AssetUnit>`，`asset_sel` 是唯一光标。渲染时在类型切换处插入分组标题，交互上仍是单纯的 j/k 上下移动。选择状态分开存：`selected_agentmd: Option<String>` 保证单选，`selected_skills: BTreeSet<String>` 支持多选；二者都按单元名保存，重新扫描后按名字保留仍存在的项。

### 5. 复制采用「先检查、再新建」而不是覆盖

- AGENT.md：用 `OpenOptions::new().write(true).create_new(true)` 打开 `<project>/AGENTS.md`；已存在则直接记为跳过。写入或 flush 失败时删除半成品并记为失败。
- Skill：递归复制到 `.agents/skills/.tmp-<name>-<pid>/`，成功后再 `rename` 到 `.agents/skills/<name>/`。目标已存在则在预检阶段跳过；`rename` 仍失败时清理 staging 并记为失败。这样正常路径不会留下半个 skill 目录。
- 目标父目录按需创建；`.agents` 若是普通文件，创建目录会失败，该项记为失败，其余项继续。
- 递归复制只接受普通文件与目录；遇到符号链接直接让该 skill 失败并说明原因，避免循环链接或复制出不完整的目录。
- 冲突预检与最终写入之间仍有理论上的竞态；`create_new` 与 `rename` 的错误会被捕获并转为失败，不会静默覆盖。

备选方案是直接 `fs::copy` 到最终路径；实现更短，但 I/O 中断会留下半个目录，且无法自然表达「绝不覆盖」，因此不采用。

### 6. 结果反馈放在视图内，toast 只报数量

`CopyReport` 存到 `App.asset_report`，装备视图底部渲染一段结果区：成功/跳过/失败数量，以及被跳过或失败的具体名称。同时发一条 toast 报数量，保证用户在其他视图也能看到操作完成。失败不写入全局 `status`，避免红色错误条长期占用底部。

### 7. 键位是增量扩展，不动现有语义

- 新增 `Tab::Assets`，`1-5` 切换，`Tab` 循环五个视图；`KEYMAP` 第一项改为 `1-5`，新增 `c`（复制选中资产）。
- `Space` 在装备视图表示切换选择，在其他视图仍是领取；`r` 在装备视图表示重新扫描，在其他视图仍是刷新资讯。两个键的上下文分派放在 `handle_key` 的 tab 判断里，不改其他视图行为。
- 进入装备视图时调用一次 `rescan_assets()`；`App::load` 也做一次初始扫描，保证首次渲染有数据。

### 8. 简介提取不引入 YAML 依赖

skill 只读取文件开头 `---` frontmatter 中的 `description:` 行，去掉包裹引号；AGENT.md 取第一条非空正文，去掉 `#`、`-`、有序列表前缀。两者都截断到列表可用的长度，详情区显示完整一行。这样做不追求完整 YAML 语义，但足够区分单元；简介缺失时显示 `-`。

### 9. 测试分层

- `src/assets.rs` 单测：空库/缺目录、有效与无效 skill 目录、简介提取、AGENT.md 复制、skill 递归复制、两类冲突跳过、`.agents` 为文件时的失败不中断。
- `src/ui/mod.rs` 渲染测试：五个视图在 80/100/120 列都能渲染；装备视图显示分组、选择标记与目标路径。
- `tests/e2e.rs`：用临时 store 与临时 project 走一遍「进入装备 → 选 AGENT.md + 两个 skill → 复制 → 断言文件树与结果」，并验证目标已存在时第二次复制全部跳过。

## Risks / Trade-offs

- [大 skill 目录阻塞 UI] → 本地资产库通常很小；先同步复制，若实际出现卡顿再改为后台线程。设计不为此提前引入 channel。
- [预检与写入之间的竞态] → `create_new`/`rename` 失败会转为该项失败，已有文件不会被覆盖。
- [staging 目录在进程崩溃后残留] → 使用固定前缀 `.tmp-`，失败路径主动清理；崩溃残留不影响正式目录，后续可手工删除。
- [符号链接导致复制失败] → 明确失败并提示，而不是静默复制出残缺内容；当前 store 中没有符号链接。
- [简介提取不如完整 YAML 解析准确] → 只影响列表可读性，不影响选择、复制与验收；需要时可再引入解析器。
- [固定 `~/.agentctl` 对自定义 store 不生效] → 当前需求只覆盖默认库；`asset_store` 已是独立字段，后续加环境变量或配置不需要改 UI。

## Migration Plan

无数据迁移。`state.json` 与 `workflow.toml` 不变，旧版本仍可读取同一份状态；回滚只需移除第五个视图与新增键位，已复制的项目文件不受影响。

## Open Questions

无。实现层面的未知（是否需要在复制期间显示进度）不影响规格、方案或任务拆分，可留到实际使用后再决定。
