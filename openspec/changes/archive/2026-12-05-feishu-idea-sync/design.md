# Design

## Context

- TUI 是单线程事件循环（`src/lib.rs`），`App` 持有全部状态；现有资讯同步用 `std::thread` + `mpsc`，网络层是同步 `ureq`，没有 tokio。
- `state.json` 由 `Store` 原子写入；`Idea` 已有标题、内容、预估、阶段、关联变更、搁置与创建/更新时间，全部可序列化。
- 灵感视图目前只读 `store.state.ideas`，`r` 在羊毛视图刷新资讯、在装备视图重扫资产，尚无灵感侧语义。
- 用户已确认：载体用多维表格 Base；Rust 直连飞书 Open API；单用户、不会同时改，操作前先读最新即可；首次自动建表、允许配置覆盖。
- 本机有 `lark-cli` 可作行为参考，但运行时不依赖它。

## Goals / Non-Goals

**Goals:**

- 手机端在飞书 Base 里新增/编辑灵感，本机启动后出现在灵感视图，并参与原有就绪判定。
- 本机对灵感的增删改、阶段推进、搁置都回写 Base；离线不阻塞，恢复后补传。
- 首次连接自动建 Base/表/字段；重复同步幂等，不产生重复记录。
- 同步全部在后台线程，主循环与测试不引入异步运行时。

**Non-Goals:**

- 不同步羊毛目录、领取流水、流程定义、当前专注；这些仍是本机数据。
- 不做冲突选择 UI；单用户场景下本地待上传操作覆盖同一条远端记录，完成后提示覆盖数量。
- 不做增量拉取；个人灵感量级下每次全量分页拉取更简单可靠。
- 不接管飞书应用的创建流程；用户需在开放平台自建应用并开通权限。
- 不引入系统 keychain；v1 用 0600 文件存凭证。

## Decisions

### D1 用多维表格 Base，而不是云文档或电子表格

Base 的每行有稳定 `record_id` 与系统 `created_time` / `last_modified_time`，天然适合"一条灵感 = 一条记录"的双向同步；手机端可直接新增行、编辑字段。云文档是无结构块，删除与并发编辑都难以可靠映射；Sheets 缺少记录级 CRUD 与系统时间。选 Base。

### D2 用 `larksuite-oapi-sdk-rs` + 独立 tokio worker

选 `larksuite-oapi-sdk-rs = "=0.3.13"`（精确锁定）。它提供：

- `RequestOption.user_access_token` 注入用户身份，避免自己拼 Bearer；
- Bitable typed API：app/table/field/record 的创建、分页列表、batch create/update/delete；
- 可选 DPoP；v1 不启用，走普通 Bearer，失败面更小。

替代方案：

- 调 `lark-cli` 子进程：凭证与命令都现成，但运行时依赖外部 CLI、输出格式随版本变化；用户已选择直连，且 SDK 已覆盖所需接口，放弃。
- 手写 `ureq`：依赖最轻，但要自己实现 device flow、token 刷新、分页与错误码，风险大于收益。
- `open-lark`：Base 覆盖不错，但 device flow 不完整；`lark-rs` 0.1.0 过早期。

SDK 是 async；在独立 `std::thread` 里跑 current-thread tokio runtime，App 仍是同步单线程。SDK 未官方维护，精确 pin + 薄适配层是本设计的主要对冲。

实现时 device flow 用 `ureq` 直接调 `/oauth/v1/device_authorization` 与 `/oauth/v3/token`，refresh 用 JSON 请求。这样轮询可以放在 worker 的 `recv_timeout` 循环里随时取消，也方便用假 `AuthFlow` 测试；SDK 只负责 Bitable 的 typed API 与分页。

### D3 认证：自建应用 + device flow

用户在飞书开放平台创建自建应用，开通以下用户身份权限；`bitable:app` 是伞形权限，可兜底记录读取等细粒度 scope：

```
offline_access
bitable:app
base:app:create   base:app:read
base:table:create base:table:read
base:field:create base:field:read base:field:update
base:record:create base:record:read base:record:update base:record:delete
```

首次按 `b`：worker 请求 device authorization，把 `verification_uri_complete` 与 `user_code` 发给 App 显示；浏览器完成授权后轮询拿 token。access token 只放内存；refresh token 与过期时间写 `feishu-auth.json`。续期失败归类为"需要重新授权"，不清本地数据。

凭证文件：

```
<data_dir>/feishu.toml        # 0600: app_id, app_secret, brand, base_token?, table_id?
<data_dir>/feishu-auth.json   # 0600: refresh_token, refresh_expires_at, user_name?
```

不把 token 放进 `state.json`（它更常被复制/备份）。app_secret 明文存 0600 文件是个人工具的取舍；不用 keyring 是为了避免 Linux 无 Secret Service 时启动失败。所有展示与日志经统一 redaction，绝不输出 token/secret。

### D4 同步模型：本地先落盘，远端为准，待上传覆盖

用户明确"人不会同时改，操作前先读最新"。因此：

1. 本地任何改动立即写入 `state.json`，并标记待上传；UI 立刻可见。
2. 同步固定顺序：先全量拉 Base → 计算计划 → 再批量推送待上传 → 应用结果。
3. 没有待上传的本地灵感，若远端 `last_modified_time` 比基线新，则用远端字段覆盖。
4. 有待上传的本地灵感，保留本地版本并推送；若远端也变过，计入"覆盖数"并在 toast 提示。
5. 删除用待删除队列；远端消失且本地有待上传修改时，转为重新创建。
6. 同一时刻只允许一个同步任务；启动、按 `r`、每次本地改动后各触发一次，失败后 60 秒再试。

这满足"读最新再写"，又不需要冲突 UI 或版本向量。代价是并发编辑时本地会覆盖手机改动；这是用户接受的前提。

### D5 状态模型：在 `State` 里新增独立 `feishu` 段

不把同步字段塞进 `Idea`，避免污染领域模型；用 `idea_id` 关联：

```rust
#[derive(Default, Serialize, Deserialize)]
pub struct FeishuState {
    #[serde(default)] pub records: BTreeMap<String, RemoteRef>,
    #[serde(default)] pub pending_deletes: Vec<PendingDelete>,
    #[serde(default)] pub last_sync_at: Option<DateTime<Utc>>,
}

pub struct RemoteRef {
    pub record_id: Option<String>,
    pub last_modified_ms: i64,          // 上次看到的远端系统时间
    #[serde(default)] pub pending: Option<PendingOp>, // Create / Update
    #[serde(default)] pub pushed_updated_at: Option<DateTime<Utc>>, // 防误清待上传
}

pub struct PendingDelete { pub idea_id: String, pub record_id: String }
```

`Idea` 只加一个可选字段 `stage_unconfirmed: bool`（serde default false），用于"阶段未知"提示。全部是新增可选字段，`SCHEMA_VERSION` 保持 1，不做迁移；旧状态直接读，新状态被旧程序读时未知字段被忽略。

### D6 Base 结构与字段映射

表名 `灵感`，主字段 `标题`：

| 字段 | 类型 | 映射 | 缺失/异常时 |
|---|---|---|---|
| 标题 | 文本（主字段） | `idea.title` | 空则取 `内容` 首行 |
| 内容 | 文本 | `idea.note`（首行之后的内容） | 空则 None |
| 预估数量 | 数字 | `estimate.amount` | 空/负数 → 无预估 |
| 预估单位 | 文本 | `estimate.unit` | 空 → 无预估 |
| 阶段 | 文本 | 当前流程中阶段的显示名 | 无法匹配 → `capture` + `stage_unconfirmed` |
| 搁置 | 复选框 | `idea.shelved` | 空 → false |
| 关联变更 | 文本 | `idea.link` | 空 → None |
| 创建时间 | 日期 | `idea.created_at` 的 epoch 毫秒 | 空 → 用记录 `created_time`，再空用 now |
| 本机编号 | 文本 | `idea.id` | 空 → 生成 `fs-<record_id>` 作为本地 id |

- `阶段` 存显示名而不是 select：`workflow.toml` 可被用户覆盖，文本字段不会因选项缺失而拒绝写入。读取优先按当前阶段名反查 id，其次按 id 直配，最后落到 `capture` 并置 `stage_unconfirmed`。
- 日期的 CellValue 用 epoch 毫秒（Bitable v1 约定）；显示仍走本地时区。
- 远端记录的 `created_time` / `last_modified_time` 直接来自记录对象，不依赖用户可改的字段。
- 同步时先 `field-list` 拉一次字段表，用本地保存的 field_id → 当前 name 解析；用户改过列名也能继续读写。字段被删则按缺失补齐；出现重名则报 schema 错误，避免写错列。

### D7 Worker 协议：Pull → Plan → Execute 两阶段

```
 App (sync, owns State)                     Worker (std thread + tokio)
        |                                             |
        |-- Command::Sync --------------------------->|
        |                                    refresh token
        |                                    list records (paged)
        |<-- Event::RemoteSnapshot(records) ----------|
        |  plan = merge(local, remote, feishu_state)  |  (pure, testable)
        |-- Command::Execute(plan) ------------------>|
        |                                    ensure schema if needed
        |                                    batch create/update/delete
        |<-- Event::ExecReport -----------------------|
        | apply ids/timestamps, clear pending, save    |
        |<-- Event::SyncDone { conflicts, error? } ---|
```

- 把网络与合并拆开：合并/计划是纯函数，可在没有网络的情况下覆盖绝大多数场景；worker 只做 IO 与协议。
- 认证是同一 worker 的另一条命令流：`BeginAuth` → `Event::AuthPrompt{url, code}` → 轮询 → `Event::AuthDone`；`CancelAuth` 在两次轮询之间检查取消标志。
- App 在 `Msg::Tick` 里 `try_recv` 事件，与现有 `poll_refresh` 同构；网络永远不会在 UI 线程上阻塞。
- 退出时向 worker 发送 `Shutdown`，不 join 等待网络超时；待上传状态已在本地落盘。

### D8 合并规则与幂等

- 匹配顺序：`RemoteRef.record_id` → 远端 `本机编号` → 远端-only 新建本地 `fs-<record_id>`。
- 待上传 Create：先看快照里是否已有同 `本机编号` 的记录（上次响应丢失的情况），有则直接认领，不重复创建。
- 待上传 Update：按 `record_id` 批量更新；完成后把 `last_modified_ms` 置 0，强制下次拉取刷新基线。
- 待上传 Delete：批量删除；记录不存在视为成功。
- 远端消失 + 本地无待上传 → 删本地灵感并清理 focus。
- 远端消失 + 本地有待上传 Update → 转为 Create 重新建行。
- `pushed_updated_at` 与当前 `idea.updated_at` 不等时，说明推送期间本地又改了，不清 `pending`。
- 每次最多 200 条一批，按 Bitable 批量接口上限切块。

### D9 UI

- 灵感视图标题行追加状态：`飞书已同步 14:32` / `同步中` / `离线 · 待传 2` / `未连接飞书` / `同步失败`。
- `r`：灵感视图触发立即同步；其他视图保持原语义（羊毛刷新资讯、装备重扫）。
- `b`：打开飞书连接弹窗。未配置时显示 `feishu.toml` 路径、所需权限与"按 Enter 开始授权"；已配置但未授权时直接进入 device flow。
- 授权弹窗显示 `user_code`、验证链接；`o` 交给系统浏览器打开，`Esc` 取消。
- 空状态不阻塞：没有飞书配置时，灵感视图仍可本机新增，只是显示"未连接"。

### D10 错误、重试与脱敏

- 错误分类：`NotConfigured`、`AuthRequired`、`Network`、`Permission`、`Schema`、`Api(code,msg)`。
- 映射为可操作文案：授权过期 → "按 b 重新授权"；缺 scope → 列出缺失 scope；网络 → "离线，稍后自动重试"；schema → 列出缺失/重名字段。
- 失败保留 `pending`，60 秒后自动重试；`AuthRequired` / `Permission` / `Schema` 不自动重试，等用户动作后重试。
- 所有要展示的错误字符串先过 redaction（去掉 `Bearer`、token、secret、`app_secret`），再进 status/toast。

### D11 测试策略

- 纯函数：字段双向映射、标题回退、毫秒时间、阶段名/未知阶段、负数预估。
- 计划生成：远端-only 导入、待上传不被覆盖、冲突计数、远端消失重建、Create 响应丢失后按本机编号认领、删除不存在视为成功。
- 存储：旧 `state.json`（无 `feishu` 段）加载、同步元数据往返、待上传重启保留。
- App：`r`/`b` 在灵感视图的路由、状态文案、删除时清理 focus、推送期间再编辑不清 pending；用假 worker 通道注入事件，不触网。
- 渲染：80/100/120 列下状态行不溢出。
- 真机 API 只做手动 smoke，不进 CI（需要用户应用与 Base）。

## Risks / Trade-offs

- [`larksuite-oapi-sdk-rs` 是非官方 SDK，版本升级可能改 API] → 精确 pin 0.3.13；网络/协议集中在一个适配层；升级前跑映射与计划测试。
- [用户自建应用、开权限的设置成本高] → 空状态直接给出权限清单与配置路径；授权失败按 scope 精确提示。
- [app_secret 与 refresh token 明文落盘] → 0600、统一脱敏、不进 `state.json`；后续可替换为 keyring。
- [本地覆盖手机改动] → 单用户前提；完成时显示覆盖数量，至少让用户知道；后续可加冲突 UI。
- [列名被手机端改动] → 每次同步按 field_id 解析当前列名；重名/缺失转 schema 错误而不是写错列。
- [全量拉取的规模上限] → 个人灵感远小于 2000 条/页；超过则分页，暂不做增量。
- [系统时间与本地时钟不一致] → 不用本地/远端时间做先后比较，只用 `last_modified_time` 基线 + `pending` 标记；创建/修改时间只用于展示与回填。
- [同步中途退出] → 本地先落盘；pending 保留；下次启动重试；Create 靠 `本机编号` 幂等。
- [Bitable 创建 Base 需要额外 drive 权限] → 若返回 drive 权限错误，错误文案提示补 `drive:drive` 后重试；不预申请以免权限过大。

## Migration Plan

- `state.json`：只新增 `feishu` 段与 `Idea.stage_unconfirmed`，均带 serde 默认；不升版本、不迁移、不重置。旧文件直接读；新文件被旧版本读时未知字段被忽略。
- 配置：`feishu.toml` / `feishu-auth.json` 不存在时即"未连接"，不影响本机功能。
- 回滚：删除或重命名 `feishu.toml` 即停止同步；本地灵感与待上传内容保留。已创建的 Base 留在用户云空间，不自动删除；重新配置后可继续同步。
- 若用户重建本地状态，远端行会以 `fs-<record_id>` 重新导入；焦点等纯本机状态不会恢复。

## Open Questions

无。字段类型常量、批量上限与 scope 名称在实现前用 SDK 源码与 `/open-apis` 错误回执核对，属于实现细节，不改变本设计。
