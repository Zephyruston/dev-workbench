# Design

## Context

仓库从空白 Rust 二进制起步（edition 2024），工作台是单用户、单进程的本地工具；数据规模在数千条以内。资讯来源是 `hvoyai.com/free-ai-credits` 的 HTML 页面，页面内嵌 `__FREE_TOKEN_CATALOG_PAYLOAD__` JSON，共 151 条、14 个分类；额度单位与有效期模型高度不统一。`feed` 模块用原生 Rust HTTP 客户端抓取该 payload 并写出快照。动机见 `proposal.md`，行为契约见 `specs/`。

## Goals / Non-Goals

**Goals:**
- 时间与额度计算正确，且可被固定时钟的纯函数测试覆盖。
- 数据可读、可手工修复，进程崩溃不产生半写文件。
- 界面在 80/100/120 列下都不错位，中文对齐正确。
- 新增一个羊毛条目或一条灵感不超过两次键盘操作。

**Non-Goals:**
- 后台守护进程、多进程并发写、跨设备同步。
- 自动识别各产品真实消耗（工作台只记用户确认的事实）。
- 自动登录各产品完成签到。
- 跨单位汇率、把积分折算成 token 或钱。

## Decisions

### 1. 分层：纯领域 / 应用状态机 / 渲染 / 存储

```
main.rs  -- crossterm events -->  App::update(Msg)  -->  ui::render(frame)
                                      |      |
                                      |      +--> Store (atomic JSON)
                                      +--> domain (window, expiry, readiness, balance)
```

领域层不依赖 ratatui 与文件系统，时钟通过 `Clock` trait 注入。备选方案是把状态直接塞进各个 widget（否决：倒计时与开工判定需要独立测试，且会被渲染细节污染）。

### 2. Offer 与 Grant 分离，Grant 在领取时冻结事实

`Offer` 是目录定义，`Grant` 是领取流水。到期时间、金额、单位在领取那一刻写死在 Grant 上，之后修改或删除 Offer 不影响历史。备选方案是每次渲染时用 Offer 现算到期时间（否决：改一条 Offer 会悄悄改写历史账本）。

```
Offer: id, provider, name, amount, unit, claim_kind,
       window{kind, at, len}, expiry_rule, campaign_end?,
       link?, source_date?, notes?, shared_group?
Grant: id, offer_id, amount, unit, claimed_at, expires_at,
       used, note?, manual?
```

### 3. 时间模型：UTC 存储，活动时间固定 +08:00，窗口与到期分开算

- 内部一律存 UTC RFC3339；展示用 `chrono::Local`；活动声明的北京时间按固定 `+08:00` 解释（无夏令时）。
- `window.kind = DailyAt(HH:MM) | Rolling24h | None`。`DailyAt(10:00)` 的周期是 10:00 到次日 10:00，天然支持跨天窗口。
- `expiry_rule = SameCycle | RelativeDays(n) | Absolute(ts) | ConditionalLogin(n)`。
- 领取时计算 `expires_at`：相对规则的结果与 `campaign_end` 取较早者；`SameCycle` 取当前周期结束；`ConditionalLogin` 在 v1 按"领取后 n 天"落账并保留原文说明。

```
cycle_start(offer, now) = now 之前最近一次 reset 时刻
claimed_this_cycle     = exists grant where offer_id 相同且 claimed_at >= cycle_start
status = 未开窗 | 可领 | 已领 | 已错过 | 已失效
```

### 4. 单位是不透明标签，余额是 `Map<Unit, Amount>`

`token / 积分 / Credits / 额度 / 魔粒 / Neurons / 次` 只做字符串标签，不设汇率、不做归一化。今日页按单位分行显示。备选方案是统一折算成 token（否决：资讯页明确写"积分不折钱"，折算会制造虚假精度）。

### 5. 开工判定是纯函数 + 一个持久化闩锁

```
verdict(idea, grants, now):
  valid = grants.filter(g => g.remaining > 0 && g.expires_at > now)
  if valid.empty                  -> Blocked(NoQuota)
  if idea.estimate is None        -> Ready(AnyQuota, trigger=valid[0])
  same = valid.filter(g => g.unit == estimate.unit)
  if sum(same) >= estimate.amount -> Ready(Enough)
  if same.empty                   -> Unconfirmed(no comparable unit)
  else                            -> Blocked(Short(...))
```

提示只在 `valid.empty` 从 true 变 false 时触发一次，闩锁 `notify.quota_available` 落盘；归零时复位。这样 1 秒 tick 不会反复弹窗，也与"出现任意有效额度"的措辞一致。

### 6. TUI：ratatui + crossterm，Elm 式单向更新

```
App { tab, store, clock, selection, modal: Vec<Modal>, toast: Option<Toast>, tick: u64 }
Msg = Key(..) | Tick | StoreLoaded(..) | StoreFailed(..) | Confirm(..)
```

- 事件循环用 `poll(250ms)`，每秒发一次 `Tick` 重算倒计时。
- 四个主视图 + 模态栈；`j/k` 或方向键移动，`1-4` 切换，`?` 帮助，`q` 退出。
- 中文宽度用 `unicode-width` 计算，所有表格列宽先按显示宽度裁剪再填充。
- 备选方案：`tui-rs`（已停止维护）、`egui`（不是 TUI）。

### 7. 持久化：单 JSON 文档 + 原子写

```json
{
  "schema_version": 1,
  "offers": [],
  "fetched_offers": [],
  "feed_fetched_at": null,
  "feed_migrated": false,
  "offer_overrides": {},
  "removed_offers": [],
  "grants": [],
  "ideas": [],
  "focus": null,
  "notify": { "quota_available": false }
}
```

写入流程：同目录临时文件 -> `write_all` -> `sync_all` -> `rename`。启动解析失败时把原文件改名为 `state.json.bak.<ts>`，用种子启动并提示。状态文件同时缓存最近一次成功同步的 `fetched_offers`，因此离线启动仍然有完整目录。备选方案 SQLite（否决：个人规模、无并发、需要可直接查看和手改；将来数据量变大再迁移，`schema_version` 已预留）。

### 8. 种子以"只读基线 + 用户差分"存在

快照通过 `include_str!` 编进二进制，含 `fetched_at` 与每条 `source_date`。用户对内置条目的修改写入 `offer_overrides`，新增条目写入 `offers` 的 `origin=manual` 区。这样未来替换种子不会覆盖用户改动。备选方案是首次启动把种子复制进状态文件（否决：后续种子更新无法区分"用户改过"与"没动过"）。

### 9. 流程定义数据化，代码只负责渲染

内置 `workflow.toml`（`include_str!`）定义七个阶段的 purpose/tools/skills/manages/exit；用户可用数据目录同名文件覆盖。解析或校验失败时回退内置并提示。这样"全过程 + 配套工具"是数据，不是散落在 UI 代码里的文案。

### 10. 测试策略

- 领域：固定时钟的表驱动测试，覆盖跨天窗口、同日到期、活动截止收窄、四类就绪判定、0->非0 提示、过期排除。
- 存储：round-trip、损坏文件恢复、原子写失败注入。
- UI：`ratatui::backend::TestBackend` 在 80/100/120 列渲染四个视图，断言不 panic、关键文案存在；中文对齐单测。

### 11. 资讯同步：后台线程 + payload 解析 + 目录优先级

每次启动 spawn 一个线程，由原生 Rust HTTP 客户端（ureq）抓取首页与分类页，提取内嵌 JSON 并解析为目录，主线程每秒轮询 channel；成功则替换 `fetched_offers` 并原子写入状态文件，失败只写状态栏。目录选择顺序是：成功同步的 `fetched_offers` -> 内置 17 条种子；用户新增始终追加，`offer_overrides` 与 `removed_offers` 按 ID 覆盖。备选方案是启动同步阻塞（否决：最多抓 14 个页面，不能卡住界面）。

解析器把 `name + quota` 中的"数字 + 单位"作为额度，支持万/亿/万亿；单位保留原文（token/Credits/积分/美元/元/次等）。窗口从"每天 HH:MM / 每月 N 日"推断，取不到时间时每日按 00:00、每月按 1 日；有效期从"当日 / N 天 / 有效至 M 月 D 日 / 截止 YYYY-MM-DD"推断，无法识别时默认 30 天并在备注标注。纯免费无数量条目按 `1 次` 占位。分类 ended/paid 与含"总盘/奖池/已结束"的条目跳过。

ID 由 `categorySlug + name` 做 FNV-1a，保证多次同步稳定；名称变化会被视为新增 + 移除。首次从种子切到资讯目录时，用 17 条预设匹配键把种子 ID 上的流水、覆盖与删除标记迁移到资讯 ID，避免历史丢失。

### 12. 月度窗口

`Window::MonthlyAt { day, hour, minute }` 按 +08:00 计算最近一次与下一次刷新；day 超过当月天数时取当月最后一天（31 日在二月落到 28/29 日）。这样"每月 1 日送 2000 积分"不会被误当成一次性额度。

## Risks / Trade-offs

- **手工账本会漂移**：工作台不知道各产品真实扣减 -> 剩余量只作参考，界面标注"手工维护"，提供一键按比例调整；开工判定不因漂移而硬阻断。
- **快照会过期**：活动有截止日 -> 条目显示来源日期与同步时间；过期活动在列表降权，但不自动删除。
- **资讯解析是启发式的**：金额、窗口与有效期靠文本推断 -> 解析结果少于 10 条时拒绝覆盖；纯免费项按 1 次占位；备注保留原文，用户可按 e 修正。
- **同步依赖网络**：启动时可能失败 -> 后台线程 + 90s 超时，失败回退缓存/种子，不影响本地功能。
- **抓取目标安全**：固定访问 `www.hvoyai.com`，分类标识只接受字母、数字、连字符和下划线，避免资讯页数据改变请求目标。
- **单位不可比**：预估 token 但只有积分 -> 显式"额度待确认"，绝不合成总额或伪造换算。
- **时区**：用户不在 +08 -> 活动窗口仍按北京时间算，展示时同时给本地时刻，避免误判。
- **通知疲劳**：只有 0->非0 才提示一次 -> 闩锁落盘；区分"可以领"与"可以开工"。
- **JSON 单文件**：无并发保护 -> 单进程约束 + 原子写 + 备份；未来需要多端时再迁移。
- **CJK 宽度**：不同终端字体可能偏差 -> 统一用 `unicode-width`，并保留 1 列安全边距。

## Migration Plan

全新应用，无历史数据。首次启动创建 `schema_version: 1` 的状态文件并载入种子；首次成功同步时把种子目录换成资讯目录，并迁移种子 ID 上的历史。后续版本读取 `schema_version` 逐级迁移；回滚方式是恢复最近一次 `.bak` 或删除状态文件重新播种（会丢失用户记录，操作前提示）。

## Open Questions

- 桌面通知（`notify-send`）是否值得加：v1 先做应用内横幅，后续按使用体验决定。
- 从灵感一键创建 OpenSpec 变更：v1 只显示可复制命令，是否自动化留到实际使用后再定。
