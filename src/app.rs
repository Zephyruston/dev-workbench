use std::collections::{BTreeSet, HashSet};
use std::path::PathBuf;
use std::process::Command;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, Sender, TryRecvError};

use chrono::{DateTime, Duration, NaiveDate, Utc};
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};

use crate::assets::{self, AssetKind, AssetUnit, CopyReport};
use crate::domain::offer::cn_tz;
use crate::domain::workflow::{default_stages, load_override, stage_index, stage_name};
use crate::domain::{
    ClaimKind, Clock, Estimate, ExpiryRule, Grant, Idea, Offer, OfferStatus, Origin, Readiness,
    SystemClock, Trigger, Window, WorkflowStage, balances, expiring, format_amount, verdict,
};
use crate::feed::{self, FeedData};
use crate::feishu::mapping::{from_remote, resolve_fields};
use crate::feishu::{
    self, ApiError, Command as FeishuCommand, ErrorKind as FeishuErrorKind, Event as FeishuEvent,
    FeishuAuth, FeishuConfig,
};
use crate::store::{Focus, PendingDelete, PendingOp, Store, seed};

const SEED_MATCH_KEYS: &[(&str, &str)] = &[
    ("doubao", "豆包电脑版每天签到"),
    ("codearts-contest", "华为码道 Skill 创新赛每日签到"),
    ("codearts", "华为云码道免费版"),
    ("meoo", "秒悟每天登录"),
    ("modelscope", "魔搭社区每天送"),
    ("xiaohuanxiong", "商汤小浣熊免费版"),
    ("astudio", "AStudio 体验版"),
    ("cloudflare", "Cloudflare Workers AI"),
    ("openrouter-ernie", "ERNIE 5.5 Flash"),
    ("minimax", "MiniMax Code 每天签到"),
    ("mobileclaw", "MobileClaw 每日登录"),
    ("qoder-cn", "Qoder 每天 10 点"),
    ("trae", "TRAE 每天签到"),
    ("wps", "WPS 灵犀签到"),
    ("ima", "腾讯 ima"),
    ("qoder-intl", "Qoder 国际版"),
    ("workbuddy", "WorkBuddy 关联 Buddy One"),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tab {
    Today,
    Credits,
    Ideas,
    Workflow,
    Assets,
}

impl Tab {
    pub const ALL: [Tab; 5] = [
        Tab::Today,
        Tab::Credits,
        Tab::Ideas,
        Tab::Workflow,
        Tab::Assets,
    ];

    pub fn title(self) -> &'static str {
        match self {
            Tab::Today => "今日",
            Tab::Credits => "羊毛",
            Tab::Ideas => "灵感",
            Tab::Workflow => "流程",
            Tab::Assets => "装备",
        }
    }

    pub fn next(self) -> Tab {
        match self {
            Tab::Today => Tab::Credits,
            Tab::Credits => Tab::Ideas,
            Tab::Ideas => Tab::Workflow,
            Tab::Workflow => Tab::Assets,
            Tab::Assets => Tab::Today,
        }
    }

    pub fn prev(self) -> Tab {
        match self {
            Tab::Today => Tab::Assets,
            Tab::Credits => Tab::Today,
            Tab::Ideas => Tab::Credits,
            Tab::Workflow => Tab::Ideas,
            Tab::Assets => Tab::Workflow,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum OfferFilter {
    All,
    Claimable,
    Claimed,
}

impl OfferFilter {
    pub const ALL: [OfferFilter; 3] = [
        OfferFilter::All,
        OfferFilter::Claimable,
        OfferFilter::Claimed,
    ];

    pub fn label(self) -> &'static str {
        match self {
            OfferFilter::All => "全部",
            OfferFilter::Claimable => "可领",
            OfferFilter::Claimed => "已领",
        }
    }

    pub fn next(self) -> Self {
        match self {
            OfferFilter::All => OfferFilter::Claimable,
            OfferFilter::Claimable => OfferFilter::Claimed,
            OfferFilter::Claimed => OfferFilter::All,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Msg {
    Tick,
}

pub const KEYMAP: &[(&str, &str)] = &[
    ("1-5", "切换今日/羊毛/灵感/流程/装备"),
    ("Tab", "下一个视图"),
    ("j / k", "上下移动"),
    ("h / l", "流程阶段左右移动"),
    ("Space", "领取选中项 / 选择资产"),
    ("c", "复制选中资产（装备视图）"),
    ("Enter", "直接开工（灵感视图）"),
    ("L", "关联变更（灵感视图）"),
    ("u", "撤销最近一次领取"),
    ("o", "打开来源链接"),
    ("n", "新建羊毛或灵感"),
    ("e", "编辑选中项"),
    ("d", "删除选中项（需确认）"),
    ("s", "设为当前专注"),
    ("p / P", "阶段前进 / 回退"),
    ("x", "搁置 / 取消搁置"),
    ("f", "切换羊毛过滤"),
    ("r", "刷新资讯 / 重新扫描资产 / 同步灵感"),
    ("b", "飞书连接（灵感视图）"),
    ("?", "帮助"),
    ("q", "退出"),
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FeishuStatus {
    NotConfigured,
    NeedsAuth,
    Syncing,
    Synced,
    Offline,
    Failed(String),
}

#[derive(Debug, Clone)]
pub enum FeishuModal {
    NotConfigured,
    Authorizing {
        url: String,
        code: String,
        expires_in: u64,
    },
    Error(String),
}

#[derive(Debug, Clone)]
pub struct Toast {
    pub text: String,
    pub until: DateTime<Utc>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FormMode {
    New,
    Edit,
}

#[derive(Debug, Clone)]
pub struct OfferForm {
    pub mode: FormMode,
    pub id: Option<String>,
    pub origin: Origin,
    pub name: String,
    pub provider: String,
    pub amount: String,
    pub unit: String,
    pub kind: usize,
    pub hour: String,
    pub minute: String,
    pub expiry: usize,
    pub days: String,
    pub link: String,
    pub focus: usize,
    category: Option<String>,
    absolute: Option<DateTime<Utc>>,
    campaign_end: Option<DateTime<Utc>>,
    notes: Option<String>,
    shared_group: Option<String>,
    source_date: Option<NaiveDate>,
}

pub const EXPIRY_LABELS: [&str; 4] = ["本周期内有效", "领取后 N 天", "登录后 N 天", "固定截止"];

impl OfferForm {
    pub fn new() -> Self {
        Self {
            mode: FormMode::New,
            id: None,
            origin: Origin::Manual,
            name: String::new(),
            provider: String::new(),
            amount: String::new(),
            unit: "积分".into(),
            kind: 0,
            hour: "0".into(),
            minute: "0".into(),
            expiry: 0,
            days: String::new(),
            link: String::new(),
            focus: 0,
            category: None,
            absolute: None,
            campaign_end: None,
            notes: None,
            shared_group: None,
            source_date: None,
        }
    }

    pub fn from_offer(offer: &Offer) -> Self {
        let (expiry, days, absolute) = match offer.expiry_rule {
            ExpiryRule::SameCycle => (0, String::new(), None),
            ExpiryRule::RelativeDays { days } => (1, days.to_string(), None),
            ExpiryRule::ConditionalLogin { days } => (2, days.to_string(), None),
            ExpiryRule::Absolute { at } => (3, String::new(), Some(at)),
        };
        let (hour, minute) = match offer.window {
            Window::DailyAt { hour, minute } => (hour, minute),
            _ => (0, 0),
        };
        Self {
            mode: FormMode::Edit,
            id: Some(offer.id.clone()),
            origin: offer.origin,
            name: offer.name.clone(),
            provider: offer.provider.clone(),
            amount: offer.amount.to_string(),
            unit: offer.unit.clone(),
            kind: ClaimKind::ALL
                .iter()
                .position(|k| *k == offer.claim_kind)
                .unwrap_or(0),
            hour: hour.to_string(),
            minute: minute.to_string(),
            expiry,
            days,
            link: offer.link.clone().unwrap_or_default(),
            focus: 0,
            category: offer.category.clone(),
            absolute,
            campaign_end: offer.campaign_end,
            notes: offer.notes.clone(),
            shared_group: offer.shared_group.clone(),
            source_date: offer.source_date,
        }
    }

    pub fn field_count(&self) -> usize {
        10
    }

    pub fn field_label(&self, index: usize) -> &'static str {
        match index {
            0 => "名称",
            1 => "平台",
            2 => "额度",
            3 => "单位",
            4 => "方式",
            5 => "时",
            6 => "分",
            7 => "有效期",
            8 => "天数",
            9 => "链接",
            _ => "",
        }
    }

    pub fn field_value(&self, index: usize) -> String {
        match index {
            4 => ClaimKind::ALL[self.kind].label().to_string(),
            7 => EXPIRY_LABELS[self.expiry].to_string(),
            0 => self.name.clone(),
            1 => self.provider.clone(),
            2 => self.amount.clone(),
            3 => self.unit.clone(),
            5 => self.hour.clone(),
            6 => self.minute.clone(),
            8 => self.days.clone(),
            9 => self.link.clone(),
            _ => String::new(),
        }
    }

    pub fn is_selector(&self, index: usize) -> bool {
        index == 4 || index == 7
    }

    fn text_mut(&mut self, index: usize) -> Option<&mut String> {
        match index {
            0 => Some(&mut self.name),
            1 => Some(&mut self.provider),
            2 => Some(&mut self.amount),
            3 => Some(&mut self.unit),
            5 => Some(&mut self.hour),
            6 => Some(&mut self.minute),
            8 => Some(&mut self.days),
            9 => Some(&mut self.link),
            _ => None,
        }
    }

    fn push_char(&mut self, ch: char) {
        if let Some(text) = self.text_mut(self.focus) {
            text.push(ch);
        }
    }

    fn pop_char(&mut self) {
        if let Some(text) = self.text_mut(self.focus) {
            text.pop();
        }
    }

    fn cycle_selector(&mut self, delta: isize) {
        if self.focus == 4 {
            let len = ClaimKind::ALL.len() as isize;
            self.kind = ((self.kind as isize + delta).rem_euclid(len)) as usize;
        } else if self.focus == 7 {
            self.expiry = ((self.expiry as isize + delta).rem_euclid(4)) as usize;
        }
    }

    pub fn to_offer(&self, id: String) -> Result<Offer, String> {
        let name = self.name.trim().to_string();
        if name.is_empty() {
            return Err("名称不能为空".into());
        }
        let amount: i64 = self
            .amount
            .trim()
            .parse()
            .map_err(|_| "额度必须是整数".to_string())?;
        if amount <= 0 {
            return Err("额度必须大于 0".into());
        }
        let unit = self.unit.trim().to_string();
        if unit.is_empty() {
            return Err("单位不能为空".into());
        }
        let hour: u32 = self
            .hour
            .trim()
            .parse()
            .map_err(|_| "小时必须是 0-23".to_string())?;
        let minute: u32 = self
            .minute
            .trim()
            .parse()
            .map_err(|_| "分钟必须是 0-59".to_string())?;
        if hour > 23 || minute > 59 {
            return Err("时间超出范围".into());
        }
        let days = || -> Result<i64, String> {
            let days: i64 = self
                .days
                .trim()
                .parse()
                .map_err(|_| "天数必须是正整数".to_string())?;
            if days <= 0 {
                return Err("天数必须大于 0".into());
            }
            Ok(days)
        };
        let expiry_rule = match self.expiry {
            0 => ExpiryRule::SameCycle,
            1 => ExpiryRule::RelativeDays { days: days()? },
            2 => ExpiryRule::ConditionalLogin { days: days()? },
            3 => ExpiryRule::Absolute {
                at: self.absolute.ok_or("固定截止时间不可在表单中新建")?,
            },
            _ => ExpiryRule::SameCycle,
        };
        let today = Utc::now().with_timezone(&cn_tz()).date_naive();
        Ok(Offer {
            id,
            provider: if self.provider.trim().is_empty() {
                "手动".into()
            } else {
                self.provider.trim().to_string()
            },
            name,
            amount,
            unit,
            claim_kind: ClaimKind::ALL[self.kind],
            window: Window::DailyAt { hour, minute },
            expiry_rule,
            campaign_end: self.campaign_end,
            link: {
                let link = self.link.trim();
                if link.is_empty() {
                    None
                } else {
                    Some(link.to_string())
                }
            },
            source_date: self.source_date.or(Some(today)),
            notes: self.notes.clone(),
            shared_group: self.shared_group.clone(),
            category: self.category.clone(),
            origin: self.origin,
        })
    }
}

impl Default for OfferForm {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone)]
pub struct IdeaForm {
    pub mode: FormMode,
    pub id: Option<String>,
    pub content: String,
    pub cursor: usize,
    pub estimate: String,
    pub focus: usize,
    link: Option<String>,
}

impl IdeaForm {
    pub fn new() -> Self {
        Self {
            mode: FormMode::New,
            id: None,
            content: String::new(),
            cursor: 0,
            estimate: String::new(),
            focus: 0,
            link: None,
        }
    }

    pub fn from_idea(idea: &Idea) -> Self {
        let mut content = idea.title.clone();
        if let Some(note) = &idea.note
            && !note.is_empty()
        {
            if !content.is_empty() {
                content.push('\n');
            }
            content.push_str(note);
        }
        let estimate = idea
            .estimate
            .as_ref()
            .map(|value| format!("{} {}", value.amount, value.unit))
            .unwrap_or_default();
        Self {
            mode: FormMode::Edit,
            id: Some(idea.id.clone()),
            cursor: content.len(),
            content,
            estimate,
            focus: 0,
            link: idea.link.clone(),
        }
    }

    pub fn field_count(&self) -> usize {
        2
    }

    pub fn field_label(&self, index: usize) -> &'static str {
        match index {
            0 => "内容",
            1 => "预估",
            _ => "",
        }
    }

    pub fn field_value(&self, index: usize) -> String {
        match index {
            0 => self.content.clone(),
            1 => self.estimate.clone(),
            _ => String::new(),
        }
    }

    fn insert_char(&mut self, ch: char) {
        self.content.insert(self.cursor, ch);
        self.cursor += ch.len_utf8();
    }

    fn backspace(&mut self) {
        if let Some((previous, _)) = self.content[..self.cursor].char_indices().next_back() {
            self.content.remove(previous);
            self.cursor = previous;
        }
    }

    fn delete(&mut self) {
        if self.cursor < self.content.len() {
            self.content.remove(self.cursor);
        }
    }

    fn move_left(&mut self) {
        if let Some((previous, _)) = self.content[..self.cursor].char_indices().next_back() {
            self.cursor = previous;
        }
    }

    fn move_right(&mut self) {
        if let Some(ch) = self.content[self.cursor..].chars().next() {
            self.cursor += ch.len_utf8();
        }
    }

    fn move_home(&mut self) {
        self.cursor = self.content[..self.cursor]
            .rfind('\n')
            .map(|index| index + 1)
            .unwrap_or(0);
    }

    fn move_end(&mut self) {
        self.cursor = self.content[self.cursor..]
            .find('\n')
            .map(|index| self.cursor + index)
            .unwrap_or(self.content.len());
    }

    fn move_up(&mut self) {
        let (line, column) = self.line_column();
        if line == 0 {
            self.cursor = 0;
        } else {
            self.move_to_line(line - 1, column);
        }
    }

    fn move_down(&mut self) {
        let (line, column) = self.line_column();
        let count = self.content.split('\n').count();
        if line + 1 >= count {
            self.cursor = self.content.len();
        } else {
            self.move_to_line(line + 1, column);
        }
    }

    fn line_column(&self) -> (usize, usize) {
        let before = &self.content[..self.cursor];
        let line = before.matches('\n').count();
        let line_start = before.rfind('\n').map(|index| index + 1).unwrap_or(0);
        let column = self.content[line_start..self.cursor].chars().count();
        (line, column)
    }

    fn move_to_line(&mut self, target: usize, column: usize) {
        let mut start = 0;
        for _ in 0..target {
            match self.content[start..].find('\n') {
                Some(offset) => start += offset + 1,
                None => return,
            }
        }
        let end = self.content[start..]
            .find('\n')
            .map(|offset| start + offset)
            .unwrap_or(self.content.len());
        let line = &self.content[start..end];
        let offset = line
            .char_indices()
            .nth(column)
            .map(|(index, _)| index)
            .unwrap_or(line.len());
        self.cursor = start + offset;
    }

    fn push_char(&mut self, ch: char) {
        if self.focus == 0 {
            self.insert_char(ch);
        } else {
            self.estimate.push(ch);
        }
    }

    fn pop_char(&mut self) {
        if self.focus == 0 {
            self.backspace();
        } else {
            self.estimate.pop();
        }
    }

    pub fn apply_to(&self, idea: &mut Idea, now: DateTime<Utc>) -> Result<(), String> {
        let content = self.content.trim_end();
        let first_line = content.lines().next().unwrap_or("").trim();
        if first_line.is_empty() {
            return Err("内容不能为空".into());
        }
        let title = first_line.to_string();
        let note = content
            .find('\n')
            .map(|index| content[index + 1..].trim_end().to_string())
            .filter(|value| !value.is_empty());
        idea.title = title;
        idea.note = note;
        idea.estimate = parse_estimate_text(&self.estimate)?;
        idea.link = self.link.clone();
        idea.updated_at = now;
        Ok(())
    }
}

fn parse_estimate_text(text: &str) -> Result<Option<Estimate>, String> {
    let text = text.trim();
    if text.is_empty() {
        return Ok(None);
    }
    let mut parts = text.split_whitespace();
    let amount_text = parts.next().expect("checked non-empty");
    let unit = parts.next().unwrap_or("token");
    if parts.next().is_some() {
        return Err("预估格式：80000 token".into());
    }
    let amount = parse_estimate_amount(amount_text)?;
    if amount <= 0 {
        return Err("预估必须大于 0".into());
    }
    Ok(Some(Estimate {
        amount,
        unit: unit.to_string(),
    }))
}

fn parse_estimate_amount(text: &str) -> Result<i64, String> {
    let cleaned = text.replace(',', "");
    let (number, multiplier) = if let Some(value) = cleaned
        .strip_suffix('k')
        .or_else(|| cleaned.strip_suffix('K'))
    {
        (value, 1_000.0)
    } else if let Some(value) = cleaned.strip_suffix('万') {
        (value, 10_000.0)
    } else {
        (cleaned.as_str(), 1.0)
    };
    let value: f64 = number
        .parse()
        .map_err(|_| "预估格式：80000 token".to_string())?;
    Ok((value * multiplier).round() as i64)
}

impl Default for IdeaForm {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone)]
pub enum DeleteTarget {
    Offer(String),
    Idea(String),
}

#[derive(Debug, Clone)]
pub struct IdeaLinkForm {
    pub idea_id: String,
    pub value: String,
}

#[derive(Debug, Clone)]
pub struct StageMoveConfirm {
    pub idea_id: String,
    pub from_name: String,
    pub to_id: String,
    pub to_name: String,
    pub exit: String,
}

#[derive(Debug, Clone)]
pub struct StartConfirm {
    pub idea_id: String,
    pub title: String,
    pub from_name: String,
}

#[derive(Debug, Clone)]
pub enum Modal {
    Help,
    Offer(Box<OfferForm>),
    Idea(IdeaForm),
    ConfirmDelete(DeleteTarget),
    ConfirmStage(StageMoveConfirm),
    ConfirmStart(StartConfirm),
    IdeaLink(IdeaLinkForm),
    Feishu(FeishuModal),
}

pub struct App {
    pub store: Store,
    pub seed: Vec<Offer>,
    pub offers: Vec<Offer>,
    pub workflow: Vec<WorkflowStage>,
    pub workflow_warning: Option<String>,
    pub clock: Arc<dyn Clock>,
    pub tab: Tab,
    pub today_sel: usize,
    pub credits_sel: usize,
    pub ideas_sel: usize,
    pub workflow_sel: usize,
    pub asset_store: PathBuf,
    pub project_dir: PathBuf,
    pub assets: Vec<AssetUnit>,
    pub asset_sel: usize,
    pub selected_agentmd: Option<String>,
    pub selected_skills: BTreeSet<String>,
    pub asset_report: Option<CopyReport>,
    pub filter: OfferFilter,
    pub modals: Vec<Modal>,
    pub toast: Option<Toast>,
    pub status: String,
    pub should_quit: bool,
    pub seed_fetched_at: &'static str,
    pub data_dir: PathBuf,
    id_counter: u64,
    last_claimable: HashSet<String>,
    refresh_rx: Option<Receiver<Result<FeedData, String>>>,
    pub feishu_status: FeishuStatus,
    pub feishu_syncing: bool,
    feishu_queued: bool,
    feishu_retry_at: Option<DateTime<Utc>>,
    feishu_tx: Option<Sender<FeishuCommand>>,
    feishu_rx: Option<Receiver<FeishuEvent>>,
}

impl App {
    pub fn load() -> Self {
        let data_dir = Store::data_dir();
        let store = Store::load_default();
        let seed_offers = seed::seed_offers();
        let workflow_path = Store::workflow_path();
        let (workflow, workflow_warning) = if workflow_path.exists() {
            match load_override(&workflow_path) {
                Ok(stages) => (stages, None),
                Err(err) => (default_stages(), Some(err)),
            }
        } else {
            (default_stages(), None)
        };
        let (feishu_tx, feishu_rx) = feishu::worker::spawn(data_dir.clone());
        let feishu_config = FeishuConfig::load(&data_dir).unwrap_or_default();
        let feishu_auth = FeishuAuth::load(&data_dir).unwrap_or_default();
        let feishu_ready = feishu_config.configured() && feishu_auth.refresh_valid(Utc::now());
        let feishu_status = if !feishu_config.configured() {
            FeishuStatus::NotConfigured
        } else if feishu_ready {
            FeishuStatus::Synced
        } else {
            FeishuStatus::NeedsAuth
        };
        let mut app = Self {
            store,
            seed: seed_offers,
            offers: Vec::new(),
            workflow,
            workflow_warning,
            clock: Arc::new(SystemClock),
            tab: Tab::Today,
            today_sel: 0,
            credits_sel: 0,
            ideas_sel: 0,
            workflow_sel: 0,
            asset_store: assets::default_store(),
            project_dir: std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")),
            assets: Vec::new(),
            asset_sel: 0,
            selected_agentmd: None,
            selected_skills: BTreeSet::new(),
            asset_report: None,
            filter: OfferFilter::All,
            modals: Vec::new(),
            toast: None,
            status: String::new(),
            should_quit: false,
            seed_fetched_at: seed::SEED_FETCHED_AT,
            data_dir: data_dir.clone(),
            id_counter: 0,
            last_claimable: HashSet::new(),
            refresh_rx: None,
            feishu_status,
            feishu_syncing: false,
            feishu_queued: false,
            feishu_retry_at: None,
            feishu_tx: Some(feishu_tx),
            feishu_rx: Some(feishu_rx),
        };
        if !app.store.state.fetched_offers.is_empty() {
            app.migrate_seed_history();
        }
        app.refresh_offers();
        app.rescan_assets();
        app.sync_claimable_baseline();
        app.evaluate_notify(false);
        app.refresh_rx = Some(feed::spawn_refresh());
        if feishu_ready {
            app.request_sync();
        }
        app
    }

    pub fn for_test(clock: Arc<dyn Clock>) -> Self {
        let store = Store::load(None);
        let seed_offers = seed::seed_offers();
        let offers = store.effective_offers(&seed_offers);
        let mut app = Self {
            store,
            seed: seed_offers,
            offers,
            workflow: default_stages(),
            workflow_warning: None,
            clock,
            tab: Tab::Today,
            today_sel: 0,
            credits_sel: 0,
            ideas_sel: 0,
            workflow_sel: 0,
            asset_store: PathBuf::from("/tmp/dev-workbench-test/agentctl"),
            project_dir: PathBuf::from("/tmp/dev-workbench-test/project"),
            assets: Vec::new(),
            asset_sel: 0,
            selected_agentmd: None,
            selected_skills: BTreeSet::new(),
            asset_report: None,
            filter: OfferFilter::All,
            modals: Vec::new(),
            toast: None,
            status: String::new(),
            should_quit: false,
            seed_fetched_at: seed::SEED_FETCHED_AT,
            data_dir: PathBuf::from("/tmp/dev-workbench-test"),
            id_counter: 0,
            last_claimable: HashSet::new(),
            refresh_rx: None,
            feishu_status: FeishuStatus::NotConfigured,
            feishu_syncing: false,
            feishu_queued: false,
            feishu_retry_at: None,
            feishu_tx: None,
            feishu_rx: None,
        };
        app.sync_claimable_baseline();
        app
    }

    pub fn now(&self) -> DateTime<Utc> {
        self.clock.now()
    }

    pub fn refresh_offers(&mut self) {
        self.offers = self.store.effective_offers(&self.seed);
    }

    fn migrate_seed_history(&mut self) {
        if self.store.state.feed_migrated {
            return;
        }
        let feed = self.store.state.fetched_offers.clone();
        for &(seed_id, needle) in SEED_MATCH_KEYS {
            let Some(target) = feed.iter().find(|offer| offer.name.contains(needle)) else {
                continue;
            };
            if target.id == seed_id {
                continue;
            }
            for grant in &mut self.store.state.grants {
                if grant.offer_id == seed_id {
                    grant.offer_id = target.id.clone();
                    grant.offer_name = target.name.clone();
                }
            }
            if let Some(mut offer) = self.store.state.offer_overrides.remove(seed_id) {
                offer.id = target.id.clone();
                self.store
                    .state
                    .offer_overrides
                    .insert(target.id.clone(), offer);
            }
            if self.store.state.removed_offers.remove(seed_id) {
                self.store.state.removed_offers.insert(target.id.clone());
            }
        }
        self.store.state.feed_migrated = true;
    }

    fn apply_feed(&mut self, data: FeedData) {
        let first = self.store.state.fetched_offers.is_empty();
        let old_ids: HashSet<String> = self.offers.iter().map(|offer| offer.id.clone()).collect();
        let fetched_at = data.fetched_at.clone();
        let count = data.offers.len();
        self.store.state.fetched_offers = data.offers;
        self.store.state.feed_fetched_at = Some(fetched_at.clone());
        self.migrate_seed_history();
        self.refresh_offers();
        let new_ids: HashSet<String> = self.offers.iter().map(|offer| offer.id.clone()).collect();
        self.sync_claimable_baseline();
        self.clamp_selection();
        self.save();
        if first {
            self.toast(format!(
                "资讯已同步：{count} 条（{}）",
                feed::format_fetched_at(&fetched_at)
            ));
        } else {
            let added = new_ids.difference(&old_ids).count();
            let removed = old_ids.difference(&new_ids).count();
            self.toast(format!("资讯已更新：新增 {added} / 移除 {removed}"));
        }
    }

    fn poll_refresh(&mut self) {
        let Some(rx) = self.refresh_rx.take() else {
            return;
        };
        match rx.try_recv() {
            Ok(Ok(data)) => self.apply_feed(data),
            Ok(Err(err)) => self.set_status(format!("资讯刷新失败：{err}")),
            Err(TryRecvError::Empty) => self.refresh_rx = Some(rx),
            Err(TryRecvError::Disconnected) => self.set_status("资讯刷新线程已退出"),
        }
    }

    fn manual_refresh(&mut self) {
        if self.refresh_rx.is_some() {
            self.set_status("资讯刷新已在进行中");
            return;
        }
        self.refresh_rx = Some(feed::spawn_refresh());
        self.toast("正在刷新资讯...");
    }

    pub fn feishu_badge(&self) -> String {
        let pending = self.store.state.feishu.pending_count();
        match &self.feishu_status {
            FeishuStatus::NotConfigured => "未连接".into(),
            FeishuStatus::NeedsAuth => "待授权".into(),
            FeishuStatus::Syncing => "同步中".into(),
            FeishuStatus::Synced => self
                .store
                .state
                .feishu
                .last_sync_at
                .map(|at| format!("已同步 {}", at.with_timezone(&cn_tz()).format("%H:%M")))
                .unwrap_or_else(|| "已连接".into()),
            FeishuStatus::Offline => format!("离线 待传{pending}"),
            FeishuStatus::Failed(_) => "同步失败".into(),
        }
    }

    pub fn feishu_detail(&self) -> String {
        let pending = self.store.state.feishu.pending_count();
        let last = self
            .store
            .state
            .feishu
            .last_sync_at
            .map(|at| at.with_timezone(&cn_tz()).format("%m-%d %H:%M").to_string());
        let mut text = match &self.feishu_status {
            FeishuStatus::NotConfigured => {
                "未连接飞书：在 feishu.toml 填写应用，按 b 连接".to_string()
            }
            FeishuStatus::NeedsAuth => "待授权：按 b 完成飞书授权".to_string(),
            FeishuStatus::Syncing => "正在同步飞书".to_string(),
            FeishuStatus::Synced => last
                .as_deref()
                .map(|at| format!("飞书已同步 · 最近 {at}"))
                .unwrap_or_else(|| "飞书已连接，等待首次同步".into()),
            FeishuStatus::Offline => "飞书离线：本地可继续编辑，联网后自动补传".into(),
            FeishuStatus::Failed(message) => format!("飞书同步失败：{message}"),
        };
        if pending > 0
            && matches!(
                self.feishu_status,
                FeishuStatus::Synced | FeishuStatus::Offline | FeishuStatus::Syncing
            )
        {
            text.push_str(&format!(" · 待上传 {pending}"));
        }
        text
    }

    fn request_sync(&mut self) {
        if self.feishu_tx.is_none() || matches!(self.feishu_status, FeishuStatus::NotConfigured) {
            return;
        }
        if self.feishu_syncing {
            self.feishu_queued = true;
            return;
        }
        self.feishu_syncing = true;
        self.feishu_queued = false;
        self.feishu_retry_at = None;
        self.feishu_status = FeishuStatus::Syncing;
        let sent = self
            .feishu_tx
            .as_ref()
            .is_some_and(|tx| tx.send(FeishuCommand::Sync).is_ok());
        if !sent {
            self.feishu_syncing = false;
            self.feishu_status = FeishuStatus::Failed("同步线程未运行".into());
        }
    }

    fn poll_feishu(&mut self) {
        let Some(rx) = self.feishu_rx.take() else {
            return;
        };
        loop {
            match rx.try_recv() {
                Ok(event) => self.handle_feishu_event(event),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => break,
            }
        }
        self.feishu_rx = Some(rx);

        if !self.feishu_syncing && self.feishu_queued {
            self.feishu_queued = false;
            self.request_sync();
        }
        if !self.feishu_syncing
            && let Some(at) = self.feishu_retry_at
            && self.now() >= at
        {
            self.feishu_retry_at = None;
            self.request_sync();
        }
    }

    fn handle_feishu_event(&mut self, event: FeishuEvent) {
        match event {
            FeishuEvent::RemoteSnapshot { records, fields } => {
                self.on_remote_snapshot(records, fields);
            }
            FeishuEvent::ExecReport(report) => self.apply_exec_report(report),
            FeishuEvent::SyncDone { conflicts, error } => {
                self.feishu_syncing = false;
                match error {
                    Some(err) => self.on_sync_failure(err),
                    None => {
                        self.store.state.feishu.last_sync_at = Some(self.now());
                        self.feishu_status = FeishuStatus::Synced;
                        self.save();
                        let pending = self.store.state.feishu.pending_count();
                        if conflicts > 0 {
                            self.toast(format!("飞书已同步 · 覆盖 {conflicts} 条远端修改"));
                        } else if pending > 0 {
                            self.toast(format!("飞书已同步 · 待上传 {pending}"));
                        } else {
                            self.toast("飞书已同步");
                        }
                        if self.feishu_queued {
                            self.feishu_queued = false;
                            self.request_sync();
                        }
                    }
                }
            }
            FeishuEvent::AuthPrompt {
                url,
                code,
                expires_in,
            } => {
                self.modals
                    .retain(|modal| !matches!(modal, Modal::Feishu(_)));
                self.modals.push(Modal::Feishu(FeishuModal::Authorizing {
                    url,
                    code,
                    expires_in,
                }));
                self.toast("请在浏览器完成飞书授权");
            }
            FeishuEvent::AuthDone(Ok(())) => {
                self.modals
                    .retain(|modal| !matches!(modal, Modal::Feishu(_)));
                self.feishu_status = FeishuStatus::Synced;
                self.toast("已连接飞书");
                self.request_sync();
            }
            FeishuEvent::AuthDone(Err(message)) => {
                let message = feishu::redact(&message);
                self.feishu_status = FeishuStatus::NeedsAuth;
                self.modals
                    .retain(|modal| !matches!(modal, Modal::Feishu(_)));
                self.modals
                    .push(Modal::Feishu(FeishuModal::Error(message.clone())));
                self.set_status(message);
            }
            FeishuEvent::NeedAuth(message) => {
                self.feishu_syncing = false;
                self.feishu_status = FeishuStatus::NeedsAuth;
                self.set_status(feishu::redact(&message));
            }
            FeishuEvent::Failed(err) => {
                self.feishu_syncing = false;
                self.on_sync_failure(err);
            }
        }
    }

    fn on_remote_snapshot(
        &mut self,
        records: Vec<feishu::mapping::RemoteRecord>,
        defs: Vec<feishu::mapping::FieldDef>,
    ) {
        let config = FeishuConfig::load(&self.data_dir).unwrap_or_default();
        let names = match resolve_fields(&defs, &config.field_ids) {
            Ok(names) => names,
            Err(message) => {
                self.feishu_syncing = false;
                self.feishu_status = FeishuStatus::Failed(message.clone());
                self.set_status(message);
                return;
            }
        };
        let plan = feishu::sync::plan(
            &self.store.state.ideas,
            &records,
            &self.store.state.feishu,
            &names,
            &self.workflow,
        );
        let now = self.now();
        let workflow = self.workflow.clone();

        for (idea_id, record) in &plan.remote_updates {
            if let Some(idea) = self
                .store
                .state
                .ideas
                .iter_mut()
                .find(|idea| &idea.id == idea_id)
            {
                let mut updated = from_remote(record, &names, &workflow, now);
                updated.id = idea_id.clone();
                *idea = updated;
            }
        }
        for (idea_id, record_id, last_modified) in &plan.linked {
            if self
                .store
                .state
                .ideas
                .iter()
                .any(|idea| &idea.id == idea_id)
            {
                self.store
                    .state
                    .feishu
                    .set_remote(idea_id, record_id.clone(), *last_modified);
            }
        }
        for record in &plan.imports {
            let idea = from_remote(record, &names, &workflow, now);
            if !self
                .store
                .state
                .ideas
                .iter()
                .any(|existing| existing.id == idea.id)
            {
                self.store.state.feishu.set_remote(
                    &idea.id,
                    record.record_id.clone(),
                    record.last_modified_ms,
                );
                self.store.state.ideas.push(idea);
            }
        }
        for idea_id in &plan.local_removals {
            self.store.state.ideas.retain(|idea| &idea.id != idea_id);
            self.store.state.feishu.records.remove(idea_id);
            if self
                .store
                .state
                .focus
                .as_ref()
                .is_some_and(|focus| &focus.idea_id == idea_id)
            {
                self.store.state.focus = None;
            }
        }
        self.save();
        self.send_execute(plan.actions, plan.conflicts);
    }

    fn send_execute(&mut self, actions: feishu::sync::Actions, conflicts: usize) {
        for action in &actions.creates {
            self.store
                .state
                .feishu
                .records
                .entry(action.idea_id.clone())
                .or_default()
                .pushed_updated_at = Some(action.version);
        }
        for action in &actions.updates {
            let meta = self
                .store
                .state
                .feishu
                .records
                .entry(action.idea_id.clone())
                .or_default();
            meta.record_id = Some(action.record_id.clone());
            meta.pushed_updated_at = Some(action.version);
        }
        self.save();
        let sent = self
            .feishu_tx
            .as_ref()
            .is_some_and(|tx| tx.send(FeishuCommand::Execute(actions, conflicts)).is_ok());
        if !sent {
            self.feishu_syncing = false;
            self.feishu_status = FeishuStatus::Failed("同步线程未运行".into());
        }
    }

    fn apply_exec_report(&mut self, report: feishu::ExecReport) {
        for created in &report.created {
            if let Some(idea) = self
                .store
                .state
                .ideas
                .iter()
                .find(|idea| idea.id == created.idea_id)
            {
                let meta = self
                    .store
                    .state
                    .feishu
                    .records
                    .entry(created.idea_id.clone())
                    .or_default();
                meta.record_id = Some(created.record_id.clone());
                meta.last_modified_ms = created.last_modified_ms;
                meta.pending = if meta.pushed_updated_at == Some(idea.updated_at) {
                    None
                } else {
                    Some(PendingOp::Update)
                };
                meta.pushed_updated_at = None;
            } else {
                self.store.state.feishu.records.remove(&created.idea_id);
                self.store.state.feishu.pending_deletes.push(PendingDelete {
                    idea_id: created.idea_id.clone(),
                    record_id: created.record_id.clone(),
                });
            }
        }
        for (idea_id, last_modified) in &report.updated {
            if let Some(idea) = self
                .store
                .state
                .ideas
                .iter()
                .find(|idea| &idea.id == idea_id)
            {
                let meta = self
                    .store
                    .state
                    .feishu
                    .records
                    .entry(idea_id.clone())
                    .or_default();
                meta.last_modified_ms = *last_modified;
                meta.pending = if meta.pushed_updated_at == Some(idea.updated_at) {
                    None
                } else {
                    Some(PendingOp::Update)
                };
                meta.pushed_updated_at = None;
            }
        }
        for idea_id in &report.deleted {
            self.store.state.feishu.records.remove(idea_id);
            self.store
                .state
                .feishu
                .pending_deletes
                .retain(|pending| &pending.idea_id != idea_id);
        }
        self.save();
    }

    fn on_sync_failure(&mut self, err: ApiError) {
        self.feishu_syncing = false;
        let message = feishu::redact(&err.message);
        match err.kind {
            FeishuErrorKind::Auth => {
                self.feishu_retry_at = None;
                self.feishu_status = FeishuStatus::NeedsAuth;
                self.set_status("飞书授权过期：按 b 重新授权");
            }
            FeishuErrorKind::Network => {
                self.feishu_status = FeishuStatus::Offline;
                self.set_status(format!("飞书离线：{message}"));
                self.feishu_retry_at = Some(self.now() + Duration::seconds(60));
            }
            _ => {
                self.feishu_retry_at = None;
                self.feishu_status = FeishuStatus::Failed(message.clone());
                self.set_status(message);
            }
        }
    }

    fn open_feishu(&mut self) {
        let config = FeishuConfig::load(&self.data_dir).unwrap_or_default();
        if !config.configured() {
            self.feishu_status = FeishuStatus::NotConfigured;
            self.modals
                .retain(|modal| !matches!(modal, Modal::Feishu(_)));
            self.modals.push(Modal::Feishu(FeishuModal::NotConfigured));
            return;
        }
        self.feishu_status = FeishuStatus::NeedsAuth;
        self.modals
            .retain(|modal| !matches!(modal, Modal::Feishu(_)));
        self.modals.push(Modal::Feishu(FeishuModal::Authorizing {
            url: String::new(),
            code: "正在请求飞书授权…".into(),
            expires_in: 0,
        }));
        let sent = self
            .feishu_tx
            .as_ref()
            .is_some_and(|tx| tx.send(FeishuCommand::BeginAuth).is_ok());
        if !sent {
            self.modals
                .retain(|modal| !matches!(modal, Modal::Feishu(_)));
            self.modals.push(Modal::Feishu(FeishuModal::Error(
                "飞书同步线程未运行".into(),
            )));
        }
    }

    pub fn update(&mut self, msg: Msg) {
        match msg {
            Msg::Tick => {
                self.poll_refresh();
                self.poll_feishu();
                let ready = self.evaluate_notify(true);
                let current = self.current_claimable_ids();
                let new_count = current.difference(&self.last_claimable).count();
                self.last_claimable = current;
                if let Some(message) = ready {
                    self.toast(message);
                } else if new_count > 0 {
                    self.toast(format!("可以领：{new_count} 项窗口已刷新"));
                }
                if let Some(toast) = &self.toast
                    && toast.until <= self.now()
                {
                    self.toast = None;
                }
            }
        }
    }

    pub fn handle_key(&mut self, key: KeyEvent) {
        if key.kind == KeyEventKind::Release {
            return;
        }
        if !self.modals.is_empty() {
            let modal = self.modals.pop().expect("modal");
            if let Some(next) = self.handle_modal(key, modal) {
                self.modals.push(next);
            }
            return;
        }

        match key.code {
            KeyCode::Char('q') => self.should_quit = true,
            KeyCode::Char('?') => self.modals.push(Modal::Help),
            KeyCode::Char('1') => self.set_tab(Tab::Today),
            KeyCode::Char('2') => self.set_tab(Tab::Credits),
            KeyCode::Char('3') => self.set_tab(Tab::Ideas),
            KeyCode::Char('4') => self.set_tab(Tab::Workflow),
            KeyCode::Char('5') => self.set_tab(Tab::Assets),
            KeyCode::Tab => self.set_tab(self.tab.next()),
            KeyCode::BackTab => self.set_tab(self.tab.prev()),
            KeyCode::Esc => self.status.clear(),
            KeyCode::Down | KeyCode::Char('j') => self.move_selection(1),
            KeyCode::Up | KeyCode::Char('k') => self.move_selection(-1),
            KeyCode::Right | KeyCode::Char('l') => self.move_horizontal(1),
            KeyCode::Left | KeyCode::Char('h') => self.move_horizontal(-1),
            KeyCode::Char(' ') => {
                if self.tab == Tab::Assets {
                    self.toggle_asset_selection();
                } else {
                    self.claim_selected();
                }
            }
            KeyCode::Char('c') => {
                if self.tab == Tab::Assets {
                    self.copy_assets();
                }
            }
            KeyCode::Enter => self.request_start(),
            KeyCode::Char('u') => self.unclaim_selected(),
            KeyCode::Char('o') => self.open_selected_link(),
            KeyCode::Char('n') => self.new_item(),
            KeyCode::Char('e') => self.edit_selected(),
            KeyCode::Char('d') => self.delete_selected(),
            KeyCode::Char('s') => self.set_focus(),
            KeyCode::Char('p') => self.request_stage_move(),
            KeyCode::Char('L') => self.edit_idea_link(),
            KeyCode::Char('P') => self.move_stage(-1),
            KeyCode::Char('x') => self.toggle_shelved(),
            KeyCode::Char('f') => {
                self.filter = self.filter.next();
                self.credits_sel = 0;
            }
            KeyCode::Char('r') => {
                if self.tab == Tab::Assets {
                    self.rescan_assets();
                    self.toast(format!("资产库已重新扫描：{} 个单元", self.assets.len()));
                } else if self.tab == Tab::Ideas {
                    if matches!(self.feishu_status, FeishuStatus::NotConfigured) {
                        self.open_feishu();
                    } else if self.feishu_syncing {
                        self.set_status("飞书同步已在进行中");
                    } else {
                        self.request_sync();
                        self.toast("正在同步飞书...");
                    }
                } else {
                    self.manual_refresh();
                }
            }
            KeyCode::Char('b') => self.open_feishu(),
            _ => {}
        }
    }

    fn handle_modal(&mut self, key: KeyEvent, modal: Modal) -> Option<Modal> {
        match modal {
            Modal::Help => {
                if matches!(
                    key.code,
                    KeyCode::Esc | KeyCode::Char('q') | KeyCode::Char('?')
                ) {
                    None
                } else {
                    Some(Modal::Help)
                }
            }
            Modal::ConfirmDelete(target) => match key.code {
                KeyCode::Char('y') | KeyCode::Char('Y') => {
                    self.apply_delete(target);
                    None
                }
                KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc => None,
                _ => Some(Modal::ConfirmDelete(target)),
            },
            Modal::ConfirmStage(confirm) => match key.code {
                KeyCode::Char('y') | KeyCode::Char('Y') => {
                    self.apply_stage_move(&confirm.idea_id, &confirm.to_id);
                    None
                }
                KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc => None,
                _ => Some(Modal::ConfirmStage(confirm)),
            },
            Modal::ConfirmStart(confirm) => match key.code {
                KeyCode::Char('y') | KeyCode::Char('Y') => {
                    self.apply_start(&confirm.idea_id);
                    None
                }
                KeyCode::Char('n') | KeyCode::Char('N') | KeyCode::Esc => None,
                _ => Some(Modal::ConfirmStart(confirm)),
            },
            Modal::IdeaLink(mut form) => match key.code {
                KeyCode::Esc => None,
                KeyCode::Enter => {
                    self.apply_idea_link(&form);
                    None
                }
                KeyCode::Backspace => {
                    form.value.pop();
                    Some(Modal::IdeaLink(form))
                }
                KeyCode::Char(ch) if !ch.is_control() => {
                    form.value.push(ch);
                    Some(Modal::IdeaLink(form))
                }
                _ => Some(Modal::IdeaLink(form)),
            },
            Modal::Feishu(modal) => match modal {
                FeishuModal::NotConfigured => match key.code {
                    KeyCode::Esc => None,
                    KeyCode::Enter | KeyCode::Char('b') => {
                        self.open_feishu();
                        None
                    }
                    _ => Some(Modal::Feishu(FeishuModal::NotConfigured)),
                },
                FeishuModal::Authorizing {
                    url,
                    code,
                    expires_in,
                } => match key.code {
                    KeyCode::Esc => {
                        if let Some(tx) = &self.feishu_tx {
                            let _ = tx.send(FeishuCommand::CancelAuth);
                        }
                        None
                    }
                    KeyCode::Char('o') => {
                        if !url.is_empty()
                            && let Err(err) = open_url(&url)
                        {
                            self.set_status(format!("打开授权链接失败: {err}"));
                        }
                        Some(Modal::Feishu(FeishuModal::Authorizing {
                            url,
                            code,
                            expires_in,
                        }))
                    }
                    _ => Some(Modal::Feishu(FeishuModal::Authorizing {
                        url,
                        code,
                        expires_in,
                    })),
                },
                FeishuModal::Error(message) => match key.code {
                    KeyCode::Esc => None,
                    KeyCode::Enter | KeyCode::Char('b') => {
                        self.open_feishu();
                        None
                    }
                    _ => Some(Modal::Feishu(FeishuModal::Error(message))),
                },
            },
            Modal::Offer(mut form) => match key.code {
                KeyCode::Esc => None,
                KeyCode::Tab | KeyCode::Down => {
                    form.focus = (form.focus + 1) % form.field_count();
                    Some(Modal::Offer(form))
                }
                KeyCode::BackTab | KeyCode::Up => {
                    form.focus = (form.focus + form.field_count() - 1) % form.field_count();
                    Some(Modal::Offer(form))
                }
                KeyCode::Right => {
                    form.cycle_selector(1);
                    Some(Modal::Offer(form))
                }
                KeyCode::Left => {
                    form.cycle_selector(-1);
                    Some(Modal::Offer(form))
                }
                KeyCode::Enter => match self.submit_offer(&form) {
                    Ok(()) => None,
                    Err(err) => {
                        self.set_status(err);
                        Some(Modal::Offer(form))
                    }
                },
                KeyCode::Backspace => {
                    form.pop_char();
                    Some(Modal::Offer(form))
                }
                KeyCode::Char(ch) if !ch.is_control() => {
                    form.push_char(ch);
                    Some(Modal::Offer(form))
                }
                _ => Some(Modal::Offer(form)),
            },
            Modal::Idea(mut form) => {
                if key.modifiers.contains(KeyModifiers::CONTROL)
                    && matches!(key.code, KeyCode::Char('s') | KeyCode::Char('S'))
                {
                    return match self.submit_idea(&form) {
                        Ok(()) => None,
                        Err(err) => {
                            self.set_status(err);
                            Some(Modal::Idea(form))
                        }
                    };
                }
                match key.code {
                    KeyCode::Esc => None,
                    KeyCode::Tab | KeyCode::BackTab => {
                        form.focus = (form.focus + 1) % form.field_count();
                        Some(Modal::Idea(form))
                    }
                    KeyCode::Enter if form.focus == 1 => match self.submit_idea(&form) {
                        Ok(()) => None,
                        Err(err) => {
                            self.set_status(err);
                            Some(Modal::Idea(form))
                        }
                    },
                    KeyCode::Enter => {
                        form.insert_char('\n');
                        Some(Modal::Idea(form))
                    }
                    KeyCode::Backspace => {
                        form.pop_char();
                        Some(Modal::Idea(form))
                    }
                    KeyCode::Delete => {
                        if form.focus == 0 {
                            form.delete();
                        }
                        Some(Modal::Idea(form))
                    }
                    KeyCode::Left if form.focus == 0 => {
                        form.move_left();
                        Some(Modal::Idea(form))
                    }
                    KeyCode::Right if form.focus == 0 => {
                        form.move_right();
                        Some(Modal::Idea(form))
                    }
                    KeyCode::Home if form.focus == 0 => {
                        form.move_home();
                        Some(Modal::Idea(form))
                    }
                    KeyCode::End if form.focus == 0 => {
                        form.move_end();
                        Some(Modal::Idea(form))
                    }
                    KeyCode::Up if form.focus == 0 => {
                        form.move_up();
                        Some(Modal::Idea(form))
                    }
                    KeyCode::Down if form.focus == 0 => {
                        form.move_down();
                        Some(Modal::Idea(form))
                    }
                    KeyCode::Char(ch) if !ch.is_control() => {
                        form.push_char(ch);
                        Some(Modal::Idea(form))
                    }
                    _ => Some(Modal::Idea(form)),
                }
            }
        }
    }

    fn submit_offer(&mut self, form: &OfferForm) -> Result<(), String> {
        let is_edit = form.mode == FormMode::Edit;
        let id = form.id.clone().unwrap_or_else(|| self.next_id("offer"));
        let offer = form.to_offer(id)?;
        self.store.upsert_offer(offer);
        self.refresh_offers();
        self.sync_claimable_baseline();
        self.clamp_selection();
        self.save();
        self.toast(if is_edit {
            "条目已更新"
        } else {
            "条目已添加"
        });
        Ok(())
    }

    #[cfg(test)]
    pub(crate) fn submit_idea_for_test(&mut self, form: &IdeaForm) -> Result<(), String> {
        self.submit_idea(form)
    }

    fn submit_idea(&mut self, form: &IdeaForm) -> Result<(), String> {
        let now = self.now();
        let (idea_id, op) = match &form.id {
            Some(id) => {
                let idea = self
                    .store
                    .state
                    .ideas
                    .iter_mut()
                    .find(|idea| &idea.id == id)
                    .ok_or("找不到灵感")?;
                form.apply_to(idea, now)?;
                self.toast("灵感已更新");
                (id.clone(), PendingOp::Update)
            }
            None => {
                let id = self.next_id("idea");
                let mut idea = Idea::new(id.clone(), String::new(), now);
                form.apply_to(&mut idea, now)?;
                self.store.state.ideas.push(idea);
                self.toast("灵感已记录");
                (id, PendingOp::Create)
            }
        };
        self.store.state.feishu.mark_pending(&idea_id, op);
        self.clamp_selection();
        self.save();
        self.request_sync();
        Ok(())
    }

    fn apply_delete(&mut self, target: DeleteTarget) {
        let mut sync_needed = false;
        match target {
            DeleteTarget::Offer(id) => {
                self.store.remove_offer(&id);
                self.refresh_offers();
                self.sync_claimable_baseline();
                self.toast("条目已删除，历史流水保留");
            }
            DeleteTarget::Idea(id) => {
                sync_needed = self.store.state.feishu.queue_delete(&id);
                self.store.state.ideas.retain(|idea| idea.id != id);
                if self
                    .store
                    .state
                    .focus
                    .as_ref()
                    .is_some_and(|focus| focus.idea_id == id)
                {
                    self.store.state.focus = None;
                }
                self.toast("灵感已删除");
            }
        }
        self.clamp_selection();
        self.save();
        if sync_needed {
            self.request_sync();
        }
    }

    fn set_tab(&mut self, tab: Tab) {
        self.tab = tab;
        if tab == Tab::Assets {
            self.rescan_assets();
        }
        self.clamp_selection();
    }

    pub fn rescan_assets(&mut self) {
        self.assets = assets::scan_store(&self.asset_store);
        let agent_names: BTreeSet<&str> = self
            .assets
            .iter()
            .filter(|unit| unit.kind == AssetKind::AgentMd)
            .map(|unit| unit.name.as_str())
            .collect();
        let skill_names: BTreeSet<&str> = self
            .assets
            .iter()
            .filter(|unit| unit.kind == AssetKind::Skill)
            .map(|unit| unit.name.as_str())
            .collect();
        if let Some(name) = self.selected_agentmd.as_deref()
            && !agent_names.contains(name)
        {
            self.selected_agentmd = None;
        }
        self.selected_skills
            .retain(|name| skill_names.contains(name.as_str()));
        self.asset_sel = clamp_index(self.asset_sel, self.assets.len());
    }

    pub fn selected_asset(&self) -> Option<&AssetUnit> {
        self.assets.get(self.asset_sel)
    }

    pub fn toggle_asset_selection(&mut self) {
        let Some((kind, name)) = self
            .assets
            .get(self.asset_sel)
            .map(|unit| (unit.kind, unit.name.clone()))
        else {
            return;
        };
        match kind {
            AssetKind::AgentMd => {
                if self.selected_agentmd.as_deref() == Some(name.as_str()) {
                    self.selected_agentmd = None;
                } else {
                    self.selected_agentmd = Some(name);
                }
            }
            AssetKind::Skill => {
                if !self.selected_skills.remove(&name) {
                    self.selected_skills.insert(name);
                }
            }
        }
    }

    pub fn copy_assets(&mut self) {
        if self.selected_agentmd.is_none() && self.selected_skills.is_empty() {
            self.set_status("先选择要复制的资产");
            return;
        }
        let report = assets::copy_selected(
            &self.project_dir,
            &self.assets,
            self.selected_agentmd.as_deref(),
            &self.selected_skills,
        );
        self.toast(report.summary());
        self.asset_report = Some(report);
    }

    fn list_len(&self) -> usize {
        match self.tab {
            Tab::Today => self.claimable_offers().len(),
            Tab::Credits => self.filtered_offers().len(),
            Tab::Ideas => self.store.state.ideas.len(),
            Tab::Workflow => self.workflow.len(),
            Tab::Assets => self.assets.len(),
        }
    }

    fn clamp_selection(&mut self) {
        let len = self.list_len();
        match self.tab {
            Tab::Today => self.today_sel = clamp_index(self.today_sel, len),
            Tab::Credits => self.credits_sel = clamp_index(self.credits_sel, len),
            Tab::Ideas => self.ideas_sel = clamp_index(self.ideas_sel, len),
            Tab::Workflow => self.workflow_sel = clamp_index(self.workflow_sel, len),
            Tab::Assets => self.asset_sel = clamp_index(self.asset_sel, len),
        }
    }

    fn move_selection(&mut self, delta: isize) {
        let len = self.list_len();
        if len == 0 {
            return;
        }
        let current = match self.tab {
            Tab::Today => &mut self.today_sel,
            Tab::Credits => &mut self.credits_sel,
            Tab::Ideas => &mut self.ideas_sel,
            Tab::Workflow => &mut self.workflow_sel,
            Tab::Assets => &mut self.asset_sel,
        };
        *current = ((*current as isize + delta).rem_euclid(len as isize)) as usize;
    }

    fn move_horizontal(&mut self, delta: isize) {
        if self.tab == Tab::Workflow {
            self.move_selection(delta);
        }
    }

    pub fn filtered_offers(&self) -> Vec<&Offer> {
        let now = self.now();
        self.offers
            .iter()
            .filter(|offer| match self.filter {
                OfferFilter::All => true,
                OfferFilter::Claimable => {
                    offer.status(&self.store.state.grants, now) == OfferStatus::Claimable
                }
                OfferFilter::Claimed => {
                    offer.status(&self.store.state.grants, now) == OfferStatus::Claimed
                }
            })
            .collect()
    }

    pub fn claimable_offers(&self) -> Vec<&Offer> {
        let now = self.now();
        self.offers
            .iter()
            .filter(|offer| offer.status(&self.store.state.grants, now) == OfferStatus::Claimable)
            .collect()
    }

    pub fn selected_offer(&self) -> Option<&Offer> {
        match self.tab {
            Tab::Today => self.claimable_offers().get(self.today_sel).copied(),
            Tab::Credits => self.filtered_offers().get(self.credits_sel).copied(),
            _ => None,
        }
    }

    pub fn selected_idea(&self) -> Option<&Idea> {
        self.store.state.ideas.get(self.ideas_sel)
    }

    pub fn selected_stage(&self) -> Option<&WorkflowStage> {
        self.workflow.get(self.workflow_sel)
    }

    fn selected_offer_id(&self) -> Option<String> {
        self.selected_offer().map(|offer| offer.id.clone())
    }

    pub fn claim_selected(&mut self) {
        if let Some(id) = self.selected_offer_id() {
            self.claim_offer(&id);
        }
    }

    pub fn claim_offer(&mut self, offer_id: &str) {
        let now = self.now();
        let Some(offer) = self
            .offers
            .iter()
            .find(|offer| offer.id == offer_id)
            .cloned()
        else {
            return;
        };
        match offer.status(&self.store.state.grants, now) {
            OfferStatus::Expired => {
                self.set_status("该活动已结束");
                return;
            }
            OfferStatus::Claimed => {
                self.set_status("本周期已领取");
                return;
            }
            OfferStatus::Claimable => {}
        }
        let (cycle_start, _) = offer.cycle_bounds(&self.store.state.grants, now);
        let grant = Grant::from_offer(self.next_id("grant"), &offer, now, cycle_start);
        let amount = grant.amount;
        let unit = grant.unit.clone();
        self.store.add_grant(grant);
        self.sync_claimable_baseline();
        let ready = self.evaluate_notify(true);
        self.save();
        let mut message = format!("已领取 {} {}", format_amount(amount), unit);
        if let Some(extra) = ready {
            message.push('；');
            message.push_str(&extra);
        }
        self.toast(message);
        self.clamp_selection();
    }

    pub fn unclaim_selected(&mut self) {
        let Some(id) = self.selected_offer_id() else {
            return;
        };
        if self.store.remove_last_grant_for(&id).is_some() {
            self.sync_claimable_baseline();
            self.save();
            self.toast("已撤销最近一次领取");
            self.clamp_selection();
        } else {
            self.set_status("没有可撤销的领取记录");
        }
    }

    fn open_selected_link(&mut self) {
        let Some(offer) = self.selected_offer() else {
            return;
        };
        let Some(link) = offer.link.clone() else {
            self.set_status("该条目没有链接");
            return;
        };
        match open_url(&link) {
            Ok(()) => self.toast("已交给系统浏览器打开"),
            Err(err) => self.set_status(format!("打开链接失败: {err}")),
        }
    }

    fn new_item(&mut self) {
        match self.tab {
            Tab::Credits => self.modals.push(Modal::Offer(Box::default())),
            Tab::Ideas => self.modals.push(Modal::Idea(IdeaForm::new())),
            Tab::Today => self.modals.push(Modal::Idea(IdeaForm::new())),
            Tab::Workflow => self.set_status("流程定义由 workflow.toml 管理"),
            Tab::Assets => {}
        }
    }

    fn edit_selected(&mut self) {
        match self.tab {
            Tab::Credits | Tab::Today => {
                if let Some(offer) = self.selected_offer() {
                    let form = OfferForm::from_offer(offer);
                    self.modals.push(Modal::Offer(Box::new(form)));
                }
            }
            Tab::Ideas => {
                if let Some(idea) = self.selected_idea() {
                    let form = IdeaForm::from_idea(idea);
                    self.modals.push(Modal::Idea(form));
                }
            }
            Tab::Workflow | Tab::Assets => {}
        }
    }

    fn delete_selected(&mut self) {
        match self.tab {
            Tab::Credits | Tab::Today => {
                if let Some(offer) = self.selected_offer() {
                    self.modals
                        .push(Modal::ConfirmDelete(DeleteTarget::Offer(offer.id.clone())));
                }
            }
            Tab::Ideas => {
                if let Some(idea) = self.selected_idea() {
                    self.modals
                        .push(Modal::ConfirmDelete(DeleteTarget::Idea(idea.id.clone())));
                }
            }
            Tab::Workflow | Tab::Assets => {}
        }
    }

    fn set_focus(&mut self) {
        if self.tab != Tab::Ideas {
            return;
        }
        if let Some(idea) = self.selected_idea() {
            self.store.state.focus = Some(Focus {
                idea_id: idea.id.clone(),
            });
            self.save();
            self.toast("已设为当前专注");
        }
    }

    fn request_stage_move(&mut self) {
        if self.tab != Tab::Ideas {
            return;
        }
        let Some(idea) = self.selected_idea() else {
            return;
        };
        let idea_id = idea.id.clone();
        let current = idea.stage.clone();
        let Some(index) = stage_index(&self.workflow, &current) else {
            return;
        };
        if index + 1 >= self.workflow.len() {
            self.set_status("已经是最后一个阶段");
            return;
        }
        self.modals.push(Modal::ConfirmStage(StageMoveConfirm {
            idea_id,
            from_name: self.workflow[index].name.clone(),
            to_id: self.workflow[index + 1].id.clone(),
            to_name: self.workflow[index + 1].name.clone(),
            exit: self.workflow[index].exit.clone(),
        }));
    }

    fn move_stage(&mut self, delta: isize) {
        if self.tab != Tab::Ideas {
            return;
        }
        let Some(id) = self.selected_idea().map(|idea| idea.id.clone()) else {
            return;
        };
        let current = self
            .store
            .state
            .ideas
            .iter()
            .find(|idea| idea.id == id)
            .map(|idea| idea.stage.clone());
        let Some(current) = current else {
            return;
        };
        let Some(index) = stage_index(&self.workflow, &current) else {
            return;
        };
        let next = index as isize + delta;
        if next < 0 || next as usize >= self.workflow.len() {
            return;
        }
        let next_id = self.workflow[next as usize].id.clone();
        self.apply_stage_move(&id, &next_id);
    }

    fn edit_idea_link(&mut self) {
        if self.tab != Tab::Ideas {
            return;
        }
        let Some(idea) = self.selected_idea() else {
            return;
        };
        self.modals.push(Modal::IdeaLink(IdeaLinkForm {
            idea_id: idea.id.clone(),
            value: idea.link.clone().unwrap_or_default(),
        }));
    }

    fn apply_idea_link(&mut self, form: &IdeaLinkForm) {
        let now = self.now();
        let mut touched = false;
        if let Some(idea) = self
            .store
            .state
            .ideas
            .iter_mut()
            .find(|idea| idea.id == form.idea_id)
        {
            let value = form.value.trim();
            idea.link = if value.is_empty() {
                None
            } else {
                Some(value.to_string())
            };
            idea.updated_at = now;
            touched = true;
        }
        if touched {
            self.store
                .state
                .feishu
                .mark_pending(&form.idea_id, PendingOp::Update);
            self.save();
            self.request_sync();
            self.toast("关联变更已更新");
        }
    }

    fn request_start(&mut self) {
        if self.tab != Tab::Ideas {
            return;
        }
        let Some(idea) = self.selected_idea() else {
            return;
        };
        if matches!(idea.stage.as_str(), "execute" | "verify" | "archive") {
            self.set_status("已经在执行或之后");
            return;
        }
        self.modals.push(Modal::ConfirmStart(StartConfirm {
            idea_id: idea.id.clone(),
            title: idea.title.clone(),
            from_name: self.stage_name_of(&idea.stage).to_string(),
        }));
    }

    fn apply_start(&mut self, idea_id: &str) {
        let Some(execute) = self
            .workflow
            .iter()
            .find(|stage| stage.id == crate::domain::idea::STAGE_EXECUTE)
            .map(|stage| stage.id.clone())
        else {
            self.set_status("流程定义中没有执行阶段");
            return;
        };
        self.apply_stage_move(idea_id, &execute);
        self.toast("已开工");
    }

    fn apply_stage_move(&mut self, idea_id: &str, to_id: &str) {
        let now = self.now();
        let Some(idea) = self
            .store
            .state
            .ideas
            .iter_mut()
            .find(|idea| idea.id == idea_id)
        else {
            return;
        };
        idea.stage = to_id.to_string();
        idea.stage_unconfirmed = false;
        idea.updated_at = now;
        let label = self.stage_name_of(to_id).to_string();
        self.store
            .state
            .feishu
            .mark_pending(idea_id, PendingOp::Update);
        self.save();
        self.request_sync();
        self.toast(format!("阶段已切换为 {label}"));
    }

    fn toggle_shelved(&mut self) {
        if self.tab != Tab::Ideas {
            return;
        }
        let Some(id) = self.selected_idea().map(|idea| idea.id.clone()) else {
            return;
        };
        let now = self.now();
        let mut changed = false;
        let mut shelved = false;
        if let Some(idea) = self.store.state.ideas.iter_mut().find(|idea| idea.id == id) {
            idea.shelved = !idea.shelved;
            idea.updated_at = now;
            shelved = idea.shelved;
            changed = true;
        }
        if changed {
            self.store.state.feishu.mark_pending(&id, PendingOp::Update);
            self.save();
            self.request_sync();
            self.toast(if shelved {
                "已搁置"
            } else {
                "已取消搁置"
            });
        }
    }

    pub fn evaluate_notify(&mut self, announce: bool) -> Option<String> {
        let now = self.now();
        let has = self
            .store
            .state
            .grants
            .iter()
            .any(|grant| grant.is_valid(now));
        if has && !self.store.state.notify.quota_available {
            self.store.state.notify.quota_available = true;
            let mut message = None;
            if announce {
                let waiting = self.waiting_ideas().len();
                if waiting > 0 {
                    let ready = self.ready_waiting_count();
                    message = Some(format!("可以开工：{ready} 个灵感已就绪"));
                }
            }
            self.save();
            return message;
        }
        if !has && self.store.state.notify.quota_available {
            self.store.state.notify.quota_available = false;
            self.save();
        }
        None
    }

    pub fn waiting_ideas(&self) -> Vec<&Idea> {
        self.store
            .state
            .ideas
            .iter()
            .filter(|idea| idea.is_waiting())
            .collect()
    }

    pub fn ready_waiting_count(&self) -> usize {
        let now = self.now();
        self.waiting_ideas()
            .iter()
            .filter(|idea| verdict(idea, &self.store.state.grants, now).is_ready())
            .count()
    }

    pub fn balances(&self) -> crate::domain::Balance {
        balances(&self.store.state.grants, self.now())
    }

    pub fn expiring(&self) -> Vec<&Grant> {
        expiring(&self.store.state.grants, self.now(), 5)
    }

    pub fn has_valid_quota(&self) -> bool {
        self.store
            .state
            .grants
            .iter()
            .any(|grant| grant.is_valid(self.now()))
    }

    fn current_claimable_ids(&self) -> HashSet<String> {
        let now = self.now();
        self.offers
            .iter()
            .filter(|offer| offer.status(&self.store.state.grants, now) == OfferStatus::Claimable)
            .map(|offer| offer.id.clone())
            .collect()
    }

    fn sync_claimable_baseline(&mut self) {
        self.last_claimable = self.current_claimable_ids();
    }

    pub fn banner(&self) -> String {
        let waiting = self.waiting_ideas().len();
        let ready = self.ready_waiting_count();
        if self.has_valid_quota() && waiting > 0 {
            format!("可以开工：已有有效额度，{ready}/{waiting} 个等待中的灵感就绪")
        } else if self.has_valid_quota() {
            "有额度，暂无等待中的灵感；按 n 记录一个想法".to_string()
        } else {
            "暂无有效额度：先领取，或先记下灵感等额度".to_string()
        }
    }

    pub fn idea_readiness(&self, idea: &Idea) -> Readiness {
        verdict(idea, &self.store.state.grants, self.now())
    }

    pub fn readiness_label(&self, idea: &Idea) -> String {
        match self.idea_readiness(idea) {
            Readiness::Ready {
                trigger: Some(Trigger { unit, amount }),
            } => {
                format!("可以开工 · {}{}", format_amount(amount), unit)
            }
            Readiness::Ready { trigger: None } => "可以开工".to_string(),
            Readiness::Blocked { short_by, .. } if short_by > 0 => {
                format!("额度不足 · 差 {}", format_amount(short_by))
            }
            Readiness::Blocked { .. } => "无有效额度".to_string(),
            Readiness::Unconfirmed { estimate_unit } => {
                format!("额度待确认 · 需 {estimate_unit}")
            }
        }
    }

    pub fn stage_name_of<'a>(&'a self, id: &'a str) -> &'a str {
        stage_name(&self.workflow, id)
    }

    pub fn focus_idea(&self) -> Option<&Idea> {
        let focus = self.store.state.focus.as_ref()?;
        self.store
            .state
            .ideas
            .iter()
            .find(|idea| idea.id == focus.idea_id)
    }

    pub fn stage_counts(&self) -> Vec<usize> {
        self.workflow
            .iter()
            .map(|stage| {
                self.store
                    .state
                    .ideas
                    .iter()
                    .filter(|idea| idea.stage == stage.id)
                    .count()
            })
            .collect()
    }

    pub fn offer_by_id(&self, id: &str) -> Option<&Offer> {
        self.offers.iter().find(|offer| offer.id == id)
    }

    pub fn grant_remaining_label(&self, grant: &Grant) -> String {
        format!("{} {}", format_amount(grant.remaining()), grant.unit)
    }

    pub fn add_idea(&mut self, title: &str) -> String {
        let id = self.next_id("idea");
        let idea = Idea::new(id.clone(), title.to_string(), self.now());
        self.store.state.ideas.push(idea);
        self.store.state.feishu.mark_pending(&id, PendingOp::Create);
        self.save();
        self.request_sync();
        id
    }

    pub fn add_manual_offer(&mut self, offer: Offer) {
        self.store.upsert_offer(offer);
        self.refresh_offers();
        self.save();
    }

    pub fn toast(&mut self, text: impl Into<String>) {
        self.toast = Some(Toast {
            text: text.into(),
            until: self.now() + Duration::seconds(6),
        });
        self.status.clear();
    }

    pub fn set_status(&mut self, text: impl Into<String>) {
        self.status = text.into();
    }

    pub fn save(&mut self) {
        if let Err(err) = self.store.save() {
            self.status = err;
        }
    }

    fn next_id(&mut self, prefix: &str) -> String {
        self.id_counter += 1;
        format!(
            "{prefix}-{}-{}",
            self.now().timestamp_millis(),
            self.id_counter
        )
    }
}

fn clamp_index(index: usize, len: usize) -> usize {
    if len == 0 { 0 } else { index.min(len - 1) }
}

fn open_url(url: &str) -> std::io::Result<()> {
    #[cfg(target_os = "linux")]
    {
        Command::new("xdg-open").arg(url).spawn().map(|_| ())
    }
    #[cfg(target_os = "macos")]
    {
        Command::new("open").arg(url).spawn().map(|_| ())
    }
    #[cfg(target_os = "windows")]
    {
        Command::new("cmd")
            .args(["/C", "start", "", url])
            .spawn()
            .map(|_| ())
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", target_os = "windows")))]
    {
        let _ = url;
        Err(std::io::Error::other("unsupported platform"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::domain::{FixedClock, Readiness};
    use crate::store::State;
    use chrono::{TimeZone, Utc};
    use std::sync::mpsc::channel;

    fn at(y: i32, m: u32, d: u32, h: u32, min: u32) -> DateTime<Utc> {
        cn_tz()
            .with_ymd_and_hms(y, m, d, h, min, 0)
            .single()
            .unwrap()
            .with_timezone(&Utc)
    }

    fn app() -> (App, Arc<FixedClock>) {
        let clock = Arc::new(FixedClock::new(at(2026, 12, 2, 11, 0)));
        (App::for_test(clock.clone()), clock)
    }

    fn press(app: &mut App, code: KeyCode) {
        app.handle_key(KeyEvent::new(code, crossterm::event::KeyModifiers::NONE));
    }

    #[test]
    fn number_keys_switch_tabs() {
        let (mut app, _) = app();
        press(&mut app, KeyCode::Char('2'));
        assert_eq!(app.tab, Tab::Credits);
        press(&mut app, KeyCode::Char('3'));
        assert_eq!(app.tab, Tab::Ideas);
        press(&mut app, KeyCode::Char('4'));
        assert_eq!(app.tab, Tab::Workflow);
        press(&mut app, KeyCode::Char('5'));
        assert_eq!(app.tab, Tab::Assets);
        press(&mut app, KeyCode::Tab);
        assert_eq!(app.tab, Tab::Today);
        press(&mut app, KeyCode::BackTab);
        assert_eq!(app.tab, Tab::Assets);
    }

    #[test]
    fn asset_selection_is_single_for_agentmd_and_multi_for_skills() {
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path().join("agentctl");
        std::fs::create_dir_all(store.join("agentmd")).unwrap();
        std::fs::write(store.join("agentmd/a.md"), "a").unwrap();
        std::fs::write(store.join("agentmd/b.md"), "b").unwrap();
        for name in ["one", "two"] {
            std::fs::create_dir_all(store.join("skills").join(name)).unwrap();
            std::fs::write(
                store.join("skills").join(name).join("SKILL.md"),
                "---\n---\n",
            )
            .unwrap();
        }

        let (mut app, _) = app();
        app.asset_store = store;
        app.rescan_assets();
        app.tab = Tab::Assets;
        assert_eq!(app.assets.len(), 4);

        app.asset_sel = 0;
        app.toggle_asset_selection();
        assert_eq!(app.selected_agentmd.as_deref(), Some("a"));
        app.asset_sel = 1;
        app.toggle_asset_selection();
        assert_eq!(app.selected_agentmd.as_deref(), Some("b"));

        app.asset_sel = 2;
        app.toggle_asset_selection();
        app.asset_sel = 3;
        app.toggle_asset_selection();
        assert_eq!(app.selected_skills.len(), 2);
        app.asset_sel = 2;
        app.toggle_asset_selection();
        assert_eq!(app.selected_skills.len(), 1);
    }

    #[test]
    fn rescan_drops_vanished_selection_and_keeps_others() {
        let dir = tempfile::tempdir().unwrap();
        let store = dir.path().join("agentctl");
        std::fs::create_dir_all(store.join("agentmd")).unwrap();
        std::fs::write(store.join("agentmd/a.md"), "a").unwrap();
        std::fs::create_dir_all(store.join("skills/one")).unwrap();
        std::fs::write(store.join("skills/one/SKILL.md"), "---\n---\n").unwrap();

        let (mut app, _) = app();
        app.asset_store = store.clone();
        app.rescan_assets();
        app.tab = Tab::Assets;
        app.asset_sel = 0;
        app.toggle_asset_selection();
        app.asset_sel = 1;
        app.toggle_asset_selection();
        assert_eq!(app.selected_agentmd.as_deref(), Some("a"));
        assert_eq!(app.selected_skills.len(), 1);

        std::fs::remove_dir_all(store.join("skills/one")).unwrap();
        app.rescan_assets();

        assert_eq!(app.selected_agentmd.as_deref(), Some("a"));
        assert!(app.selected_skills.is_empty());
        assert_eq!(app.asset_sel, 0);
    }

    #[test]
    fn copy_without_selection_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let project = dir.path().join("project");
        std::fs::create_dir_all(&project).unwrap();

        let (mut app, _) = app();
        app.project_dir = project.clone();
        app.tab = Tab::Assets;
        app.copy_assets();

        assert!(app.status.contains("先选择"));
        assert!(app.asset_report.is_none());
        assert!(!project.join("AGENTS.md").exists());
        assert!(!project.join(".agents").exists());
    }

    #[test]
    fn claim_creates_grant_and_balance() {
        let (mut app, _) = app();
        app.claim_offer("qoder-cn");
        assert_eq!(app.store.state.grants.len(), 1);
        assert_eq!(app.balances().get("Credits"), Some(&100));
        app.claim_offer("qoder-cn");
        assert_eq!(app.store.state.grants.len(), 1);
    }

    #[test]
    fn unclaim_removes_latest_grant() {
        let (mut app, _) = app();
        app.claim_offer("qoder-cn");
        assert_eq!(app.store.state.grants.len(), 1);
        app.tab = Tab::Credits;
        app.credits_sel = app
            .filtered_offers()
            .iter()
            .position(|offer| offer.id == "qoder-cn")
            .unwrap();
        app.unclaim_selected();
        assert!(app.store.state.grants.is_empty());
        assert_eq!(app.balances().get("Credits"), None);
    }

    #[test]
    fn idea_form_adds_and_stage_moves() {
        let (mut app, _) = app();
        let form = IdeaForm {
            mode: FormMode::New,
            id: None,
            content: "做一个额度账本
先记着"
                .into(),
            cursor: 0,
            estimate: "80000 token".into(),
            focus: 0,
            link: Some("add-ledger".into()),
        };
        app.submit_idea(&form).unwrap();
        assert_eq!(app.store.state.ideas.len(), 1);
        assert_eq!(app.store.state.ideas[0].title, "做一个额度账本");
        assert_eq!(app.store.state.ideas[0].note.as_deref(), Some("先记着"));
        assert_eq!(
            app.store.state.ideas[0].estimate.as_ref().unwrap().amount,
            80_000
        );
        assert_eq!(
            app.store.state.ideas[0].estimate.as_ref().unwrap().unit,
            "token"
        );
        assert_eq!(app.store.state.ideas[0].link.as_deref(), Some("add-ledger"));

        app.tab = Tab::Ideas;
        app.ideas_sel = 0;
        app.move_stage(1);
        assert_eq!(app.store.state.ideas[0].stage, "triage");
        app.set_focus();
        assert_eq!(
            app.store.state.focus.as_ref().unwrap().idea_id,
            app.store.state.ideas[0].id
        );
        app.move_stage(-1);
        assert_eq!(app.store.state.ideas[0].stage, "capture");
    }

    #[test]
    fn notification_latch_fires_once_per_zero_to_nonzero() {
        let (mut app, clock) = app();
        app.add_idea("等额度");
        app.claim_offer("qoder-cn");
        assert!(app.toast.as_ref().unwrap().text.contains("可以开工"));

        app.toast = None;
        app.claim_offer("doubao");
        assert!(app.toast.as_ref().unwrap().text.starts_with("已领取"));
        assert!(!app.toast.as_ref().unwrap().text.contains("可以开工"));

        clock.advance(Duration::days(400));
        app.update(Msg::Tick);
        assert!(!app.store.state.notify.quota_available);

        app.claim_offer("doubao");
        assert!(app.toast.as_ref().unwrap().text.contains("可以开工"));
    }

    #[test]
    fn cancelling_forms_writes_nothing() {
        let (mut app, _) = app();
        let before = app.store.state.offers.len();
        press(&mut app, KeyCode::Char('2'));
        press(&mut app, KeyCode::Char('n'));
        assert_eq!(app.modals.len(), 1);
        press(&mut app, KeyCode::Esc);
        assert!(app.modals.is_empty());
        assert_eq!(app.store.state.offers.len(), before);
    }

    #[test]
    fn delete_needs_confirmation() {
        let (mut app, _) = app();
        let mut form = OfferForm::new();
        form.name = "临时羊毛".into();
        form.provider = "本地".into();
        form.amount = "10".into();
        form.unit = "积分".into();
        app.submit_offer(&form).unwrap();
        assert_eq!(app.store.state.offers.len(), 1);

        app.tab = Tab::Credits;
        app.credits_sel = app
            .filtered_offers()
            .iter()
            .position(|offer| offer.name == "临时羊毛")
            .unwrap();
        press(&mut app, KeyCode::Char('d'));
        assert!(matches!(app.modals.last(), Some(Modal::ConfirmDelete(_))));
        press(&mut app, KeyCode::Char('n'));
        assert_eq!(app.store.state.offers.len(), 1);

        press(&mut app, KeyCode::Char('d'));
        press(&mut app, KeyCode::Char('y'));
        assert!(app.store.state.offers.is_empty());
    }

    #[test]
    fn window_refresh_notifies_claimable() {
        let (mut app, clock) = app();
        app.claim_offer("qoder-cn");
        assert!(!app.last_claimable.contains("qoder-cn"));
        clock.advance(Duration::days(1));
        app.update(Msg::Tick);
        let toast = app.toast.as_ref().expect("claim toast");
        assert!(toast.text.contains("可以领"), "got {}", toast.text);
    }

    #[test]
    fn forward_stage_asks_for_exit_confirmation() {
        let (mut app, _) = app();
        app.add_idea("阶段");
        app.tab = Tab::Ideas;
        app.ideas_sel = 0;

        press(&mut app, KeyCode::Char('p'));
        assert!(matches!(app.modals.last(), Some(Modal::ConfirmStage(_))));
        press(&mut app, KeyCode::Char('n'));
        assert_eq!(app.store.state.ideas[0].stage, "capture");

        press(&mut app, KeyCode::Char('p'));
        press(&mut app, KeyCode::Char('y'));
        assert_eq!(app.store.state.ideas[0].stage, "triage");
    }

    #[test]
    fn enter_starts_after_confirmation() {
        let (mut app, _) = app();
        app.add_idea("直接开工");
        app.tab = Tab::Ideas;
        app.ideas_sel = 0;

        press(&mut app, KeyCode::Enter);
        assert!(matches!(app.modals.last(), Some(Modal::ConfirmStart(_))));
        press(&mut app, KeyCode::Char('n'));
        assert_eq!(app.store.state.ideas[0].stage, "capture");

        press(&mut app, KeyCode::Enter);
        press(&mut app, KeyCode::Char('y'));
        assert_eq!(app.store.state.ideas[0].stage, "execute");
    }

    #[test]
    fn feed_import_migrates_seed_grant() {
        let (mut app, _) = app();
        app.claim_offer("qoder-cn");
        assert_eq!(app.store.state.grants[0].offer_id, "qoder-cn");

        let mut offer = app
            .offers
            .iter()
            .find(|offer| offer.id == "qoder-cn")
            .unwrap()
            .clone();
        offer.id = "feed-qoder".into();
        offer.name = "Qoder 每天 10 点领 100 Credits".into();
        offer.origin = Origin::Feed;

        app.apply_feed(FeedData {
            fetched_at: "2026-12-02T10:00:00".into(),
            offers: vec![offer],
        });

        assert!(app.store.state.feed_migrated);
        assert_eq!(app.store.state.grants[0].offer_id, "feed-qoder");
        assert_eq!(app.offers.len(), 1);
        assert!(app.offers[0].name.contains("Qoder"));
    }

    #[test]
    fn idea_enter_inserts_newline_and_ctrl_s_saves() {
        let (mut app, _) = app();
        app.tab = Tab::Ideas;
        press(&mut app, KeyCode::Char('n'));
        for ch in "第一行".chars() {
            press(&mut app, KeyCode::Char(ch));
        }
        press(&mut app, KeyCode::Enter);
        for ch in "细节".chars() {
            press(&mut app, KeyCode::Char(ch));
        }
        if let Some(Modal::Idea(form)) = app.modals.last() {
            assert!(form.content.contains('\n'));
        } else {
            panic!("idea modal missing");
        }
        app.handle_key(KeyEvent::new(
            KeyCode::Char('s'),
            crossterm::event::KeyModifiers::CONTROL,
        ));
        assert!(app.modals.is_empty());
        assert_eq!(app.store.state.ideas[0].title, "第一行");
        assert_eq!(app.store.state.ideas[0].note.as_deref(), Some("细节"));
    }

    #[test]
    fn link_prompt_sets_link() {
        let (mut app, _) = app();
        app.add_idea("关联一个变更");
        app.tab = Tab::Ideas;
        app.ideas_sel = 0;
        press(&mut app, KeyCode::Char('L'));
        assert!(matches!(app.modals.last(), Some(Modal::IdeaLink(_))));
        for ch in "add-link".chars() {
            press(&mut app, KeyCode::Char(ch));
        }
        press(&mut app, KeyCode::Enter);
        assert!(app.modals.is_empty());
        assert_eq!(app.store.state.ideas[0].link.as_deref(), Some("add-link"));
    }

    #[test]
    fn readiness_labels_cover_three_states() {
        let (mut app, clock) = app();
        let idea_id = app.add_idea("无预估");
        let idea = app
            .store
            .state
            .ideas
            .iter()
            .find(|idea| idea.id == idea_id)
            .unwrap();
        assert!(matches!(
            app.idea_readiness(idea),
            Readiness::Blocked { .. }
        ));
        assert!(app.readiness_label(idea).contains("无有效额度"));

        app.claim_offer("qoder-cn");
        let idea = app
            .store
            .state
            .ideas
            .iter()
            .find(|idea| idea.id == idea_id)
            .unwrap();
        assert!(app.readiness_label(idea).contains("可以开工"));

        let mut with_est = IdeaForm::new();
        with_est.content = "需要 token".into();
        with_est.estimate = "80000 token".into();
        app.submit_idea(&with_est).unwrap();
        let idea = app.store.state.ideas.last().unwrap();
        assert!(app.readiness_label(idea).contains("额度待确认"));

        let mut small = IdeaForm::new();
        small.content = "小活".into();
        small.estimate = "50 Credits".into();
        app.submit_idea(&small).unwrap();
        let idea = app.store.state.ideas.last().unwrap();
        assert!(app.readiness_label(idea).contains("可以开工"));

        clock.advance(Duration::days(400));
        let idea = app.store.state.ideas.last().unwrap();
        assert!(app.readiness_label(idea).contains("无有效额度"));
    }

    #[test]
    fn state_default_is_schema_v1() {
        let state = State::default();
        assert_eq!(state.schema_version, 1);
        assert!(state.offers.is_empty());
        assert_eq!(state.feishu.pending_count(), 0);
    }

    fn install_feishu(app: &mut App) -> (Sender<FeishuEvent>, Receiver<FeishuCommand>) {
        let (cmd_tx, cmd_rx) = channel();
        let (event_tx, event_rx) = channel();
        app.feishu_tx = Some(cmd_tx);
        app.feishu_rx = Some(event_rx);
        app.feishu_status = FeishuStatus::Synced;
        app.feishu_syncing = false;
        (event_tx, cmd_rx)
    }

    fn clear_pending(app: &mut App, id: &str) {
        if let Some(remote) = app.store.state.feishu.records.get_mut(id) {
            remote.pending = None;
            remote.pushed_updated_at = None;
        }
        app.feishu_syncing = false;
        app.feishu_status = FeishuStatus::Synced;
    }

    #[test]
    fn all_idea_writes_mark_pending_and_request_sync() {
        let (mut app, _) = app();
        let (_events, commands) = install_feishu(&mut app);
        let id = app.add_idea("灵感");
        assert_eq!(app.store.state.feishu.pending_count(), 1);
        assert!(matches!(
            app.store.state.feishu.records[&id].pending,
            Some(PendingOp::Create)
        ));
        assert!(matches!(commands.try_recv(), Ok(FeishuCommand::Sync)));

        app.store.state.feishu.set_remote(&id, "rec-1".into(), 10);
        clear_pending(&mut app, &id);
        let mut form = IdeaForm::from_idea(&app.store.state.ideas[0]);
        form.content = "灵感改".into();
        app.submit_idea(&form).unwrap();
        assert!(matches!(
            app.store.state.feishu.records[&id].pending,
            Some(PendingOp::Update)
        ));

        clear_pending(&mut app, &id);
        app.tab = Tab::Ideas;
        app.ideas_sel = 0;
        app.set_focus();
        app.move_stage(1);
        assert!(matches!(
            app.store.state.feishu.records[&id].pending,
            Some(PendingOp::Update)
        ));
        assert_eq!(
            app.store.state.focus.as_ref().unwrap().idea_id,
            id,
            "阶段推进不应清掉专注"
        );

        clear_pending(&mut app, &id);
        app.toggle_shelved();
        assert!(matches!(
            app.store.state.feishu.records[&id].pending,
            Some(PendingOp::Update)
        ));

        clear_pending(&mut app, &id);
        app.apply_idea_link(&IdeaLinkForm {
            idea_id: id.clone(),
            value: "add-link".into(),
        });
        assert!(matches!(
            app.store.state.feishu.records[&id].pending,
            Some(PendingOp::Update)
        ));

        clear_pending(&mut app, &id);
        app.apply_start(&id);
        assert!(matches!(
            app.store.state.feishu.records[&id].pending,
            Some(PendingOp::Update)
        ));

        app.apply_delete(DeleteTarget::Idea(id.clone()));
        assert_eq!(app.store.state.feishu.pending_deletes.len(), 1);
        assert_eq!(app.store.state.feishu.pending_deletes[0].record_id, "rec-1");
    }

    #[test]
    fn exec_report_clears_pending_only_for_unmodified_versions() {
        let (mut app, _) = app();
        let (_events, _commands) = install_feishu(&mut app);
        let id = app.add_idea("灵感");
        let version = app.store.state.ideas[0].updated_at;
        app.store
            .state
            .feishu
            .records
            .get_mut(&id)
            .unwrap()
            .pushed_updated_at = Some(version);

        app.apply_exec_report(crate::feishu::ExecReport {
            created: vec![crate::feishu::client::CreatedRecord {
                idea_id: id.clone(),
                record_id: "rec-1".into(),
                last_modified_ms: 42,
            }],
            ..Default::default()
        });
        assert!(app.store.state.feishu.records[&id].pending.is_none());
        assert_eq!(
            app.store.state.feishu.records[&id].record_id.as_deref(),
            Some("rec-1")
        );

        app.store.state.ideas[0].updated_at = version + Duration::seconds(5);
        let meta = app.store.state.feishu.records.get_mut(&id).unwrap();
        meta.pending = Some(PendingOp::Update);
        meta.pushed_updated_at = Some(version);
        app.apply_exec_report(crate::feishu::ExecReport {
            updated: vec![(id.clone(), 43)],
            ..Default::default()
        });
        assert!(
            app.store.state.feishu.records[&id].pending == Some(PendingOp::Update),
            "推送期间再编辑不应清掉待上传"
        );
    }

    #[test]
    fn remote_snapshot_imports_and_removes_ideas() {
        let (mut app, _) = app();
        let dir = tempfile::tempdir().unwrap();
        app.data_dir = dir.path().to_path_buf();
        let (_events, _commands) = install_feishu(&mut app);

        let defs = crate::feishu::mapping::LOGICAL_FIELDS
            .iter()
            .map(|key| crate::feishu::mapping::FieldDef {
                id: format!("fld-{key}"),
                name: crate::feishu::mapping::default_name(key).into(),
                is_primary: *key == crate::feishu::mapping::K_TITLE,
            })
            .collect::<Vec<_>>();
        let fields = crate::feishu::mapping::resolve_fields(&defs, &Default::default()).unwrap();
        let remote_idea = Idea::new(
            "phone".into(),
            "手机记的".into(),
            Utc.with_ymd_and_hms(2026, 12, 3, 9, 0, 0).unwrap(),
        );
        let record = crate::feishu::mapping::RemoteRecord {
            record_id: "rec-phone".into(),
            fields: {
                let mut fields =
                    crate::feishu::mapping::to_remote_fields(&remote_idea, "捕获", &fields);
                let local_id =
                    crate::feishu::mapping::default_name(crate::feishu::mapping::K_LOCAL_ID);
                fields.insert(local_id.into(), serde_json::Value::Null);
                fields
            },
            created_time_ms: Some(1_700_000_000_000),
            last_modified_ms: 1_700_000_000_000,
        };
        app.on_remote_snapshot(vec![record], defs.clone());
        assert_eq!(app.store.state.ideas.len(), 1);
        assert_eq!(app.store.state.ideas[0].id, "fs-rec-phone");
        assert_eq!(app.store.state.ideas[0].title, "手机记的");

        app.on_remote_snapshot(Vec::new(), defs);
        assert!(app.store.state.ideas.is_empty());
    }

    #[test]
    fn sync_failures_are_classified_and_redacted() {
        let (mut app, _) = app();
        install_feishu(&mut app);
        app.handle_feishu_event(FeishuEvent::Failed(ApiError::new(
            FeishuErrorKind::Network,
            "timeout access_token=secret-value",
        )));
        assert_eq!(app.feishu_status, FeishuStatus::Offline);
        assert!(app.feishu_retry_at.is_some());
        assert!(!app.status.contains("secret-value"));

        app.handle_feishu_event(FeishuEvent::Failed(ApiError::new(
            FeishuErrorKind::Auth,
            "expired",
        )));
        assert_eq!(app.feishu_status, FeishuStatus::NeedsAuth);
        assert!(app.feishu_retry_at.is_none());
    }

    #[test]
    fn feishu_keys_route_in_ideas_view() {
        let (mut app, _) = app();
        let dir = tempfile::tempdir().unwrap();
        app.data_dir = dir.path().to_path_buf();
        let (_events, commands) = install_feishu(&mut app);
        app.tab = Tab::Ideas;
        press(&mut app, KeyCode::Char('r'));
        assert!(matches!(commands.try_recv(), Ok(FeishuCommand::Sync)));
        assert!(app.toast.as_ref().unwrap().text.contains("飞书"));

        app.tab = Tab::Assets;
        press(&mut app, KeyCode::Char('r'));
        assert!(app.toast.as_ref().unwrap().text.contains("资产库"));

        press(&mut app, KeyCode::Char('b'));
        assert!(matches!(
            app.modals.last(),
            Some(Modal::Feishu(FeishuModal::NotConfigured))
        ));
        press(&mut app, KeyCode::Esc);
        assert!(app.modals.is_empty());
    }

    #[test]
    fn feishu_sync_is_single_flight_and_reports_conflicts() {
        let (mut app, _) = app();
        let (_events, commands) = install_feishu(&mut app);
        app.request_sync();
        assert!(matches!(commands.try_recv(), Ok(FeishuCommand::Sync)));
        app.request_sync();
        assert!(commands.try_recv().is_err(), "同步进行中不应重复启动任务");
        assert!(app.feishu_queued);

        app.handle_feishu_event(FeishuEvent::SyncDone {
            conflicts: 2,
            error: None,
        });
        assert!(!app.feishu_queued);
        assert!(matches!(commands.try_recv(), Ok(FeishuCommand::Sync)));
        assert!(app.toast.as_ref().unwrap().text.contains("覆盖"));
    }

    #[test]
    fn feishu_modal_cancel_sends_cancel_command() {
        let (mut app, _) = app();
        let (_events, commands) = install_feishu(&mut app);
        app.modals.push(Modal::Feishu(FeishuModal::Authorizing {
            url: "https://example.test".into(),
            code: "ABCD".into(),
            expires_in: 240,
        }));
        press(&mut app, KeyCode::Esc);
        assert!(app.modals.is_empty());
        assert!(matches!(commands.try_recv(), Ok(FeishuCommand::CancelAuth)));
    }
}
