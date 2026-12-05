# Tasks

## 1. 依赖与模块骨架

- [x] 1.1 在 `Cargo.toml` 加入 `larksuite-oapi-sdk-rs = "=0.3.13"` 与 tokio（`rt`、`time`、`macros`），运行 `cargo build` 确认依赖可解析、现有测试仍通过
- [x] 1.2 新建 `src/feishu/{mod,config,client,mapping,sync,worker}.rs` 并在 `src/lib.rs` 挂载 `pub mod feishu;`，用 `cargo check` 验证模块可编译
- [x] 1.3 实现 `feishu.toml` / `feishu-auth.json` 的读取、写入与 0600 权限设置，用 `tempfile` 测试往返、缺文件默认值、Unix 权限位
- [x] 1.4 实现 token/secret 脱敏函数并接入状态文案入口，用单测断言 access token、refresh token、app_secret 不会出现在输出中

## 2. 状态与领域模型

- [x] 2.1 在 `src/store/mod.rs` 增加 `FeishuState`、`RemoteRef`、`PendingOp`、`PendingDelete`，全部带 serde 默认；单测覆盖旧 `state.json`（无 `feishu` 段）加载与新字段往返
- [x] 2.2 在 `Idea` 增加 `stage_unconfirmed: bool`（serde 默认 false），单测旧灵感 JSON 加载后为 false、序列化往返保持
- [x] 2.3 实现 `mark_pending`、`clear_pending`、`queue_delete`、`pending_count` 等状态辅助方法，单测覆盖 Create/Update/Delete 的标记与清理
- [x] 2.4 持久化 `last_sync_at` 并在 `Store::save` 后重启恢复，单测断言时间与待上传队列不丢

## 3. 映射与同步计划（纯函数）

- [x] 3.1 实现本地灵感 → Base 记录的字段映射（标题/内容/预估/阶段/搁置/关联/创建时间毫秒/本机编号），单测覆盖完整字段与空字段
- [x] 3.2 实现 Base 记录 → 本地灵感的反向映射，单测覆盖标题缺失取内容首行、阶段名反查、阶段未知落 capture 并置标记、负数/空预估降级
- [x] 3.3 实现 `plan(local, remote, feishu_state) -> SyncPlan`，单测覆盖远端新增导入、无 pending 时远端更新、pending 保留并计覆盖数、按本机编号认领丢失响应的 Create
- [x] 3.4 在计划中处理删除：本地待删除、远端消失删本地、远端消失但本地有 pending 时转 Create，单测覆盖四种删除分支
- [x] 3.5 集中字段名常量与 `field_id → 当前 name` 解析逻辑，单测覆盖字段缺失、改名、重名（重名返回 schema 错误）

## 4. 飞书客户端、授权与建表

- [x] 4.1 封装 SDK client：品牌/endpoint、`RequestOption.user_access_token` 注入、分页列表；用 `cargo check` 与一个不触网的构造测试验证配置装配
- [x] 4.2 通过 `FeishuApi` 的 `begin_auth` / `poll_auth` / `refresh` 实现 device flow（请求授权、显示链接/用户码、轮询、取消、refresh）并保存 refresh token；用假后端单测成功、取消、过期、续期失败四种结果
- [x] 4.3 实现 `ensure_schema`：无 base_token 时创建 `Dev Workbench` Base 与 `灵感` 表及全部字段，有表时只补缺失字段；用记录调用的假 API 单测自动创建、复用、补字段、权限失败不写半成品配置
- [x] 4.4 实现记录拉取与批量推送：分页读取、200 条切块 create/update/delete、删除不存在视为成功、回填 record_id 与 `last_modified_time`；用假 API 单测分页与切块数量

## 5. Worker 与 App 集成

- [x] 5.1 实现 worker 线程与 current-thread tokio runtime、`Command`/`Event` 枚举、启动与 `Shutdown`；用脚本化假后端测试 `Sync → RemoteSnapshot → Execute → ExecReport → SyncDone` 事件顺序
- [x] 5.2 在 `App` 增加同步状态（未连接/同步中/离线待传/已同步）、结果轮询与单任务约束，在 `Msg::Tick` 应用事件；用假事件通道测试忙碌时不重复启动
- [x] 5.3 在灵感所有写路径（新增、编辑、删除、阶段推进/回退、开工、搁置）标记 pending 并调度同步，单测逐条断言状态变化且 focus 不受影响
- [x] 5.4 应用 `ExecReport`：回填 record_id、按 `pushed_updated_at` 决定是否清 pending、导入远端-only 灵感、删除远端消失项并清理 focus；单测覆盖推送期间再编辑不清 pending
- [x] 5.5 实现同步失败分类、60 秒退避重试与授权失效处理，单测断言 AuthRequired 不自动重试、Network 会重试、错误文案已脱敏

## 6. 灵感视图与授权弹窗

- [x] 6.1 在灵感视图标题/详情显示连接状态、同步中、最近同步时间与待上传数量，用 `TestBackend` 在 80/100/120 列断言不溢出
- [x] 6.2 实现飞书弹窗：未配置时的配置路径与权限清单、device flow 的链接/用户码、错误与重试提示；`b` 打开、`o` 打开链接、`Esc` 取消，键盘路由单测覆盖
- [x] 6.3 灵感视图 `r` 触发立即同步，其他视图保持原语义；单测断言 `r` 在灵感视图走同步、在羊毛/装备视图行为不变
- [x] 6.4 为同步完成、覆盖冲突、离线待传、授权过期添加 toast/状态文案，单测断言关键文案与不泄露凭证

## 7. 文档与验收

- [x] 7.1 更新 `docs/keymap.md`：新增 `b`（飞书连接）与灵感视图下 `r`（立即同步）的说明，核对与 `src/app.rs` 的 KEYMAP 一致
- [x] 7.2 新增 `docs/feishu.md`：自建应用与最小 scope、配置文件路径与字段、首次授权/建表、离线语义、回滚方式；按文档逐条核对配置键名
- [x] 7.3 运行 `cargo fmt --check`、`cargo clippy --all-targets -- -D warnings`、`cargo test`，全部通过
- [x] 7.4 用真实自建应用与 Base 做一次手动 smoke：授权 → 自动建表 → 手机新增 → 本机看到 → 本机编辑 → 手机看到 → 断网新增 → 恢复补传 → 双端删除，记录结果
- [x] 7.5 运行 `openspec validate feishu-idea-sync --strict`，确认变更仍通过校验

## Workflow follow-up

- 在代码评审与手动 smoke 通过后归档该变更。
- 归档前确认 `docs/feishu.md` 的应用创建步骤与飞书开放平台当前界面一致。
