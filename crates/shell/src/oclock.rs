//! Adaptive breaks live in the regular Smooth U message loop. Idle when disabled.
mod card;
mod clock;
mod diary;
mod window;
use self::card::{Card, Mode};
use self::clock::{Context, Phase, Why};
use crate::app::{App, Tick};
use crate::jobs::Msg;
use crate::state::{Act, What};
use crate::ui::{Kind, Ui};
use crate::views::topic;
use crate::xyos::label;
pub use clock::Clock;
use smooth_compose::Gfx;
use smooth_core::Rect;
use smooth_platform::{privacy, util, wins};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc,
};
use std::time::Instant;
use windows::Win32::System::SystemInformation::GetTickCount64;
use windows::Win32::UI::Input::KeyboardAndMouse::{RegisterHotKey, UnregisterHotKey, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, VK_F12};

pub const HOTKEY: i32 = 0x5c31;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Command {
    Status,
    Close,
    Start,
    Later(u32),
    Toggle,
    Save,
}

#[derive(Default)]
pub struct Timeline {
    pub blocks: Vec<(i64, i64)>,
    pub running: bool,
}
pub enum Reply {
    Plan(Arc<AtomicBool>, Option<Timeline>),
    Saved(bool),
}
#[derive(Default)]
pub struct Controller {
    windows: window::Windows,
    diary: diary::Diary,
    enabled: bool,
    hotkey: bool,
    journal: bool,
    plan: Option<Timeline>,
    next_read: u64,
    reading: Option<Arc<AtomicBool>>,
    shared: bool,
    check_share: u64,
    live: usize,
    paused_focus: Option<Instant>,
}
impl Controller {
    fn forget(&mut self) {
        if let Some(ticket) = self.reading.take() {
            ticket.store(true, Ordering::Release)
        }
        self.plan = None;
        self.next_read = 0;
    }
    fn capture(&mut self) {
        if let Some(text) = self.windows.text() {
            self.diary.edit(text)
        }
        self.diary.persist();
    }
}

impl App {
    pub fn oclock_setup(&mut self) {
        self.breaks.forget();
        if !self.st.cfg.home.oclock {
            self.oclock_stop();
            return;
        }
        if !self.breaks.enabled {
            if !self.breaks.diary.sending {
                self.breaks.diary = diary::Diary::open();
            }
            self.breaks.hotkey = unsafe { RegisterHotKey(Some(util::hwnd(self.link_host())), HOTKEY, MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT, VK_F12.0 as u32).is_ok() };
            self.breaks.enabled = true;
            self.st.rest = Clock::default();
        }
        self.after(Tick::Oclock, 0);
    }
    pub fn oclock_stop(&mut self) {
        if !self.breaks.enabled {
            return;
        }
        self.cancel(Tick::Oclock);
        self.breaks.forget();
        self.breaks.capture();
        self.breaks.windows.close();
        crate::win::oclock_live(self.link_host(), 0);
        self.breaks.enabled = false;
        self.breaks.journal = false;
        self.breaks.live = 0;
        if self.breaks.hotkey {
            unsafe {
                let _ = UnregisterHotKey(Some(util::hwnd(self.link_host())), HOTKEY);
            }
            self.breaks.hotkey = false;
        }
        self.break_focus(false);
    }
    fn break_focus(&mut self, rest: bool) {
        if rest {
            if let Some(t) = self.st.timer.as_mut().filter(|t| t.focus && t.paused.is_none() && !t.over()) {
                self.breaks.paused_focus = Some(t.ends);
                t.paused = Some(t.left());
                self.timer_changed();
            }
        } else if let Some(id) = self.breaks.paused_focus.take() {
            if let Some(t) = self.st.timer.as_mut().filter(|t| t.ends == id && t.focus && t.paused.is_some()) {
                t.go_on();
                self.timer_changed();
            }
        }
    }
    pub fn oclock_reply(&mut self, reply: Reply) {
        match reply {
            Reply::Plan(ticket, plan) => {
                if self.breaks.reading.as_ref().is_some_and(|p| Arc::ptr_eq(p, &ticket)) {
                    self.breaks.plan = plan;
                    self.breaks.reading = None;
                }
            }
            Reply::Saved(ok) => {
                self.breaks.diary.complete(ok);
                if ok {
                    self.breaks.windows.clear_text();
                }
                if self.breaks.enabled {
                    self.after(Tick::Oclock, 0);
                }
            }
        }
    }
    fn break_context(&mut self, now: u64, visible: bool) -> Context {
        let idle = util::idle_seconds();
        let mut c = Context { idle, away: !visible, ..Default::default() };
        if !visible || idle >= 120 && !self.st.rest.resting() && !self.breaks.journal {
            return c;
        }
        if now >= self.breaks.check_share {
            self.breaks.shared = privacy::shared();
            self.breaks.check_share = now + if self.st.rest.phase == Phase::Warn || self.st.rest.resting() { 2 } else { 10 };
        }
        c.presenting = self.breaks.shared || wins::presenting();
        if self.st.rest.resting() || self.st.rest.paused {
            return c;
        }
        c.fullscreen = self.game || wins::fullscreen(wins::foreground()).is_some();
        let local = util::local_now();
        c.focus = self.st.timer.as_ref().filter(|t| t.focus && t.paused.is_none() && !t.over()).map(|t| t.left().as_secs() as u32);
        for e in self.st.events.iter().filter(|e| !e.all_day && e.end > local && e.start <= local + 86400) {
            c.event(e.start - local, e.end - local, false);
        }
        for e in self.st.own.iter().filter(|e| e.start >= local && e.start <= local + 86400) {
            c.event(e.start - local, 0, false);
        }
        if self.st.cfg.home.xyos {
            if now >= self.breaks.next_read && self.breaks.reading.is_none() {
                let ticket = Arc::new(AtomicBool::new(false));
                self.breaks.reading = Some(ticket.clone());
                self.breaks.next_read = now + 45;
                let link = self.link.clone();
                util::thread("oclock-plan", move || {
                    let plan = crate::xyos::break_timeline(&ticket);
                    link.send(Msg::Oclock(Reply::Plan(ticket, plan)));
                });
            }
            if let Some(plan) = &self.breaks.plan {
                c.running = plan.running;
                for &(s, e) in &plan.blocks {
                    c.event(s - local, e - local, true);
                }
            }
        }
        c
    }
    pub fn oclock_tick(&mut self, visible: bool) {
        if !self.breaks.enabled {
            return;
        }
        self.breaks.capture();
        let now = unsafe { GetTickCount64() } / 1000;
        if !self.breaks.hotkey && now.is_multiple_of(30) {
            self.breaks.hotkey = unsafe { RegisterHotKey(Some(util::hwnd(self.link_host())), HOTKEY, MOD_CONTROL | MOD_SHIFT | MOD_NOREPEAT, VK_F12.0 as u32).is_ok() };
        }
        let live = 1 + usize::from(self.breaks.hotkey);
        if self.breaks.live != live {
            crate::win::oclock_live(self.link_host(), live);
            self.breaks.live = live;
        }
        let c = self.break_context(now, visible);
        let work = self.st.cfg.home.work_minutes as u32 * 60;
        let rest = self.st.cfg.home.rest_minutes as u32 * 60;
        let was = self.st.rest.phase;
        let announce = self.st.rest.tick(now, c, work, rest);
        if announce && !self.quiet() {
            self.say(label("即将休息", "Break soon"), self.st.rest.why.text());
        }
        if self.st.rest.phase == Phase::Rest && was != Phase::Rest {
            self.breaks.journal = false;
            self.close(false);
            self.break_focus(true);
        }
        if !self.st.rest.resting() {
            self.break_focus(false);
        }
        if c.presenting || !visible {
            self.breaks.journal = false;
        }
        if self.st.rest.phase == Phase::Warn && was != Phase::Warn {
            self.breaks.check_share = 0;
        }
        self.break_window(visible && !c.presenting);
        self.later(Tick::Oclock, 1000);
    }
    fn break_window(&mut self, visible: bool) {
        let s = &mut self.breaks;
        self.st.rest.noted = !s.diary.text.is_empty();
        self.st.rest.pending = s.diary.sending;
        let c = &self.st.rest;
        let mode = match c.phase {
            _ if !visible => None,
            Phase::Warn => Some(Mode::Warn),
            Phase::Rest | Phase::Done => Some(Mode::Rest),
            Phase::Work if s.journal => Some(Mode::Journal),
            _ => None,
        };
        if let Some(mode) = mode {
            let d = &s.diary;
            let enabled = self.st.cfg.home.xyos;
            let hint = label("刚才做到哪了？回来先做什么？", "Where did you stop? What comes next?");
            let card = Card { clock: c, message: d.message(enabled), hint, enabled, can_save: !d.sending && !d.blocked && !d.text.trim().is_empty() };
            if s.windows.show(&self.gfx, mode, &card, &d.text, d.sending || d.blocked).is_err() {
                s.windows.close();
                s.journal = false;
                self.st.rest.postpone(300);
                self.break_focus(false);
                self.say("oclock", label("窗口不可用，5 分钟后重试", "Window unavailable. Retrying in 5 minutes."));
            }
        } else {
            s.windows.close();
        }
        if matches!(self.panel(), Some(What::Home)) {
            self.dirty |= topic::TIMER
        }
    }
    pub fn oclock_action(&mut self, action: Command) {
        if !self.breaks.enabled {
            return;
        }
        self.breaks.capture();
        if matches!(action, Command::Status | Command::Start) && privacy::shared() {
            if matches!(self.panel(), Some(What::Home)) {
                self.close(false)
            }
            return;
        }
        let c = &mut self.st.rest;
        let phase = c.phase;
        match action {
            Command::Status if phase == Phase::Work => self.breaks.journal = !self.breaks.journal,
            Command::Close => {
                self.breaks.journal = false;
                match phase {
                    Phase::Done => c.reset(),
                    Phase::Rest | Phase::Warn => c.postpone(300),
                    _ => {}
                }
            }
            Command::Toggle if phase == Phase::Work => c.toggle(),
            Command::Later(seconds) if matches!(phase, Phase::Rest | Phase::Warn) => c.postpone(seconds),
            Command::Start if matches!(phase, Phase::Work | Phase::Warn) => {
                c.start(self.st.cfg.home.rest_minutes as u32 * 60, phase == Phase::Work);
                self.breaks.journal = false;
                self.break_focus(true);
            }
            Command::Save => {
                if let Some(request) = self.breaks.diary.prepare(self.st.cfg.home.xyos) {
                    let link = self.link.clone();
                    util::thread("oclock-save", move || {
                        link.send(Msg::Oclock(Reply::Saved(diary::append(&request).is_some())));
                    });
                }
            }
            _ => return,
        }
        if !self.st.rest.resting() {
            self.break_focus(false);
        }
        if matches!(self.panel(), Some(What::Home)) {
            self.close(false)
        }
        self.break_window(true);
        self.after(Tick::Oclock, 0);
    }
}

pub fn home(ui: &mut Ui, mut a: Rect) {
    let c = &ui.st.rest;
    ui.card(a);
    a = a.inset(10., 6.);
    let start = a.cut_right(88.);
    a.cut_right(6.);
    let journal = a.cut_right(72.);
    a.cut_right(6.);
    let title = if c.paused {
        label("休息已暂停", "Paused").to_string()
    } else if c.why == Why::Presentation || c.why == Why::Meeting {
        label("休息暂缓", "Deferred").to_string()
    } else {
        format!("{}  {}", label("休息", "Break"), c.display())
    };
    ui.text(&title, a.cut_top(17.), 13., 600, ui.c.text);
    ui.text(c.why.text(), a, 11.5, 400, ui.c.dim);
    let note = if c.pending {
        label("写入中", "Saving")
    } else if c.noted {
        label("草稿", "Draft")
    } else {
        label("心得", "Journal")
    };
    ui.button(journal, None, note, Kind::Normal, Act::Oclock(Command::Status));
    ui.button(start, None, label("现在休息", "Break now"), Kind::Normal, Act::Oclock(Command::Start));
}

/// No screen contents, task names, draft data or simulated rest.
pub fn check() -> i32 {
    let dir = util::data_dir();
    let cfg = smooth_core::config::Config::load(&dir.join("config.toml"));
    if !cfg.home.oclock {
        println!("oclock off");
        return 2;
    }
    let live = crate::win::oclock_status();
    println!("oclock running={} hotkey={} work={} rest={} monitors={} presentation={}", live != 0, live == 2, cfg.home.work_minutes, cfg.home.rest_minutes, util::monitors().len(), privacy::shared());
    if cfg.home.xyos {
        let plan = crate::xyos::break_timeline(&AtomicBool::new(false)).is_some();
        let diary = crate::xyos::diary_paths(&dir).is_some();
        println!("XYOS timeline={plan} diary={diary}");
        if !plan || !diary {
            return 3;
        }
    }
    i32::from(live == 0)
}

pub fn preview(gfx: &Gfx, name: &str, scale: f32) -> windows::core::Result<(u32, u32, Vec<u8>)> {
    let mut c = Clock::default();
    let mode = if name == "rest-warning" {
        c.phase = Phase::Warn;
        c.left = 12;
        Mode::Warn
    } else {
        c.phase = if name == "rest-done" { Phase::Done } else { Phase::Rest };
        c.left = if c.phase == Phase::Done { 0 } else { 212 };
        Mode::Rest
    };
    c.why = Why::Timeline;
    c.duration = 300;
    let card = Card {
        clock: &c,
        message: label("确认后才写入日记", "Submit to save to diary"),
        enabled: true,
        can_save: false,
        hint: label("刚才做到哪了？回来先做什么？", "Where did you stop? What comes next?"),
    };
    let frame = card.paint(gfx, mode, scale)?;
    Ok((frame.w as u32, frame.h as u32, frame.pixels))
}
