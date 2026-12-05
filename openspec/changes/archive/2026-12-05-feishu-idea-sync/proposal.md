# Proposal

## Why

灵感经常在出门时出现，但工作台只认本机 `state.json`：手机上记下的东西回不到灵感视图，回家后还得手工再抄一遍。把灵感落到飞书多维表格（Base），手机端和本机都能写、都能读，才能让"捕获 → 回家开工"这条链路真正闭合。

## What Changes

- 新增飞书 Base 灵感同步：灵感表作为双端共享存储，本机启动时拉取，手机端新增/修改的记录会出现在灵感视图。
- 本机新增、编辑、删除、推进阶段、搁置灵感时，先本地落盘并标记待上传，后台按"先拉最新再推送"的顺序同步到 Base；离线时保持可用，恢复后补传。
- 首次连接自动创建 `Dev Workbench` Base 与 `灵感` 表，并写入固定字段；已有 `base_token`/`table_id` 时可覆盖，不重复建表。
- 飞书授权使用自建应用的 device flow：TUI 内显示验证链接与用户码，授权成功后保存 refresh token 并自动续期；凭证缺失时给出可操作的空状态，不阻塞其他视图。
- 灵感视图显示同步状态（已同步 / 同步中 / 离线待传 / 未连接）与最近同步时间；`r` 触发一次立即同步，`b` 打开飞书连接/重新授权。
- 同步只覆盖灵感；羊毛、领取流水、流程阶段定义、当前专注仍为本机数据。灵感字段（标题、内容、预估数量/单位、阶段、搁置、关联变更、创建时间）双端一致。
- 状态文件增加同步元数据（远端 `record_id`、最近远端更新时间、待上传操作），仅新增可选字段，旧 `state.json` 直接可读，不做破坏性迁移。

## Capabilities

### New Capabilities
- `feishu-idea-sync`: 飞书 Base 的授权、建表、灵感字段映射、双向同步、离线待传、同步状态与错误恢复。

### Modified Capabilities
- `idea-readiness`: "灵感记录"从仅本机输入扩展为本地与飞书同一列表、同一字段；飞书来源的灵感同样参与就绪判定与阶段推进。
- `workbench-shell`: "本地持久化"补充同步元数据与待上传操作的保存/恢复，保证离线编辑在重启后仍会补传。

## Impact

- 依赖：新增 `larksuite-oapi-sdk-rs`（device flow、user_access_token、Bitable typed API）与 `tokio`；TUI 主循环保持同步，网络同步放入独立 worker 线程。
- 代码：新增 `src/feishu/`（认证、建表、记录映射、同步引擎、worker）；改动 `src/domain/idea.rs`（可选同步元数据或独立同步状态）、`src/store/mod.rs`、`src/app.rs`（待上传标记、同步轮询、授权弹窗）、`src/ui/ideas.rs`、`src/lib.rs`（worker 生命周期）。
- 配置：数据目录新增 `feishu.toml`（app_id/app_secret/base_token/table_id，0600）与 `feishu-auth.json`（refresh token，0600）；`docs/keymap.md` 增加 `b` 与灵感视图下的 `r` 语义。
- 设置：用户需在飞书开放平台创建一个自建应用并开通 Base 应用/表/字段/记录读写与 `offline_access` 权限；首次登录、首次建表各一次。
