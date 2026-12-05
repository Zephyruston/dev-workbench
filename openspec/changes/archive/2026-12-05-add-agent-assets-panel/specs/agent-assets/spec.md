# agent-assets Specification

## Purpose

从中央资产库读取 AGENT.md 与 skill 单元，让用户在 TUI 中挑选并复制到当前项目，同时保证不覆盖项目里已有的文件。

## ADDED Requirements

### Requirement: 资产库扫描

系统 SHALL 在进入装备视图时扫描 `~/.agentctl/agentmd/` 下的 `.md` 文件与 `~/.agentctl/skills/` 下包含 `SKILL.md` 的子目录，并把它们分别识别为 AGENT.md 单元与 skill 单元。目录缺失或为空时 MUST 显示空状态与期望的来源路径，而不是报错；扫描 MUST 忽略没有 `SKILL.md` 的子目录与非 `.md` 文件。

#### Scenario: 正常扫描
- **WHEN** 资产库中存在若干 AGENT.md 单元与 skill 单元，用户进入装备视图
- **THEN** 列表按类型分组显示这些单元，并标注来源路径

#### Scenario: 资产库缺失
- **WHEN** `~/.agentctl` 不存在或为空
- **THEN** 装备视图显示空状态与期望的来源路径，不出现错误弹窗

#### Scenario: 忽略无效目录
- **WHEN** `~/.agentctl/skills/` 下的某个子目录缺少 `SKILL.md`
- **THEN** 该目录不出现在 skill 列表中

### Requirement: 单元信息展示

系统 SHALL 在列表中显示每个单元的名称、类型与选中状态，并在详情区显示其简介、来源路径与复制目标路径。skill 的简介 MUST 优先取自 `SKILL.md` 的 `description` 字段，AGENT.md 的简介 MUST 取自正文的第一条有效文本；简介缺失时 MUST 显示占位符，且不影响选择与复制。

#### Scenario: 查看 AGENT.md 详情
- **WHEN** 用户把光标移到某个 AGENT.md 单元
- **THEN** 详情区显示简介、`~/.agentctl/agentmd/<name>.md` 来源路径与 `<当前目录>/AGENTS.md` 目标路径

#### Scenario: 简介缺失
- **WHEN** 某个 skill 的 `SKILL.md` 没有 `description`
- **THEN** 详情区显示简介占位符，选择与复制仍然可用

### Requirement: 选择规则

系统 SHALL 允许 AGENT.md 单元单选、skill 单元多选。空格 MUST 切换当前单元的选择状态；选中另一个 AGENT.md 单元时 MUST 取消前一个；未选中任何单元时，复制操作 MUST 不写入任何文件，并提示用户先选择。

#### Scenario: 切换 AGENT.md
- **WHEN** 已选中 AGENT.md 单元 A，用户对单元 B 按空格
- **THEN** B 变为选中，A 自动取消

#### Scenario: 多选 skill
- **WHEN** 用户依次对两个 skill 单元按空格
- **THEN** 两个 skill 都保持选中，列表显示已选数量

#### Scenario: 空选择复制
- **WHEN** 没有任何单元被选中时用户按复制键
- **THEN** 不创建或修改任何文件，并提示先选择资产

### Requirement: 复制落点与内容

系统 SHALL 把选中的 AGENT.md 单元复制为当前工作目录下的 `AGENTS.md`，把每个选中的 skill 单元完整复制到当前工作目录的 `.agents/skills/<name>/`。skill 目录内的 `SKILL.md`、`assets/`、`references/`、`scripts/` 等全部内容 MUST 一并复制；目标父目录不存在时 MUST 自动创建。

#### Scenario: 复制 AGENT.md
- **WHEN** 用户选中一个 AGENT.md 单元并执行复制
- **THEN** 当前目录出现内容相同的 `AGENTS.md`

#### Scenario: 复制 skill 全部内容
- **WHEN** 用户选中一个包含子目录与多个文件的 skill 并执行复制
- **THEN** `.agents/skills/<name>/` 下出现与来源完全一致的文件树

#### Scenario: 同时复制两类
- **WHEN** 用户同时选中一个 AGENT.md 与两个 skill 并执行复制
- **THEN** `AGENTS.md` 与两个 skill 目录在同一次操作中全部落地

### Requirement: 冲突与失败处理

系统 SHALL 在复制前检查目标：`AGENTS.md` 或同名 skill 目录已存在时 MUST 跳过该项，绝不覆盖已有内容；其他选中项 MUST 继续复制。单个单元复制失败 MUST 记录为失败并继续处理剩余单元。复制结束后 MUST 汇总成功、跳过与失败的数量，并列出被跳过或失败的名称。

#### Scenario: AGENTS.md 已存在
- **WHEN** 当前目录已有 `AGENTS.md`，用户尝试复制一个 AGENT.md 单元
- **THEN** 该单元被跳过，原文件保持不变，结果显示 1 项被跳过

#### Scenario: skill 目标已存在
- **WHEN** `.agents/skills/<name>/` 已存在，用户选中该 skill 与其他 skill 一起复制
- **THEN** 已存在的 skill 被跳过，其他 skill 正常复制

#### Scenario: 单项失败不中断
- **WHEN** 复制某个 skill 时发生 I/O 错误
- **THEN** 该 skill 记为失败，其余选中项继续复制，结果中显示失败名称

#### Scenario: 结果汇总
- **WHEN** 一次复制包含成功、跳过与失败三种结果
- **THEN** 底部提示同时给出三种数量，并列出被跳过或失败的名称

### Requirement: 重新扫描与选择保留

系统 SHALL 在每次进入装备视图时重新扫描资产库，并允许用户在该视图按 `r` 手动重新扫描。重新扫描后 MUST 保留仍然存在的已选单元，丢弃已消失的单元，并把光标夹在有效范围内。

#### Scenario: 进入视图重新扫描
- **WHEN** 用户在资产库变化后再次进入装备视图
- **THEN** 列表显示最新的单元，而不是上次启动时的缓存

#### Scenario: 手动重新扫描
- **WHEN** 用户在装备视图按 `r`
- **THEN** 系统重新读取资产库并刷新列表

#### Scenario: 选中项消失
- **WHEN** 已选中的 skill 在重新扫描前被从资产库删除
- **THEN** 该 skill 不再显示，也不参与后续复制，其他选择保持不变
