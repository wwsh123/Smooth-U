//! In-memory suggestions from notifications already visible to Smooth U.
//! Nothing is persisted until the user reviews and confirms a local item.
mod detect;
use super::label;
use crate::acts::At;
use crate::app::App;
use crate::state::{Act, Field, State, Tab, To, Toast, What};
use crate::ui::{g, Kind, Ui};
use crate::views::topic;
use detect::Hint;
use smooth_core::date::Date;
use smooth_core::edit::TextBox;
use smooth_core::store::{OwnEvent, Todo};
use smooth_core::Rect;
use smooth_platform::{notify::Note, util};
use std::collections::{hash_map::DefaultHasher, HashSet};
use std::hash::{Hash, Hasher};

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Choice {
    Todo,
    Event,
    Draft,
    Compose,
    Ignore,
    Cancel,
    Confirm,
    Banner,
}

#[derive(Clone)]
pub struct Proposal {
    id: u32,
    key: u64,
    content: u64,
    hint: Hint,
}

#[derive(Default)]
pub struct Suggestions {
    items: Vec<Proposal>,
    hidden: HashSet<u64>,
    review: Option<(u64, bool)>,
}

fn fingerprint(v: impl Hash) -> u64 {
    let mut h = DefaultHasher::new();
    v.hash(&mut h);
    h.finish()
}

fn enabled(st: &State) -> bool {
    let home = &st.cfg.home;
    home.xyos && home.xy_suggestions && home.notifications && !st.notes_denied
}

fn identity(n: &Note) -> u64 {
    fingerprint((n.id, n.at, &n.aumid, &n.title, &n.body))
}

impl State {
    pub fn clear_review(&mut self) {
        self.suggestions.review = None;
        for f in [Field::PlanTitle, Field::PlanAt] {
            self.drafts.remove(&f);
        }
        if matches!(self.field, Some(Field::PlanTitle | Field::PlanAt)) {
            self.field = None;
        }
    }
    // Run on notification/config changes, not on every frame or every database poll.
    pub fn rescan_suggestions(&mut self) {
        if !enabled(self) {
            self.clear_review();
            self.suggestions = Suggestions::default();
            return;
        }
        let mut seen = HashSet::new();
        let mut items = vec![];
        for n in &self.notes {
            if n.id == 0 || self.mutes(n) || n.app == smooth_core::APP || n.app.eq_ignore_ascii_case("Codex") || n.app.eq_ignore_ascii_case("ChatGPT") {
                continue;
            }
            let local = util::to_local(n.at);
            if local < self.now - 7 * 86400 || local > self.now + 300 {
                continue;
            }
            let Some(hint) = detect::detect(&n.title, &n.body, Date::of(local), self.now) else { continue };
            let suggested = hint.todo();
            if self.todos.iter().any(|t| !t.done && t.text == suggested) || self.own.iter().any(|e| Some(e.start) == hint.when && e.title == hint.subject) {
                continue;
            }
            let content = fingerprint((&n.aumid, &n.title, &n.body));
            if !seen.insert(content) || self.suggestions.hidden.contains(&content) {
                continue;
            }
            items.push(Proposal { id: n.id, key: identity(n), content, hint });
        }
        self.suggestions.hidden.retain(|key| seen.contains(key));
        self.suggestions.items = items;
        if self.suggestions.review.is_some_and(|(k, _)| self.proposal(k).is_none()) {
            self.clear_review()
        }
    }
    fn proposal(&self, key: u64) -> Option<&Proposal> {
        if !enabled(self) {
            return None;
        }
        let p = self.suggestions.items.iter().find(|p| p.key == key)?;
        self.notes.iter().any(|n| n.id == p.id && identity(n) == key && !self.mutes(n)).then_some(p)
    }
    fn hide_proposal(&mut self, key: u64) {
        if let Some(p) = self.proposal(key) {
            self.suggestions.hidden.insert(p.content);
            self.suggestions.items.retain(|p| p.key != key);
        }
        self.clear_review();
    }
    pub fn suggestion_input(&self, key: u64) -> Option<serde_json::Value> {
        let p = self.proposal(key)?;
        let n = self.notes.iter().find(|n| n.id == p.id)?;
        let excerpt: String = n.body.chars().take(1200).filter(|c| !c.is_control() || *c == '\n').collect();
        Some(serde_json::json!({"text":p.hint.summary(),"received":Date::of(util::to_local(n.at)).key(),"excerpt":excerpt}))
    }
    pub fn suggestion_text(&self, key: u64) -> Option<String> {
        Some(self.proposal(key)?.hint.summary())
    }

    pub fn begin_review(&mut self, key: u64, event: bool) -> bool {
        let Some(p) = self.proposal(key) else { return false };
        if (event && !self.cfg.home.calendar) || (!event && !self.cfg.home.todo) || self.suggestions.review.is_some() {
            return false;
        }
        let title = if event { p.hint.subject.clone() } else { p.hint.todo() };
        let stamp = p.hint.stamp();
        self.suggestions.review = Some((key, event));
        self.drafts.insert(Field::PlanTitle, TextBox::new(&title));
        if event {
            self.drafts.insert(Field::PlanAt, TextBox::new(&stamp));
        }
        true
    }

    fn confirm_proposal(&mut self, key: u64) -> Result<bool, &'static str> {
        let Some((k, event)) = self.suggestions.review else { return Err("请重新选择通知") };
        if k != key || self.proposal(key).is_none() {
            return Err("原通知已变化，请重新核对");
        }
        let title = self.draft(Field::PlanTitle).trim().to_owned();
        if title.is_empty() || title.chars().count() > 160 || title.chars().any(char::is_control) {
            return Err("请填写 1 至 160 字的单行标题");
        }
        if event {
            if !self.cfg.home.calendar {
                return Err("请先启用日历");
            }
            let start = parse_stamp(self.draft(Field::PlanAt).trim()).ok_or("请填写有效的日期和时间，如 2027-01-06 14:30")?;
            if start <= self.now {
                return Err("请选择未来的时间");
            }
            if self.own.iter().any(|e| e.start == start && e.title == title)
                || self.events.iter().chain(self.xyos.blocks()).any(|e| e.start == start && (e.title == title || e.title == format!("逍遥 · {title}")))
            {
                return Err("已有同名同时间日程，未重复添加");
            }
            self.own.push(OwnEvent { title, start });
            self.day = Date::of(start);
        } else {
            if !self.cfg.home.todo {
                return Err("请先启用待办");
            }
            if self.todos.iter().any(|t| !t.done && t.text == title) {
                return Err("已有同名未完成待办，未重复添加");
            }
            self.todos.push(Todo { text: title, day: self.today(), done: false });
            self.tab = Tab::Todo;
        }
        self.hide_proposal(key);
        Ok(event)
    }
}

fn parse_stamp(s: &str) -> Option<i64> {
    let (day, time) = s.split_once(' ')?;
    let d = Date::parse(day)?;
    let (h, m) = time.trim().split_once(':')?;
    if d.key() != day || !(1900..=9999).contains(&d.y) || !(1..=2).contains(&h.len()) || m.len() != 2 || !h.bytes().chain(m.bytes()).all(|b| b.is_ascii_digit()) {
        return None;
    }
    let (h, m) = (h.parse::<i64>().ok()?, m.parse::<i64>().ok()?);
    (h < 24 && m < 60).then_some(d.at(h * 60 + m))
}

impl App {
    pub fn plan_action(&mut self, key: u64, choice: Choice, at: At) {
        let Some(p) = self.st.proposal(key) else { return };
        let id = p.id;
        let event = choice == Choice::Event || choice == Choice::Banner && self.st.cfg.home.calendar && (p.hint.when.is_some() || !self.st.cfg.home.todo);
        match choice {
            Choice::Compose => return self.xyos_action(super::Action::Compose(key)),
            Choice::Draft => return self.xyos_action(super::Action::Notice(key)),
            Choice::Cancel => {
                self.set_field(None);
                self.st.clear_review();
            }
            Choice::Ignore => {
                self.set_field(None);
                self.st.hide_proposal(key);
            }
            Choice::Confirm => {
                self.set_field(None);
                match self.st.confirm_proposal(key) {
                    Ok(true) => {
                        self.events_changed();
                        self.say("Smooth U", label("已添加本机日程", "Event added"));
                    }
                    Ok(false) => {
                        self.todos_changed();
                        self.say("Smooth U", label("已添加本机待办", "To-do added"));
                    }
                    Err(e) => self.say("Smooth U", e),
                }
            }
            Choice::Event | Choice::Todo | Choice::Banner => {
                if choice == Choice::Banner {
                    self.st.finish_toast(id);
                    self.st.tab = Tab::Notes;
                    if self.panel() != Some(&What::Home) {
                        self.open(What::Home, Some(at.monitor), None);
                    }
                }
                self.set_field(None);
                if self.st.begin_review(key, event) {
                    self.set_field(Some(if event && self.st.draft(Field::PlanAt).is_empty() { Field::PlanAt } else { Field::PlanTitle }));
                }
            }
        }
        self.dirty |= topic::VIEW | topic::NOTES | topic::LISTS;
    }
}

pub fn banner(st: &State, t: &Toast) -> Option<(&'static str, Act)> {
    if t.to != To::Sender || !t.note.actions.is_empty() || !enabled(st) || !st.cfg.home.todo && !st.cfg.home.calendar {
        return None;
    }
    let p = st.suggestions.items.iter().find(|p| p.id == t.note.id && p.key == identity(&t.note))?;
    let text = if st.cfg.home.calendar && (p.hint.when.is_some() || !st.cfg.home.todo) { label("核对日程", "Review event") } else { label("核对待办", "Review task") };
    Some((text, Act::Suggest(p.key, Choice::Banner)))
}

impl Suggestions {
    pub fn note(&self, id: u32) -> Option<&Proposal> {
        self.items.iter().find(|p| p.id == id)
    }
    pub fn pending(&self) -> impl Iterator<Item = &Proposal> {
        self.items.iter().take(2)
    }
    pub fn reviewing(&self) -> bool {
        self.review.is_some()
    }
}

pub fn row(ui: &mut Ui, mut r: Rect, p: &Proposal, compact: bool) {
    let act = |c| Act::Suggest(p.key, c);
    let cfg = &ui.st.cfg.home;
    let hint = &p.hint;
    let timed = hint.when.is_some();
    let primary = if timed && cfg.calendar || !cfg.todo { Choice::Event } else { Choice::Todo };
    let caption = |c| match c {
        Choice::Event => label("日程", "Event"),
        _ => label("待办", "Task"),
    };
    if !compact {
        let mut header = r.cut_top(23.);
        ui.text(label("通知建议", "Suggested"), header.cut_left(66.), 11.5, 600, ui.c.accent);
        ui.text(&hint.subject, header, 12., 600, ui.c.text);
    }
    ui.icon_button(r.cut_right(30.).center(26., 26.), g::CLOSE, label("忽略建议，保留原通知", "Ignore suggestion only"), act(Choice::Ignore));
    ui.icon_button(r.cut_right(28.).center(26., 26.), g::EDIT, label("预览逍遥草稿", "Preview draft"), act(Choice::Draft));
    ui.button(r.cut_right(76.).center(72., 28.), None, label("逍遥 AI", "XYOS AI"), Kind::Primary, act(Choice::Compose));
    if cfg.calendar && cfg.todo {
        let other = if timed { Choice::Todo } else { Choice::Event };
        ui.button(r.cut_right(58.).center(54., 28.), None, caption(other), Kind::Normal, act(other));
    }
    if cfg.calendar || cfg.todo {
        ui.button(r.cut_right(70.).center(66., 28.), Some(g::ADD), caption(primary), Kind::Normal, act(primary));
    }
    let summary = if let Some(at) = hint.when {
        let day = Date::of(at);
        format!("{} {}/{} {:02}:{:02}", hint.kind, day.m, day.d, at / 3600 % 24, at / 60 % 60)
    } else if hint.tentative {
        format!("{}预通知 · 待核对", hint.kind)
    } else {
        format!("{} · 待核对", hint.kind)
    };
    ui.text(&summary, r.inset(4., 0.), 12., 600, ui.c.accent);
}

pub fn review(ui: &mut Ui, mut area: Rect) {
    let Some((key, event)) = ui.st.suggestions.review else { return };
    let header = if event { label("核对本机日程", "Review local event") } else { label("核对本机待办", "Review local task") };
    let mut top = area.cut_top(22.);
    if let Some(note) = ui.st.proposal(key).and_then(|p| ui.st.notes.iter().find(|n| n.id == p.id)) {
        ui.right(&note.app, top.cut_right(150.), 12., 400, ui.c.dim);
        if area.h >= 140. {
            let preview = if note.body.is_empty() { &note.title } else { &note.body };
            let body = area.cut_top(if area.h >= 160. { 54. } else { 36. });
            ui.p.text(&preview.replace('\n', " "), body, smooth_compose::TextStyle { size: 12.5, weight: 400, align: smooth_compose::Align::Left, color: ui.c.dim, wrap: true });
            area.cut_top(5.);
        }
    }
    ui.text(header, top, 13., 600, ui.c.accent);
    ui.field(area.cut_top(32.), Field::PlanTitle, label("标题", "Title"), None, 13.);
    area.cut_top(3.);
    if event {
        ui.field(area.cut_top(30.), Field::PlanAt, label("请填日期和时间　YYYY-MM-DD HH:MM", "YYYY-MM-DD HH:MM"), None, 13.);
    } else {
        ui.text(label("仅在确认后添加，原通知保留。", "Only saved after confirmation."), area.cut_top(29.), 12., 400, ui.c.dim);
    }
    let mut buttons = area.cut_top(33.);
    ui.button(buttons.cut_right(105.).center(100., 28.), None, label("确认添加", "Confirm"), Kind::Primary, Act::Suggest(key, Choice::Confirm));
    ui.button(buttons.cut_right(74.).center(70., 28.), None, label("取消", "Cancel"), Kind::Quiet, Act::Suggest(key, Choice::Cancel));
    if event {
        let hint = match parse_stamp(ui.st.draft(Field::PlanAt).trim()) {
            Some(t) if t <= ui.st.now => label("请选择未来时间", "Choose a future time"),
            Some(_) => label("请核对日期与到场时间", "Check date and time"),
            None => label("请补全日期和时间", "Enter date and time"),
        };
        ui.text(hint, buttons.inset(3., 0.), 12., 400, ui.c.dim);
    }
}
impl Proposal {
    pub fn key(&self) -> u64 {
        self.key
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::tests::{screen, state, Easel};
    use crate::views::home;
    use crate::xyos::suggestions::detect::detect;

    fn sample(text: &str) -> State {
        let mut st = state();
        st.cfg.home.xyos = true;
        st.cfg.home.notifications = true;
        st.cfg.home.todo = true;
        st.cfg.home.calendar = true;
        st.now = util::local_now();
        st.tab = Tab::Notes;
        st.notes = vec![Note {
            id: 42,
            app: "Mail".into(),
            aumid: "test-mail".into(),
            title: "来自招聘平台".into(),
            body: text.into(),
            at: util::now() - 3,
            face: None,
            click: None,
            source: None,
            tray: None,
            actions: vec![],
            asks: false,
        }];
        st.todos.clear();
        st.own.clear();
        st.rescan_suggestions();
        st
    }

    #[test]
    fn preliminary_is_a_review_not_an_appointment() {
        let mut st = sample("星海研究院2027年校园招聘线下笔试预…");
        let p = st.suggestions.note(42).unwrap();
        assert_eq!(p.hint.kind, "线下笔试");
        assert!(p.hint.tentative && p.hint.when.is_none());
        let k = p.key;
        assert_eq!(st.suggestion_text(k).unwrap(), "核对星海研究院线下笔试时间、地点及确认要求");
        assert!(st.confirm_proposal(k).is_err());
        assert!(st.begin_review(k, true));
        assert!(st.draft(Field::PlanAt).is_empty());
        assert!(st.confirm_proposal(k).is_err());
        st.clear_review();
        assert!(st.begin_review(k, false));
        assert!(st.own.is_empty() && st.todos.is_empty());
        st.drafts.insert(Field::PlanTitle, TextBox::new("核对安排"));
        assert_eq!(st.confirm_proposal(k), Ok(false));
        assert!(st.confirm_proposal(k).is_err());
        assert_eq!(st.todos.len(), 1);
        assert_eq!(st.todos[0].text, "核对安排");
        assert_eq!(st.notes.len(), 1);
        assert!(st.own.is_empty());
    }

    #[test]
    fn timestamps_are_relative_to_receipt_and_never_to_opening_the_panel() {
        let d = Date::new(2026, 12, 31);
        let at = |text| detect("面试邀请", text, d, d.at(720)).unwrap().when;
        assert_eq!(at("明天下午2点半参加线下面试"), Some(d.add(1).at(870)));
        assert_eq!(at("1月2日 09：30"), Some(d.add(2).at(570)));
        assert_eq!(at("2027-01-03 16:40"), Some(d.add(3).at(1000)));
        for text in [
            "2027校招线下面试预通知",
            "明天14:00前回复",
            "明天14:00到15:00",
            "1月3日另行通知",
            "报名截止明天15:00",
            "今天14:65",
            "明天24:30",
            "2027年2月29日10:30",
            "18:00",
            "后天上午",
            "明天或后天14:00",
        ] {
            assert_eq!(at(text), None, "{text}");
        }
        let jan = Date::new(2026, 1, 1);
        assert_eq!(detect("会议通知", "2027年1月4日15:00", jan, jan.at(0)).unwrap().when, Some(Date::new(2027, 1, 4).at(900)));
        assert!(detect("线上面试邀请", "明天 09:30", d, d.add(1).at(590)).is_none());
        for invalid in ["2027-02-29 17:00", "2027-01-20 29:00", "0", "15:30", "明天下午", ""] {
            assert!(parse_stamp(invalid).is_none());
        }
    }

    #[test]
    fn quiet_and_sensitive_notifications_are_not_offered() {
        let d = Date::new(2027, 1, 1);
        for body in ["最近面试怎么样", "线下面试已取消", "面试结果通知", "笔试成绩通知", "招聘面试技巧", "面试通知，验证码 123456", "银行卡预约成功", "软件更新", "任务已完成"]
        {
            assert!(detect("", body, d, d.at(0)).is_none(), "{body}");
        }
        for text in ["线下面试预通知", "在线测评邀请", "会议邀请", "预约成功", "提交材料", "报名截止提醒"] {
            assert!(detect("", text, d, d.at(0)).is_some())
        }
        let st = sample("星海研究院线下面试预通知 https://example.org/x me@example.org");
        assert!(!st.suggestions.note(42).unwrap().hint.todo().contains("example"));
    }

    #[test]
    fn stale_click_duplicate_muting_and_switches() {
        let mut st = sample("明天14:00线下面试通知");
        st.notes.push(Note { id: 43, ..st.notes[0].clone() });
        st.rescan_suggestions();
        assert_eq!(st.suggestions.items.len(), 1);
        let k = st.suggestions.items[0].key;
        assert!(st.begin_review(k, true));
        st.notes[0].body = "内容已变".into();
        assert!(st.confirm_proposal(k).is_err());
        st.rescan_suggestions();
        assert!(!st.suggestions.reviewing());
        assert!(st.own.is_empty());
        let k = st.suggestions.items[0].key;
        assert!(st.begin_review(k, true));
        assert_eq!(st.confirm_proposal(k), Ok(true));
        assert_eq!(st.own.len(), 1);
        st.suggestions = Suggestions::default();
        st.rescan_suggestions();
        assert!(st.suggestions.items.is_empty());
        st.own.clear();
        st.cfg.home.xy_suggestions = false;
        st.rescan_suggestions();
        assert!(st.suggestions.items.is_empty());
        st.cfg.home.xy_suggestions = true;
        st.cfg.home.xyos = false;
        st.rescan_suggestions();
        assert!(st.suggestions.items.is_empty());
        st.cfg.home.xyos = true;
        st.cfg.alerts.muted.push("test-mail".into());
        st.rescan_suggestions();
        assert!(st.suggestions.items.is_empty());
    }

    #[test]
    fn notification_and_todo_cards_only_offer_review() {
        let mut st = sample("线下面试预通知");
        let easel = Easel::new();
        let ctx = screen(850.);
        for tab in [Tab::Todo, Tab::Notes] {
            st.tab = tab;
            let view = easel.draw(&st, ctx, (420., 400.), home::body);
            for choice in [Choice::Todo, Choice::Event, Choice::Draft, Choice::Compose, Choice::Ignore] {
                assert!(view.spots.iter().any(|s| matches!(s.act,Act::Suggest(_,c) if c==choice)));
            }
            assert!(!view.spots.iter().any(|s| matches!(s.act, Act::Suggest(_, Choice::Confirm))));
        }
        let key = st.suggestions.items[0].key;
        st.hide_proposal(key);
        st.rescan_suggestions();
        assert!(st.suggestions.items.is_empty() && st.notes.len() == 1 && st.own.is_empty() && st.todos.is_empty());
    }

    #[test]
    #[ignore = "Opt-in read-only check. Pass a single Windows notification XML payload over stdin."]
    fn check_notification() {
        use std::io::Read;
        let mut xml = String::new();
        std::io::stdin().take(65536).read_to_string(&mut xml).unwrap();
        let mut lines = smooth_core::toast::lines(&xml, &[]);
        assert!(!lines.is_empty());
        let title = lines.remove(0);
        let mut st = sample(&lines.join("\n"));
        st.notes[0].title = title;
        st.rescan_suggestions();
        let p = st.suggestions.note(42).expect("No suggestion");
        println!("{} / tentative={} / time={} / source={} / writes={}", p.hint.kind, p.hint.tentative, p.hint.when.is_some(), p.hint.subject != p.hint.kind, st.todos.len() + st.own.len());
    }
}
