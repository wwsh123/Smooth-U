//! Optional XYOS adapter. No shadow copy of the task database.
pub mod alarms;
pub mod corpus;
mod offline;
pub(crate) use offline::diary_paths;

// Same read contract and offline grants as Home. Discard all titles on the worker.
pub(crate) fn break_timeline(cancel: &AtomicBool) -> Option<crate::oclock::Timeline> {
    let response = send(&util::data_dir(), json!({"v":1,"op":"read"}), cancel, false)?;
    if response["ok"] != true || cancel.load(Ordering::Acquire) {
        return None;
    }
    let s = Snapshot::parse(&response, Date::of(util::local_now()))?;
    Some(crate::oclock::Timeline { running: s.tasks.iter().any(|t| t.kind == "running"), blocks: s.blocks.iter().map(|b| (b.start, b.end)).collect() })
}
pub mod suggestions;
use crate::app::{App, Tick};
use crate::jobs::Msg;
use crate::state::{Act, Field, What};
use crate::ui::{g, Kind, Ui};
use crate::views::topic;
use serde_json::{json, Value};
use smooth_core::date::{minutes, Date};
use smooth_core::ics::Event;
use smooth_core::stash::StashKind;
use smooth_core::store::{OwnEvent, Todo};
use smooth_core::Rect;
use smooth_platform::util;
use std::fs::OpenOptions;
use std::io::{Read, Write};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::HANDLE;
use windows::Win32::System::Pipes::PeekNamedPipe;

pub fn label(zh: &'static str, en: &'static str) -> &'static str {
    if smooth_core::i18n::language_code().starts_with("zh") {
        zh
    } else {
        en
    }
}

#[derive(Clone)]
pub enum Action {
    Read,
    Plan(Field, Box<Value>),
    Import(Box<Action>),
    Desk,
    Notice(u64),
    Compose(u64),
    Stash(u64),
    Todo(usize, Todo),
    Event(usize, OwnEvent),
    Task(&'static str, String),
}
struct Task {
    key: String,
    title: String,
    kind: String,
    timer: String,
    finish: bool,
}
#[derive(Default)]
struct Snapshot {
    offline: bool,
    tasks: Vec<Task>,
    blocks: Vec<Event>,
}
fn hex(s: &str) -> bool {
    s.len() == 32 && s.bytes().all(|b| b.is_ascii_hexdigit())
}
fn title(v: &Value) -> Option<&str> {
    v.as_str().filter(|s| !s.trim().is_empty() && s.len() <= 640 && !s.chars().any(char::is_control))
}
fn date(v: &Value) -> Option<Date> {
    let s = v.as_str()?;
    Date::parse(s).filter(|d| (1900..=9999).contains(&d.y) && d.key() == s)
}
impl Snapshot {
    fn parse(v: &Value, today: Date) -> Option<Self> {
        if date(&v["day"])? != today {
            return None;
        }
        let on = if v["on"].is_null() { None } else { Some(date(&v["on"])?) };
        let limit = if on.is_some() { 96 } else { 3 };
        let mut view = Self { offline: v["offline"] == true, ..Self::default() };
        for t in v["tasks"].as_array()? {
            let key = t["key"].as_str()?;
            let timer = t["timer"].as_str()?;
            let kind = t["kind"].as_str()?;
            if (view.offline || kind == "planned") && (!timer.is_empty() || t["finish"] != false) {
                return None;
            }
            if view.tasks.len() >= limit
                || !hex(key)
                || view.tasks.iter().any(|r| r.key == key)
                || !matches!(timer, "start" | "pause" | "")
                || !matches!(kind, "running" | "today" | "suggestion" | "planned")
            {
                return None;
            }
            view.tasks.push(Task { key: key.into(), title: title(&t["title"])?.into(), kind: kind.into(), timer: timer.into(), finish: t["finish"].as_bool()? });
        }
        for b in v["blocks"].as_array()? {
            let day = date(&b["day"])?;
            let (a, z) = (b["start"].as_i64()?, b["end"].as_i64()?);
            if view.blocks.len() >= 256 || (!(today..=today.add(44)).contains(&day) && Some(day) != on) || !(0 <= a && a < z && z <= 1440) {
                return None;
            }
            let name = format!("{} · {}{}", label("逍遥", "XYOS"), if b["linked"] == true { "↳ " } else { "" }, title(&b["title"])?);
            view.blocks.push(Event { title: name, place: String::new(), start: day.at(a), end: day.at(z), all_day: false, link: None });
        }
        Some(view)
    }
}

#[derive(Default)]
pub struct Bridge {
    snapshot: Option<Snapshot>,
    pending: Option<Arc<AtomicBool>>,
    reading: bool,
    submitted: Option<(Field, String, String)>,
}
impl Bridge {
    pub fn count(&self) -> usize {
        self.snapshot.as_ref().map_or(0, |s| s.tasks.len())
    }
    pub fn rows(&self, enabled: bool) -> usize {
        if enabled {
            self.count() + 1
        } else {
            0
        }
    }
    pub fn blocks(&self) -> impl Iterator<Item = &Event> {
        self.snapshot.iter().flat_map(|s| &s.blocks)
    }
    pub fn hide(&mut self) {
        self.snapshot = None;
    }
    fn clear(&mut self) {
        self.submitted = None;
        self.reading = false;
        if let Some(t) = self.pending.take() {
            t.store(true, Ordering::Release);
        }
        self.snapshot = None;
    }
    fn accepts(&self, ticket: &Arc<AtomicBool>) -> bool {
        self.pending.as_ref().is_some_and(|p| Arc::ptr_eq(p, ticket))
    }
}
pub struct Reply {
    ticket: Arc<AtomicBool>,
    op: &'static str,
    value: Option<Value>,
}

// The plugin publishes a short-lived random endpoint in this user's local profile.
// Prove the server half before sending even a selected snippet. No arbitrary paths or URLs.
fn exchange(dir: &Path, request: Value, cancel: &AtomicBool) -> Option<Value> {
    send(dir, request, cancel, true)
}
fn send(dir: &Path, mut request: Value, cancel: &AtomicBool, wake: bool) -> Option<Value> {
    // A missing listener permits local access. Never replay a request after
    // a handshake, timeout, rejected request, or ambiguous transport failure.
    let missing = |e: std::io::Error, q: &Value| {
        if e.kind() == std::io::ErrorKind::NotFound {
            if (q["op"] == "compose" || q["op"] == "plan") && wake && !cancel.load(Ordering::Acquire) {
                let endpoint = dir.join("xyos-v1.endpoint");
                let old = std::fs::read(&endpoint).ok();
                offline::wake_editor(dir)?;
                let until = Instant::now() + Duration::from_secs(35);
                while !cancel.load(Ordering::Acquire) && Instant::now() < until {
                    std::thread::sleep(Duration::from_millis(250));
                    if let Ok(new) = std::fs::read(&endpoint) {
                        if new.len() == 96 && old.as_ref() != Some(&new) {
                            return send(dir, q.clone(), cancel, false);
                        }
                    }
                }
                None
            } else {
                offline::request(dir, q, cancel)
            }
        } else {
            None
        }
    };
    let mut raw = String::new();
    match std::fs::File::open(dir.join("xyos-v1.endpoint")) {
        Ok(file) => file.take(98).read_to_string(&mut raw).ok()?,
        Err(e) => return missing(e, &request),
    };
    if raw.len() != 96 || !raw.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    let mut pipe = match OpenOptions::new().read(true).write(true).security_qos_flags(0).open(format!(r"\\.\pipe\smooth-xyos-{}", &raw[..32])) {
        Ok(pipe) => pipe,
        Err(e) => return missing(e, &request),
    };
    let deadline = Instant::now() + Duration::from_secs(8);
    let mut line = Vec::new();
    let mut welcomed = false;
    while !cancel.load(Ordering::Acquire) && Instant::now() < deadline {
        let mut ready = 0;
        // SAFETY: the handle stays open on this worker and the output points to a live u32.
        unsafe {
            PeekNamedPipe(HANDLE(pipe.as_raw_handle()), None, 0, None, Some(&mut ready), None).ok()?;
        }
        if ready == 0 {
            std::thread::sleep(Duration::from_millis(16));
            continue;
        }
        if line.len() + ready as usize > 320 * 1024 {
            return None;
        }
        let mut buf = [0u8; 4096];
        let cap = buf.len().min(ready as usize);
        let n = pipe.read(&mut buf[..cap]).ok()?;
        if n == 0 {
            return None;
        }
        line.extend_from_slice(&buf[..n]);
        if line.last() != Some(&b'\n') {
            continue;
        }
        line.pop();
        if !welcomed {
            if line != raw.as_bytes()[32..64] || cancel.load(Ordering::Acquire) {
                return None;
            }
            request["auth"] = json!(&raw[64..]);
            writeln!(pipe, "{request}").ok()?;
            welcomed = true;
            line.clear();
        } else {
            let v: Value = serde_json::from_slice(&line).ok()?;
            return (v["v"] == 1).then_some(v);
        }
    }
    None
}

/// Installer/diagnostic entry point. No panel, navigation, task changes or content logging.
pub fn check() -> i32 {
    let dir = util::data_dir();
    let enabled = || std::fs::read_to_string(dir.join("config.toml")).ok().and_then(|s| smooth_core::config::Config::changed(&s)).is_some_and(|c| c.home.xyos);
    if !enabled() {
        println!("XYOS disabled");
        return 2;
    }
    let ticket = AtomicBool::new(false);
    let q = json!({"v":1,"op":"read","local":true});
    let today = Date::of(util::local_now());
    let valid = |v: &Value| v["ok"] == true && Snapshot::parse(v, today).is_some();
    let Some(value) = exchange(&dir, q.clone(), &ticket).filter(valid) else {
        println!("XYOS unavailable");
        return 1;
    };
    if !enabled() {
        return 2;
    }
    if value["offline"] == true {
        println!("XYOS local database OK");
        return 0;
    }
    offline::remember(&dir, &value["local"], &ticket);
    if !offline::request(&dir, &q, &ticket).is_some_and(|v| valid(&v)) {
        println!("XYOS online only");
        return 3;
    }
    println!("XYOS companion and local database OK");
    0
}

fn draft(text: &str) -> Option<Value> {
    (!text.trim().is_empty() && text.len() <= 8192 && !text.contains('\0')).then(|| json!({"op":"draft","text":text}))
}
fn plan(text: &str, day: Date, minute: Option<i64>, origin: &str, event: bool) -> Option<Value> {
    let text = text.trim();
    if text.is_empty() || text.encode_utf16().count() > 500 || text.chars().any(char::is_control) {
        return None;
    }
    let time = minute.map(|m| format!("{:02}:{:02}", m / 60, m % 60)).unwrap_or_default();
    Some(json!({"text":text,"date":day.key(),"time":time,"kind":if event || minute.is_some(){"event"}else{"todo"},"origin":origin}))
}

// Parse the execution date only. Dates in an unconfirmed booking remain in the title.
pub(crate) fn quick(text: &str, today: Date, page: Date, field: Field) -> Option<Action> {
    const BOOKING: &str = "预约";
    let cutoff = if field == Field::Todo { text.find(BOOKING).unwrap_or(text.len()) } else { text.len() };
    let (prefix, intent) = text.split_at(cutoff);
    let mut action = prefix.to_string();
    if let Some((md, rest)) = prefix.split_once('日') {
        if let Some((m, d)) = md.split_once(['.', '月']) {
            if [m, d].iter().all(|v| !v.is_empty() && v.len() <= 2 && v.bytes().all(|c| c.is_ascii_digit())) {
                let year = today.y + i32::from(today.m == 12 && m.parse::<u8>().ok() == Some(1));
                action = format!("{year}-{m:0>2}-{d:0>2} {rest}");
            }
        }
    }
    if !intent.is_empty() {
        action.push(' ');
        action.push_str(BOOKING);
    }
    let entry = smooth_core::quickadd::parse(&action, today, page)?;
    let name = entry.title + intent.strip_prefix(BOOKING).unwrap_or("");
    Some(Action::Plan(field, Box::new(plan(&name, entry.day, entry.minutes, "quick", field == Field::Agenda)?)))
}

impl App {
    pub fn xyos_reset(&mut self) {
        self.cancel(Tick::Xyos);
        self.st.xyos.clear();
        self.xy_alarm_reset();
        if !self.st.cfg.home.xyos {
            offline::forget(&util::data_dir());
        }
        self.dirty |= topic::VIEW | topic::AGENDA | topic::LISTS;
    }
    pub fn xyos_refresh(&mut self) {
        if self.st.cfg.home.xyos && matches!(self.panel(), Some(What::Home | What::Calendar)) {
            self.xyos_action(Action::Read);
            self.later(Tick::Xyos, 20_000);
        }
    }
    fn xyos_request(&self, action: Action) -> Option<(&'static str, Value)> {
        let st = &self.st;
        Some(match action {
            Action::Read => ("read", json!({"local":true,"on":st.day.key()})),
            Action::Plan(_, v) => ("plan", *v),
            Action::Import(item) => (
                "plan",
                match *item {
                    Action::Todo(i, t) if !t.done && st.todos.get(i) == Some(&t) => plan(&t.text, t.day, None, "import", false)?,
                    Action::Event(i, e) if st.own.get(i) == Some(&e) => {
                        let m = minutes(e.start);
                        plan(&e.title, Date::of(e.start), (m != 0).then_some(m), "import", m != 0)?
                    }
                    _ => return None,
                },
            ),
            Action::Desk => ("desk", json!({})),
            Action::Compose(key) => ("compose", st.suggestion_input(key)?),
            Action::Notice(key) => ("draft", draft(&st.suggestion_text(key)?)?),
            Action::Stash(id) => {
                let StashKind::Text(s) = &st.stash.items.iter().find(|i| i.id == id)?.kind else { return None };
                ("draft", draft(s)?)
            }
            Action::Todo(i, t) => {
                if t.done || st.todos.get(i) != Some(&t) {
                    return None;
                }
                ("draft", draft(&t.text)?)
            }
            Action::Event(i, e) => {
                if st.own.get(i) != Some(&e) {
                    return None;
                }
                let m = minutes(e.start);
                let time = if m == 0 { String::new() } else { format!(" {:02}:{:02}", m / 60, m % 60) };
                ("draft", draft(&format!("{}{} {}", Date::of(e.start).key(), time, e.title))?)
            }
            Action::Task(op, key) => {
                let t = st.xyos.snapshot.as_ref()?.tasks.iter().find(|t| t.key == key)?;
                if !(op == "detail" || op == "finish" && t.finish || !t.timer.is_empty() && t.timer == op) {
                    return None;
                }
                if op == "detail" && st.xyos.snapshot.as_ref()?.offline {
                    (op, json!({"key":key,"on":st.day.key()}))
                } else {
                    (op, json!({"key":key}))
                }
            }
        })
    }
    pub fn xyos_action(&mut self, action: Action) {
        if !self.st.cfg.home.xyos {
            return;
        }
        if self.st.xyos.pending.is_some() && (!self.st.xyos.reading || matches!(action, Action::Read)) {
            if !matches!(action, Action::Read) {
                self.say("XYOS", label("正在连接，请稍后操作", "Busy, please try again shortly"));
            }
            return;
        }
        let submitted = match &action {
            Action::Plan(f, _) => Some((*f, self.st.draft(*f).to_owned(), self.st.draft(Field::PlanAt).to_owned())),
            _ => None,
        };
        let Some((op, mut request)) = self.xyos_request(action) else {
            self.say("XYOS", label("内容已变或超过 8 KiB，请重新选择", "Item changed or over 8 KiB"));
            return;
        };
        if let Some(t) = self.st.xyos.pending.take() {
            t.store(true, Ordering::Release);
        }
        self.st.xyos.reading = op == "read";
        self.st.xyos.submitted = submitted;
        request["v"] = json!(1);
        request["op"] = json!(op);
        let link = self.link.clone();
        let ticket = Arc::new(AtomicBool::new(false));
        self.st.xyos.pending = Some(ticket.clone());
        util::thread("xyos", move || {
            let dir = util::data_dir();
            let mut value = exchange(&dir, request, &ticket);
            if op == "read" && !ticket.load(Ordering::Acquire) {
                if let Some(v) = &value {
                    if v["offline"] != true {
                        if v["ok"] == true && Snapshot::parse(v, Date::of(util::local_now())).is_some() {
                            offline::remember(&dir, &v["local"], &ticket);
                        } else {
                            offline::forget(&dir);
                            // A rejected request must never substitute today's rows on another date.
                            value = None;
                        }
                    }
                }
            }
            link.send(Msg::Xyos(Reply { ticket, op, value }));
        });
        self.dirty |= topic::VIEW;
    }
    pub fn xyos_reply(&mut self, reply: Reply) {
        if !self.st.cfg.home.xyos || !self.st.xyos.accepts(&reply.ticket) {
            return;
        }
        self.st.xyos.pending = None;
        self.st.xyos.reading = false;
        let submitted = self.st.xyos.submitted.take();
        let ok = reply.value.as_ref().filter(|v| v["ok"] == true);
        if reply.op == "read" {
            if !matches!(self.panel(), Some(What::Home | What::Calendar)) {
                return;
            }
            if ok.and_then(|v| date(&v["on"])).is_some_and(|d| d != self.st.day) {
                self.after(Tick::Xyos, 0);
                return;
            }
            self.st.xyos.snapshot = ok.and_then(|v| Snapshot::parse(v, self.st.today()));
        } else {
            if reply.op == "plan" && ok.is_some() {
                if let Some((field, text, at)) = submitted {
                    if self.st.draft(field) == text {
                        if field == Field::PlanTitle {
                            if self.st.draft(Field::PlanAt) == at {
                                self.st.clear_review();
                            }
                        } else {
                            self.st.drafts.remove(&field);
                        }
                    }
                }
                self.say("XYOS", label("请在逍遥 OS 预览并确认创建", "Review and confirm in XYOS"));
            } else if matches!(reply.op, "compose" | "plan") && ok.is_none() {
                self.say("XYOS", label("请打开已配对的 Obsidian 库，检查联动插件后重试", "Open the paired Obsidian vault and check the companion"));
            } else if ok.is_none() {
                self.say("XYOS", label("未确认结果，请在逍遥 OS 核对后再试", "Unconfirmed. Check XYOS before retrying."));
            } else if ok.is_some_and(|v| v["offline"] == true) {
                if reply.op == "draft" && ok.is_some_and(|v| v["cancelled"] != true) {
                    self.say("XYOS", label("已存入逍遥随手记草稿", "Saved a pending XYOS draft"));
                }
            } else if matches!(reply.op, "start" | "pause") {
                self.say("XYOS", if reply.op == "start" { label("已开始任务计时", "Task timer started") } else { label("已暂停任务计时", "Task timer paused") });
            } else {
                self.say("XYOS", label("请在 Obsidian 中查看", "Continue in Obsidian"));
            }
            self.st.xyos.snapshot = None;
            self.later(Tick::Xyos, 150);
        }
        self.dirty |= topic::VIEW | topic::AGENDA | topic::LISTS;
    }
}

pub fn draft_button(ui: &mut Ui, r: &mut Rect, action: Action) {
    ui.button(r.cut_right(76.).center(72., 26.), None, label("转入逍遥", "Import"), Kind::Normal, Act::Xyos(Action::Import(Box::new(action.clone()))));
    ui.icon_button(r.cut_right(30.0).center(26.0, 26.0), g::EDIT, label("预览逍遥随手记", "Preview in XYOS"), Act::Xyos(action));
}
pub fn draw(ui: &mut Ui, a: &mut Rect, h: f32) {
    let b = &ui.st.xyos;
    let mut header = a.cut_top(h);
    let local = b.snapshot.as_ref().is_some_and(|s| s.offline);
    let selected;
    let title = if b.pending.is_some() {
        label("逍遥 · 连接中", "XYOS · Connecting")
    } else if b.snapshot.is_none() {
        label("逍遥 · 请打开 Obsidian 连接", "XYOS · Open Obsidian to pair")
    } else if ui.st.day != ui.st.today() {
        selected = format!("{} · {} {}", label("逍遥", "XYOS"), ui.st.day.key(), if local { label("只读", "Read only") } else { label("待办", "Tasks") });
        &selected
    } else if local {
        if b.count() == 0 {
            label("逍遥 · 本机暂无重点", "XYOS · Local, no tasks")
        } else {
            label("逍遥 · 本机只读", "XYOS · Read only")
        }
    } else if b.count() == 0 {
        label("逍遥 · 今日暂无待办", "XYOS · No tasks today")
    } else {
        label("逍遥 · 今日执行", "XYOS · Today")
    };
    ui.icon_button(header.cut_right(32.).center(28., 28.), g::REFRESH, label("刷新逍遥 OS", "Refresh XYOS"), Act::Xyos(Action::Read));
    ui.button(header.cut_right(104.).center(100., 28.), None, if local { label("打开逍遥", "Open XYOS") } else { label("执行工作台", "Open XYOS") }, Kind::Quiet, Act::Xyos(Action::Desk));
    ui.text(title, header.inset(7., 0.), 12.5, 600, ui.c.accent);
    let Some(view) = &b.snapshot else { return };
    for t in &view.tasks {
        let act = |op| Act::Xyos(Action::Task(op, t.key.clone()));
        let mut r = a.cut_top(h);
        if t.finish {
            ui.icon_button(r.cut_right(32.).center(26., 26.), g::CHECK, label("核对完成和工时…", "Review completion…"), act("finish"));
        }
        if !t.timer.is_empty() {
            let (glyph, tip, op) =
                if t.timer == "pause" { (g::PAUSE, label("暂停逍遥计时", "Pause XYOS timer"), "pause") } else { (g::PLAY, label("开始逍遥计时", "Start XYOS timer"), "start") };
            ui.icon_button(r.cut_right(32.).center(26., 26.), glyph, tip, act(op));
        }
        let tag = match t.kind.as_str() {
            "planned" => label("排期", "Planned"),
            "running" => label("计时中", "Active"),
            "suggestion" => label("备选", "Idea"),
            _ => label("今日", "Today"),
        };
        ui.center(tag, r.cut_left(51.), 11.5, 600, ui.c.accent);
        ui.spot(r, &t.title, 9., act("detail")).detail = t.title.clone();
        ui.text(&t.title, r.inset(4., 0.), 13., 400, ui.c.text);
    }
}

/// Synthetic content for the existing offline --render path. Never reaches the companion.
pub fn demo(day: Date, local: bool) -> Bridge {
    let mut value = json!({"day":day.key(),"tasks":[
        {"title":label("校对报告","Review report"),"key":"a".repeat(32),"kind":"running","timer":"pause","finish":false},
        {"title":label("整理项目材料","Prepare materials"),"key":"b".repeat(32),"kind":"today","timer":"","finish":true}
    ],"blocks":[{"day":day.key(),"title":label("场地勘查","Venue visit"),"linked":true,"start":870,"end":900}]});
    if local {
        value["offline"] = json!(true);
        for task in value["tasks"].as_array_mut().unwrap() {
            task["timer"] = json!("");
            task["finish"] = json!(false);
        }
    }
    Bridge { snapshot: Snapshot::parse(&value, day), ..Default::default() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::Tab;
    use crate::ui::tests::{screen, state, Easel};
    use crate::views::home;
    use smooth_core::config::Config;

    #[test]
    fn default_off_and_disable_discards_outstanding_results() {
        assert!(!Config::default().home.xyos);
        assert!(!Config::changed("[home]\ntodo = true\n").unwrap().home.xyos);
        assert!(Config::changed("[home]\nxyos = true\n").unwrap().home.xyos);
        let mut b = demo(Date::new(2026, 12, 31), false);
        let ticket = Arc::new(AtomicBool::new(false));
        b.pending = Some(ticket.clone());
        assert_eq!(b.count(), 2);
        assert!(b.accepts(&ticket));
        b.clear();
        assert!(ticket.load(Ordering::Acquire));
        assert!(!b.accepts(&ticket));
        assert_eq!((b.rows(false), b.blocks().count()), (0, 0));
    }
    #[test]
    fn separate_action_day_from_unconfirmed_booking() {
        let day = Date::new(2031, 1, 1);
        let seed = |text: &str, field| match quick(text, day, day.add(6), field).unwrap() {
            Action::Plan(_, v) => *v,
            _ => panic!(),
        };
        let t = seed("1.7日联系会务预约1.14日的场地", Field::Todo);
        assert_eq!(seed("1月7日联系会务预约1月14日的场地", Field::Todo)["date"], "2031-01-07");
        assert_eq!(t["date"], "2031-01-07");
        assert_eq!(t["kind"], "todo");
        assert!(t["text"].as_str().unwrap().ends_with("预约1.14日的场地"));
        assert_eq!(seed("预约1月14日的场地", Field::Todo)["date"], "2031-01-07");
        let e = seed("14:30 Meeting", Field::Agenda);
        assert_eq!(e["kind"], "event");
        assert_eq!(e["time"], "14:30");
        assert_eq!(e["date"], t["date"]);
        assert!(plan("a\nb", day, None, "quick", false).is_none());
    }
    #[test]
    fn only_valid_time_blocks_and_keys() {
        let day = Date::new(2026, 12, 31);
        let mut packet = json!({"day":day.key(),"tasks":[],"blocks":[{"day":"2027-01-02","start":540,"end":600,"title":"Review"}]});
        assert_eq!(Snapshot::parse(&packet, day).unwrap().blocks[0].start, day.add(2).at(540));
        assert!(Snapshot::parse(&packet, day.add(1)).is_none());
        packet["blocks"][0]["end"] = json!(120);
        assert!(Snapshot::parse(&packet, day).is_none());
        packet["blocks"] = json!([]);
        packet["tasks"] = json!([{"title":"x","key":"../x","timer":"start","kind":"today","finish":true}]);
        assert!(Snapshot::parse(&packet, day).is_none());
        assert!(draft("   ").is_none() && draft(&"x".repeat(8193)).is_none());
    }
    #[test]
    fn native_items_survive_turning_off() {
        let mut st = state();
        let day = st.today();
        st.tab = Tab::Todo;
        st.todos.push(Todo { text: "Local".into(), day, done: false });
        st.own.push(OwnEvent { title: "Lunch".into(), start: day.at(720) });
        let easel = Easel::new();
        let ctx = screen(850.);
        let draw = |s: &crate::state::State| easel.draw(s, ctx, (412., 160.), home::body);
        let native = draw(&st);
        st.cfg.home.xyos = true;
        st.xyos = demo(day, false);
        assert_eq!(st.agenda(day).len(), 2);
        assert_eq!(st.count(day, 3), 2);
        let out = draw(&st);
        assert!(out.spots.iter().any(|x| matches!(x.act, Act::Xyos(Action::Task("pause", _)))));
        assert!(out.spots.iter().any(|x| matches!(x.act, Act::TodoDone(0))));
        assert!(out.spots.iter().any(|x| matches!(x.act, Act::Xyos(Action::Import(_)))));
        st.xyos = demo(day, true);
        let offline = draw(&st);
        assert!(offline.spots.iter().any(|x| matches!(x.act, Act::Xyos(Action::Task("detail", _)))));
        assert!(!offline.spots.iter().any(|x| matches!(x.act, Act::Xyos(Action::Task("pause" | "start" | "finish", _)))));
        st.cfg.home.xyos = false;
        st.xyos.clear();
        assert_eq!(st.agenda(day).len(), 1);
        assert_eq!(draw(&st).spots.len(), native.spots.len());
        assert_eq!(st.todos[0].text, "Local");
        assert_eq!(st.own[0].title, "Lunch");
    }
    #[test]
    #[ignore = "Explicit read-only comparison with a running paired desktop. Does not change the live binding."]
    fn compare_desktop() {
        assert_eq!(std::env::var("XYOS_TEST_DESKTOP").as_deref(), Ok("compare"));
        let dir = std::env::temp_dir().join(format!("xyos-{:?}", windows::core::GUID::new().unwrap()));
        let cancel = AtomicBool::new(false);
        let today = Date::of(util::local_now());
        let query = json!({"v":1,"op":"read","local":true});
        let response = exchange(&util::data_dir(), query.clone(), &cancel).unwrap();
        let online = Snapshot::parse(&response, today).unwrap();
        assert!(!online.offline);
        offline::remember(&dir, &response["local"], &cancel);
        let result = exchange(&dir, query, &cancel);
        offline::forget(&dir);
        std::fs::remove_dir(&dir).unwrap();
        let local = Snapshot::parse(&result.unwrap(), today).unwrap();
        assert!(local.offline);
        println!("Online {} tasks, {} blocks. No endpoint {} tasks, {} blocks.", online.tasks.len(), online.blocks.len(), local.tasks.len(), local.blocks.len());
        assert!(local.tasks.iter().map(|t| &t.title).eq(online.tasks.iter().map(|t| &t.title)));
        assert!(local.blocks.iter().all(|b| online.blocks.iter().any(|a| a.start == b.start && a.end == b.end && a.title == b.title)));
    }

    #[test]
    #[ignore = "Run with node xyos/tests/wire.cjs <path to smooth test binary>"]
    fn wire() {
        let dir = std::env::var_os("XYOS_FIXTURE_DIR").unwrap();
        let call = |q| exchange(Path::new(&dir), q, &AtomicBool::new(false)).unwrap();
        let data = call(json!({"v":1,"op":"read"}));
        let s = Snapshot::parse(&data, Date::new(2026, 12, 31)).unwrap();
        assert_eq!(s.tasks.len(), 1);
        assert_eq!(s.blocks.len(), 2);
        assert_eq!(s.tasks[0].title, "任务示例");
        assert_eq!(call(json!({"v":1,"op":"draft","text":"中文\nsecond line"}))["ok"], true);
        assert_eq!(call(json!({"v":1,"op":"start","key":s.tasks[0].key}))["ok"], true);
        assert_eq!(call(json!({"v":1,"op":"start","key":s.tasks[0].key}))["ok"], false);
        assert_eq!(call(json!({"v":1,"op":"delete"}))["ok"], false);
    }
}
