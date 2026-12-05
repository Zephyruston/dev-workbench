use std::collections::{HashMap, HashSet};
use std::sync::LazyLock;
use std::sync::mpsc::{self, Receiver};
use std::thread;
use std::time::{Duration, Instant};

use chrono::{DateTime, Datelike, NaiveDate, SecondsFormat, TimeZone, Utc};
use regex::Regex;
use serde::Deserialize;

use crate::domain::offer::cn_tz;
use crate::domain::{ClaimKind, ExpiryRule, Offer, Origin, Window};

const BASE: &str = "https://www.hvoyai.com";
const UA: &str = "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36";
const SKIP_CATEGORIES: &[&str] = &["ended", "paid"];
const MIN_OFFERS: usize = 10;
const FETCH_TIMEOUT_SECS: u64 = 30;
const TOTAL_TIMEOUT_SECS: u64 = 90;

#[derive(Debug, Clone)]
pub struct FeedData {
    pub fetched_at: String,
    pub offers: Vec<Offer>,
}

#[derive(Debug, Deserialize)]
struct FeedPayload {
    #[serde(rename = "fetchedAt", default)]
    fetched_at: String,
    #[serde(rename = "categorySlug", default)]
    category_slug: String,
    #[serde(default)]
    categories: Vec<Category>,
    #[serde(default)]
    items: Vec<Item>,
}

#[derive(Debug, Clone, Deserialize)]
struct Category {
    slug: String,
    #[serde(default)]
    name: String,
}

#[derive(Debug, Deserialize)]
struct Item {
    #[serde(rename = "categorySlug")]
    category_slug: String,
    name: String,
    #[serde(default)]
    quota: String,
    #[serde(default)]
    scope: String,
    #[serde(default)]
    conditions: String,
    #[serde(rename = "collectedOn", default)]
    collected_on: String,
    #[serde(default)]
    links: Vec<Link>,
}

#[derive(Debug, Deserialize)]
struct Link {
    #[serde(default)]
    label: String,
    url: String,
}

static PAYLOAD_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?s)<script id="__FREE_TOKEN_CATALOG_PAYLOAD__" type="application/json">(.*?)</script>"#,
    )
    .expect("payload regex")
});
static AMOUNT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)([0-9][0-9,]*(?:\.[0-9]+)?)\s*(万亿|亿|万)?\s*(Neurons|Credits|Tokens?|积分|额度|魔粒|智点|算力|PU|次|请求|美元|元|小时|GB)")
        .expect("amount regex")
});
static MONEY_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"([¥￥$])\s*([0-9][0-9,]*(?:\.[0-9]+)?)").expect("money regex"));
static MONTH_DAY_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"每月\s*(\d{1,2})\s*[日号]").expect("month day regex"));
static MONTH_TIME_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(\d{1,2})\s*(?:[:：]\s*(\d{2})|点)").expect("month time regex"));
static DAILY_TIME_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?:每天|每日)\s*(\d{1,2})\s*(?:[:：]\s*(\d{2})|点)").expect("daily time regex")
});
static BEIJING_TIME_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"北京时间\s*(\d{1,2})\s*[:：]\s*(\d{2})").expect("beijing time regex")
});
static VALID_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"有效期[:：]\s*([^\n|]+)").expect("valid regex"));
static DAYS_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(\d+)\s*(?:个)?(?:自然)?天").expect("days regex"));
static NATURAL_DAYS_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(\d+)\s*个?自然日").expect("natural days regex"));
static DEADLINE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"截止[:：]\s*(\d{4})-(\d{1,2})-(\d{1,2})(?:\s+(\d{1,2}):(\d{2}))?")
        .expect("deadline regex")
});
static VALID_UNTIL_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"有效至\s*(\d{1,2})\s*月\s*(\d{1,2})\s*日(?:\s*(\d{1,2}):(\d{2})(?::(\d{2}))?)?")
        .expect("valid until regex")
});

pub fn fetch_feed() -> Result<FeedData, String> {
    let config = ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(FETCH_TIMEOUT_SECS)))
        .build();
    let agent: ureq::Agent = config.into();
    let main = fetch_payload(&agent, &format!("{BASE}/free-ai-credits/"))?;
    let FeedPayload {
        category_slug,
        categories,
        items,
        ..
    } = main;
    let mut all_items = items;
    let deadline = Instant::now() + Duration::from_secs(TOTAL_TIMEOUT_SECS);

    for category in &categories {
        if category.slug == category_slug {
            continue;
        }
        if !safe_slug(&category.slug) {
            return Err(format!("非法分类标识: {}", category.slug));
        }
        if Instant::now() >= deadline {
            return Err(format!("资讯抓取超时（{TOTAL_TIMEOUT_SECS}s）"));
        }
        let page = fetch_payload(
            &agent,
            &format!("{BASE}/free-ai-credits/{}/", category.slug),
        )?;
        all_items.extend(page.items);
    }

    let payload = FeedPayload {
        fetched_at: Utc::now().to_rfc3339_opts(SecondsFormat::Secs, true),
        category_slug,
        categories,
        items: all_items,
    };
    let data = payload_to_feed(payload)?;
    if data.offers.len() < MIN_OFFERS {
        return Err(format!(
            "解析结果只有 {} 条，低于保护阈值 {}，本次不覆盖目录",
            data.offers.len(),
            MIN_OFFERS
        ));
    }
    Ok(data)
}

fn fetch_payload(agent: &ureq::Agent, url: &str) -> Result<FeedPayload, String> {
    let html = fetch_html(agent, url)?;
    let captures = PAYLOAD_RE
        .captures(&html)
        .ok_or_else(|| format!("{url} 中没有额度数据，页面结构可能变了"))?;
    serde_json::from_str(captures.get(1).expect("capture").as_str())
        .map_err(|e| format!("解析 {url} 数据失败: {e}"))
}

fn fetch_html(agent: &ureq::Agent, url: &str) -> Result<String, String> {
    let mut response = agent
        .get(url)
        .header("User-Agent", UA)
        .call()
        .map_err(|e| format!("请求 {url} 失败: {e}"))?;
    response
        .body_mut()
        .read_to_string()
        .map_err(|e| format!("读取 {url} 响应失败: {e}"))
}

fn payload_to_feed(payload: FeedPayload) -> Result<FeedData, String> {
    let categories: HashMap<&str, &str> = payload
        .categories
        .iter()
        .map(|category| (category.slug.as_str(), category.name.as_str()))
        .collect();
    let mut offers = Vec::new();
    let mut seen = HashSet::new();
    for item in &payload.items {
        if SKIP_CATEGORIES.contains(&item.category_slug.as_str()) {
            continue;
        }
        let category_name = categories
            .get(item.category_slug.as_str())
            .copied()
            .unwrap_or(item.category_slug.as_str());
        let Some(offer) = item_to_offer(item, category_name) else {
            continue;
        };
        if seen.insert(offer.id.clone()) {
            offers.push(offer);
        }
    }
    if offers.is_empty() {
        return Err("资讯中没有可用的额度条目".to_string());
    }
    offers.sort_by(|a, b| {
        a.category
            .cmp(&b.category)
            .then_with(|| a.name.cmp(&b.name))
    });
    let fetched_at = if payload.fetched_at.trim().is_empty() {
        Utc::now().to_rfc3339()
    } else {
        payload.fetched_at
    };
    Ok(FeedData { fetched_at, offers })
}

pub fn parse_payload(text: &str) -> Result<FeedData, String> {
    let payload: FeedPayload =
        serde_json::from_str(text).map_err(|e| format!("解析资讯数据失败: {e}"))?;
    payload_to_feed(payload)
}

fn item_to_offer(item: &Item, category_name: &str) -> Option<Offer> {
    let text = format!("{}\n{}\n{}", item.name, item.quota, item.conditions);
    if text.contains("总盘") || text.contains("奖池") || text.contains("已结束") {
        return None;
    }
    let (amount, unit) = parse_amount(&item.name, &item.quota)?;
    let claim_kind = parse_claim_kind(&text);
    let window = parse_window(item);
    let (expiry_rule, campaign_end, unparsed_expiry) = parse_expiry(item);
    let link = item
        .links
        .iter()
        .find(|link| link.label.contains("去领"))
        .or_else(|| item.links.first())
        .map(|link| link.url.clone());
    let source_date = NaiveDate::parse_from_str(&item.collected_on, "%Y-%m-%d").ok();
    let quota_line = item
        .quota
        .lines()
        .next()
        .unwrap_or("")
        .trim()
        .replace("**", "");
    let mut notes = format!(
        "分类：{category_name}\n额度说明：{quota_line}\n适用范围：{}\n条件：{}",
        item.scope.trim().replace("**", ""),
        item.conditions.replace('\n', "；").replace("**", "")
    );
    if unparsed_expiry {
        notes.push_str("\n有效期未识别，默认按 30 天记。");
    }
    Some(Offer {
        id: feed_id(&item.category_slug, &item.name),
        provider: provider_name(&item.name),
        name: item.name.clone(),
        amount,
        unit,
        claim_kind,
        window,
        expiry_rule,
        campaign_end,
        link,
        source_date,
        notes: Some(trim_chars(&notes, 1000)),
        shared_group: None,
        category: Some(category_name.to_string()),
        origin: Origin::Feed,
    })
}

fn parse_amount(name: &str, quota: &str) -> Option<(i64, String)> {
    let text = format!("{name}\n{quota}");
    if let Some(caps) = AMOUNT_RE.captures(&text) {
        let number = caps[1].replace(',', "").parse::<f64>().ok()?;
        let multiplier = match caps.get(2).map(|m| m.as_str()) {
            Some("万亿") => 1_000_000_000_000.0,
            Some("亿") => 100_000_000.0,
            Some("万") => 10_000.0,
            _ => 1.0,
        };
        let amount = (number * multiplier).round() as i64;
        if amount <= 0 {
            return None;
        }
        let unit = match caps[3].to_ascii_lowercase().as_str() {
            "token" | "tokens" => "token".to_string(),
            "credits" => "Credits".to_string(),
            other if other.contains("次") => "次".to_string(),
            _ => caps[3].to_string(),
        };
        return Some((amount, unit));
    }
    if let Some(caps) = MONEY_RE.captures(&text) {
        let amount = caps[2].replace(',', "").parse::<f64>().ok()?.round() as i64;
        if amount > 0 {
            let unit = if &caps[1] == "$" { "美元" } else { "元" };
            return Some((amount, unit.to_string()));
        }
    }
    if text.contains("免费") || text.contains("限免") {
        return Some((1, "次".to_string()));
    }
    None
}

fn parse_claim_kind(text: &str) -> ClaimKind {
    if text.contains("自动到账") || text.contains("自动发放") || text.contains("自动入账")
    {
        ClaimKind::Auto
    } else if text.contains("签到") {
        ClaimKind::CheckIn
    } else if text.contains("登录") {
        ClaimKind::Login
    } else {
        ClaimKind::Manual
    }
}

fn parse_window(item: &Item) -> Window {
    let text = format!("{}\n{}\n{}", item.name, item.quota, item.conditions);
    if text.contains("每月") {
        let day = MONTH_DAY_RE
            .captures(&text)
            .and_then(|caps| caps[1].parse::<u32>().ok())
            .unwrap_or(1)
            .clamp(1, 31);
        let (hour, minute) = MONTH_TIME_RE
            .captures(&item.name)
            .map(|caps| {
                (
                    caps[1].parse::<u32>().unwrap_or(0),
                    caps.get(2)
                        .and_then(|m| m.as_str().parse::<u32>().ok())
                        .unwrap_or(0),
                )
            })
            .unwrap_or((0, 0));
        return Window::MonthlyAt { day, hour, minute };
    }
    if text.contains("每天") || text.contains("每日") {
        let (hour, minute) = if let Some(caps) = DAILY_TIME_RE.captures(&item.name) {
            (
                caps[1].parse::<u32>().unwrap_or(0),
                caps.get(2)
                    .and_then(|m| m.as_str().parse::<u32>().ok())
                    .unwrap_or(0),
            )
        } else if let Some(caps) = BEIJING_TIME_RE.captures(&item.conditions) {
            (
                caps[1].parse::<u32>().unwrap_or(0),
                caps[2].parse::<u32>().unwrap_or(0),
            )
        } else {
            (0, 0)
        };
        return Window::DailyAt { hour, minute };
    }
    Window::None
}

fn parse_expiry(item: &Item) -> (ExpiryRule, Option<DateTime<Utc>>, bool) {
    let campaign_end = parse_deadline(&item.conditions);
    let valid = VALID_RE
        .captures(&item.conditions)
        .map(|caps| caps[1].to_string());
    if let Some(segment) = &valid {
        if segment.contains("自然日")
            && let Some(days) = NATURAL_DAYS_RE
                .captures(segment)
                .and_then(|caps| caps[1].parse::<i64>().ok())
        {
            return (ExpiryRule::ConditionalLogin { days }, campaign_end, false);
        }
        if segment.contains("当日") || segment.contains("当天") {
            return (ExpiryRule::SameCycle, campaign_end, false);
        }
        if let Some(days) = DAYS_RE
            .captures(segment)
            .and_then(|caps| caps[1].parse::<i64>().ok())
        {
            return (ExpiryRule::RelativeDays { days }, campaign_end, false);
        }
        if let Some(at) = parse_valid_until(segment, &item.collected_on) {
            return (ExpiryRule::Absolute { at }, campaign_end, false);
        }
    }
    if let Some(at) = campaign_end {
        return (ExpiryRule::Absolute { at }, Some(at), false);
    }
    if let Some(days) = DAYS_RE
        .captures(&item.conditions)
        .and_then(|caps| caps[1].parse::<i64>().ok())
    {
        return (ExpiryRule::RelativeDays { days }, None, false);
    }
    (ExpiryRule::RelativeDays { days: 30 }, None, true)
}

fn parse_deadline(text: &str) -> Option<DateTime<Utc>> {
    let caps = DEADLINE_RE.captures(text)?;
    let year = caps[1].parse::<i32>().ok()?;
    let month = caps[2].parse::<u32>().ok()?;
    let day = caps[3].parse::<u32>().ok()?;
    let hour = caps
        .get(4)
        .and_then(|m| m.as_str().parse::<u32>().ok())
        .unwrap_or(23);
    let minute = caps
        .get(5)
        .and_then(|m| m.as_str().parse::<u32>().ok())
        .unwrap_or(59);
    let naive = NaiveDate::from_ymd_opt(year, month, day)?.and_hms_opt(hour, minute, 0)?;
    cn_tz()
        .from_local_datetime(&naive)
        .single()
        .map(|value| value.with_timezone(&Utc))
}

fn parse_valid_until(text: &str, collected_on: &str) -> Option<DateTime<Utc>> {
    let caps = VALID_UNTIL_RE.captures(text)?;
    let month = caps[1].parse::<u32>().ok()?;
    let day = caps[2].parse::<u32>().ok()?;
    let hour = caps
        .get(3)
        .and_then(|m| m.as_str().parse::<u32>().ok())
        .unwrap_or(23);
    let minute = caps
        .get(4)
        .and_then(|m| m.as_str().parse::<u32>().ok())
        .unwrap_or(59);
    let second = caps
        .get(5)
        .and_then(|m| m.as_str().parse::<u32>().ok())
        .unwrap_or(59);
    let collected = NaiveDate::parse_from_str(collected_on, "%Y-%m-%d").ok();
    let base_year = collected
        .map(|date| date.year())
        .unwrap_or_else(|| Utc::now().year());
    let mut year = base_year;
    let anchor = NaiveDate::from_ymd_opt(year, month, day)?;
    if let Some(collected) = collected
        && anchor < collected
    {
        year += 1;
    }
    let naive = NaiveDate::from_ymd_opt(year, month, day)?.and_hms_opt(hour, minute, second)?;
    cn_tz()
        .from_local_datetime(&naive)
        .single()
        .map(|value| value.with_timezone(&Utc))
}

fn provider_name(name: &str) -> String {
    let first = name.chars().next().unwrap_or(' ');
    if first.is_ascii_alphanumeric() {
        return name
            .split_whitespace()
            .next()
            .unwrap_or(name)
            .chars()
            .take(16)
            .collect();
    }
    let stops = [
        "每天",
        "每日",
        "每月",
        "免费",
        "限时",
        "新用户",
        "新人",
        "学生",
        "体验版",
        "关联",
        "国内版",
        "国际版",
        "邀请",
        "（",
        "(",
    ];
    let mut cut = name.len();
    for stop in stops {
        if let Some(index) = name.find(stop) {
            cut = cut.min(index);
        }
    }
    let prefix = name[..cut].trim();
    let value = if prefix.is_empty() { name } else { prefix };
    value.chars().take(16).collect()
}

fn feed_id(category: &str, name: &str) -> String {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for byte in format!("{category}|{name}").bytes() {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    format!("feed-{hash:016x}")
}

fn trim_chars(text: &str, limit: usize) -> String {
    text.chars().take(limit).collect()
}

fn safe_slug(slug: &str) -> bool {
    !slug.is_empty()
        && slug
            .chars()
            .all(|ch| ch.is_ascii_alphanumeric() || ch == '-' || ch == '_')
}

pub fn format_fetched_at(stamp: &str) -> String {
    DateTime::parse_from_rfc3339(stamp)
        .map(|value| {
            value
                .with_timezone(&cn_tz())
                .format("%Y-%m-%d %H:%M")
                .to_string()
        })
        .unwrap_or_else(|_| stamp.replace('T', " ").trim_end_matches('Z').to_string())
}

pub fn spawn_refresh() -> Receiver<Result<FeedData, String>> {
    let (tx, rx) = mpsc::channel();
    thread::spawn(move || {
        let _ = tx.send(fetch_feed());
    });
    rx
}

#[cfg(test)]
mod tests {
    use super::*;

    const FIXTURE: &str = r#"{
      "fetchedAt": "2026-12-02T10:00:00",
      "categories": [
        {"slug":"daily","name":"每日福利"},
        {"slug":"monthly","name":"每月福利"},
        {"slug":"free-api","name":"免费调用"},
        {"slug":"ended","name":"已结束"}
      ],
      "items": [
        {
          "categorySlug":"daily",
          "name":"豆包电脑版每天签到领 200 额度",
          "quota":"**200 额度**（每天 · 不折钱）",
          "scope":"豆包内置模型",
          "conditions":"仅电脑端\n有效期：每笔发放后 30 天",
          "collectedOn":"2026-11-14",
          "links":[{"label":"去领","url":"https://example.com/doubao"}]
        },
        {
          "categorySlug":"daily",
          "name":"Cloudflare Workers AI 每天免费 1 万 Neurons",
          "quota":"**1 万 Neurons**（每天）",
          "scope":"Workers AI",
          "conditions":"北京时间 08:00 重置，不累积\n有效期：当日有效",
          "collectedOn":"2026-11-15",
          "links":[{"label":"官网","url":"https://example.com/cf"}]
        },
        {
          "categorySlug":"monthly",
          "name":"Rime 每月 50 美元语音模型额度",
          "quota":"**≈¥333**",
          "scope":"语音模型",
          "conditions":"每月 1 日刷新\n有效期：领取后 30 天",
          "collectedOn":"2026-11-20",
          "links":[{"label":"官网","url":"https://example.com/rime"}]
        },
        {
          "categorySlug":"free-api",
          "name":"某免费 API 限时免费",
          "quota":"**免费**",
          "scope":"API",
          "conditions":"有效期：当日有效",
          "collectedOn":"2026-11-21",
          "links":[]
        },
        {
          "categorySlug":"ended",
          "name":"已结束的活动每天送 100 积分",
          "quota":"**100 积分**",
          "scope":"x",
          "conditions":"有效期：当日有效",
          "collectedOn":"2026-01-01",
          "links":[]
        }
      ]
    }"#;

    #[test]
    fn parses_daily_monthly_and_free_items() {
        let data = parse_payload(FIXTURE).unwrap();
        assert_eq!(data.fetched_at, "2026-12-02T10:00:00");
        assert_eq!(data.offers.len(), 4, "ended category must be skipped");

        let doubao = data
            .offers
            .iter()
            .find(|o| o.name.contains("豆包"))
            .unwrap();
        assert_eq!(doubao.amount, 200);
        assert_eq!(doubao.unit, "额度");
        assert_eq!(doubao.claim_kind, ClaimKind::CheckIn);
        assert_eq!(doubao.window, Window::DailyAt { hour: 0, minute: 0 });
        assert_eq!(doubao.expiry_rule, ExpiryRule::RelativeDays { days: 30 });
        assert_eq!(doubao.origin, Origin::Feed);
        assert_eq!(doubao.category.as_deref(), Some("每日福利"));
        assert_eq!(doubao.link.as_deref(), Some("https://example.com/doubao"));

        let cloudflare = data
            .offers
            .iter()
            .find(|o| o.name.contains("Cloudflare"))
            .unwrap();
        assert_eq!(cloudflare.amount, 10_000);
        assert_eq!(cloudflare.unit, "Neurons");
        assert_eq!(cloudflare.window, Window::DailyAt { hour: 8, minute: 0 });
        assert_eq!(cloudflare.expiry_rule, ExpiryRule::SameCycle);

        let rime = data
            .offers
            .iter()
            .find(|o| o.name.contains("Rime"))
            .unwrap();
        assert_eq!(rime.amount, 50);
        assert_eq!(rime.unit, "美元");
        assert_eq!(
            rime.window,
            Window::MonthlyAt {
                day: 1,
                hour: 0,
                minute: 0
            }
        );

        let free = data
            .offers
            .iter()
            .find(|o| o.name.contains("某免费"))
            .unwrap();
        assert_eq!((free.amount, free.unit.as_str()), (1, "次"));
    }

    #[test]
    fn conditional_login_expiry_is_not_same_cycle() {
        let item = Item {
            category_slug: "daily".into(),
            name: "小浣熊".into(),
            quota: "**300 积分**".into(),
            scope: String::new(),
            conditions: "有效期：未登录当日清零；当天登录后含当天共 7 个自然日".into(),
            collected_on: "2026-11-14".into(),
            links: Vec::new(),
        };
        let (rule, _, unparsed) = parse_expiry(&item);
        assert_eq!(rule, ExpiryRule::ConditionalLogin { days: 7 });
        assert!(!unparsed);
    }

    #[test]
    fn ids_are_stable_and_name_sensitive() {
        let a = feed_id("daily", "豆包");
        let b = feed_id("daily", "豆包");
        let c = feed_id("daily", "豆包 2");
        assert_eq!(a, b);
        assert_ne!(a, c);
        assert!(a.starts_with("feed-"));
    }

    #[test]
    fn rejects_bad_json_and_empty_catalog() {
        assert!(parse_payload("not json").is_err());
        assert!(parse_payload(r#"{"items":[],"categories":[]}"#).is_err());
    }

    #[test]
    fn only_safe_category_slugs_are_fetched() {
        assert!(safe_slug("daily"));
        assert!(safe_slug("new-user"));
        assert!(!safe_slug("../secret"));
        assert!(!safe_slug("daily?x=1"));
        assert!(!safe_slug(""));
    }

    #[test]
    fn formats_fetched_at_in_beijing_time() {
        assert_eq!(
            format_fetched_at("2026-12-01T17:39:43Z"),
            "2026-12-02 01:39"
        );
        assert_eq!(
            format_fetched_at("2026-12-02T10:00:00"),
            "2026-12-02 10:00:00"
        );
    }

    #[test]
    fn payload_regex_finds_embedded_json() {
        let html = r#"<html><script id="__FREE_TOKEN_CATALOG_PAYLOAD__" type="application/json">{"items":[],"categories":[]}</script></html>"#;
        let caps = PAYLOAD_RE.captures(html).expect("payload");
        assert!(caps[1].contains("\"items\""));
    }
}
