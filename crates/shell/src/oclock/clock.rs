//! Pure break policy. Elapsed time is monotonic. Agenda offsets are local wall seconds.
use crate::xyos::label;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Phase {
    #[default]
    Work,
    Warn,
    Rest,
    Done,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Why {
    #[default]
    Normal,
    Idle,
    Paused,
    Presentation,
    Fullscreen,
    Meeting,
    BeforeEvent,
    Timeline,
    Focus,
    Task,
    Gap,
    Earlier,
    Later,
    Typing,
    Manual,
}
impl Why {
    pub fn text(self) -> &'static str {
        match self {
            Self::Normal => label("按实际使用时间累计", "Counting active time"),
            Self::Idle => label("设备空闲，暂停计时", "Device idle · paused"),
            Self::Paused => label("已手动暂停", "Manually paused"),
            Self::Presentation => label("演示中，结束后提醒", "After presentation"),
            Self::Fullscreen => label("全屏使用中，稍后提醒", "Full screen · deferred"),
            Self::Meeting => label("日程进行中，结束后提醒", "After calendar event"),
            Self::BeforeEvent => label("日程前留出休息时间", "Before next event"),
            Self::Timeline => label("衔接逍遥时间块", "At timeline boundary"),
            Self::Focus => label("衔接本轮专注", "At focus boundary"),
            Self::Task => label("逍遥任务正在计时", "Active XYOS task"),
            Self::Gap => label("趁任务间隙休息", "Between tasks"),
            Self::Earlier => label("已按你的选择提前", "Moved earlier"),
            Self::Later => label("已按你的选择延后", "Snoozed"),
            Self::Typing => label("等待输入停顿", "Finishing input"),
            Self::Manual => label("主动休息", "Manual break"),
        }
    }
}

#[derive(Default, Clone, Copy)]
pub struct Context {
    pub idle: u32,
    pub away: bool,
    pub presenting: bool,
    pub fullscreen: bool,
    pub focus: Option<u32>,
    pub running: bool,
    pub block: Option<u32>,
    pub meeting: Option<u32>,
    pub next: Option<u32>,
}
impl Context {
    pub fn event(&mut self, start: i64, end: i64, task: bool) {
        if start > 0 {
            self.next = Some(self.next.unwrap_or(u32::MAX).min(start.min(86400) as u32));
        } else if end > 0 {
            let slot = if task { &mut self.block } else { &mut self.meeting };
            *slot = Some(slot.unwrap_or(0).max(end.min(86400) as u32));
        }
    }
}

pub const MAX_DELAY: i32 = 30;

#[derive(Default)]
pub struct Clock {
    pub phase: Phase,
    pub why: Why,
    pub worked: u32,
    pub left: u32,
    pub duration: u32,
    pub paused: bool,
    pub noted: bool,
    pub pending: bool,
    last: Option<u64>,
    goal: u32,
    snooze: u32,
    // Snapshot the estimated active-time deadline when first dragged. Never
    // accumulate per-pointer deltas or write this one-cycle choice to config.
    anchor: Option<u32>,
    delay: i32,
    grace: u32,
    busy: bool,
    away_secs: u32,
    announced: bool,
}
impl Clock {
    pub fn resting(&self) -> bool {
        matches!(self.phase, Phase::Rest | Phase::Done)
    }
    pub fn display(&self) -> String {
        format!("{:02}:{:02}", self.left / 60, self.left % 60)
    }
    pub fn reset(&mut self) {
        *self = Self { paused: self.paused, last: self.last, noted: self.noted, pending: self.pending, ..Self::default() };
    }
    pub fn delay(&self) -> i32 {
        self.delay
    }
    pub fn adjustable(&self) -> bool {
        !self.paused && !self.resting() && !matches!(self.why, Why::Presentation | Why::Meeting)
    }
    fn adjustment_reason(&self) -> Why {
        if self.delay < 0 {
            Why::Earlier
        } else {
            Why::Later
        }
    }
    pub fn set_delay(&mut self, minutes: i32) {
        if !self.adjustable() {
            return;
        }
        let initial = if self.phase == Phase::Warn { self.worked } else { self.worked + self.left };
        let anchor = self.anchor.unwrap_or(initial);
        // Keep at least one active second before the regular warning. Once the
        // warning is visible, only postponement is available.
        let available = anchor.saturating_sub(self.worked).saturating_sub(1) / 60;
        let minutes = minutes.clamp(-(available as i32).min(MAX_DELAY), MAX_DELAY);
        if self.delay == minutes {
            return;
        }
        self.anchor = Some(anchor);
        self.delay = minutes;
        self.goal = anchor.saturating_add_signed(minutes * 60);
        self.left = self.goal.saturating_sub(self.worked);
        self.phase = Phase::Work;
        if minutes == 0 {
            self.anchor = None;
            self.why = Why::Normal;
        } else {
            self.why = self.adjustment_reason();
        }
        if self.left > 120 {
            self.announced = false;
        }
    }
    pub fn postpone(&mut self, seconds: u32) {
        self.anchor = None;
        self.delay = 0;
        self.phase = Phase::Work;
        self.paused = false;
        self.snooze = self.worked + seconds;
        self.left = seconds;
        self.why = Why::Later;
        self.announced = true;
    }
    pub fn start(&mut self, base: u32, manual: bool) {
        if manual {
            self.why = Why::Manual;
            self.duration = base;
        }
        self.phase = Phase::Rest;
        self.left = self.duration;
        self.paused = false;
    }
    pub fn toggle(&mut self) {
        self.paused = !self.paused;
        self.phase = Phase::Work;
        self.why = if self.paused { Why::Paused } else { Why::Normal };
    }
    // A natural pause can bring a break forward by up to a quarter of a cycle.
    // Deferrals for ongoing work are bounded; actual presentations are protected.
    fn plan(&self, c: Context, work: u32, rest: u32) -> (u32, Why) {
        let margin = (work / 4).min(600);
        let early = work - margin;
        let late = work + margin;
        if let Some(anchor) = self.anchor {
            return (anchor.saturating_add_signed(self.delay * 60), self.adjustment_reason());
        }
        if self.snooze > 0 {
            return (self.snooze, Why::Later);
        }
        let boundary = |left: u32| self.worked.saturating_add(left);
        if let Some(next) = c.next {
            let finish = boundary(next);
            let budget = rest + 75;
            if finish >= early + budget && finish <= work + budget && next >= rest + 30 {
                return ((finish - budget).min(work), Why::BeforeEvent);
            }
        }
        let busy = c.focus.is_some() || c.running || c.block.is_some();
        if self.busy && !busy && self.worked >= early {
            return (self.worked, Why::Gap);
        }
        if let Some(t) = c.focus {
            return (if boundary(t) < early { work } else { boundary(t).min(late) }, Why::Focus);
        }
        if let Some(t) = c.block {
            return (if boundary(t) < early { work } else { boundary(t).min(late) }, Why::Timeline);
        }
        if c.running {
            return (work + margin / 2, Why::Task);
        }
        (work, Why::Normal)
    }
    /// True once per cycle for a quiet two-minute heads-up.
    pub fn tick(&mut self, now: u64, c: Context, work: u32, rest: u32) -> bool {
        let d = now.saturating_sub(self.last.replace(now).unwrap_or(now)).min(86400) as u32;
        self.away_secs = if c.away { self.away_secs + d } else { 0 };
        if d >= 600 || c.idle >= 600 || self.away_secs >= 600 {
            self.reset();
            self.left = work;
            self.why = if self.paused { Why::Paused } else { Why::Idle };
            return false;
        }
        if self.resting() {
            self.left = self.left.saturating_sub(d);
            if self.left == 0 {
                self.phase = Phase::Done
            }
            return false;
        }
        if self.paused {
            self.why = Why::Paused;
            self.left = work.saturating_sub(self.worked);
            return false;
        }
        if c.away || c.idle >= 120 {
            self.phase = Phase::Work;
            self.why = Why::Idle;
            self.left = if let Some(anchor) = self.anchor {
                anchor.saturating_add_signed(self.delay * 60)
            } else if self.snooze > 0 {
                self.snooze
            } else if self.goal > 0 {
                self.goal
            } else {
                work
            }
            .saturating_sub(self.worked);
            return false;
        }
        self.worked += d.min(3);
        let (goal, reason) = self.plan(c, work, rest);
        self.busy = c.running || c.block.is_some() || c.focus.is_some();
        self.goal = goal;
        let protect = if c.presenting {
            Some(Why::Presentation)
        } else if c.meeting.is_some() {
            Some(Why::Meeting)
        } else if c.fullscreen && self.worked < work + (work / 4).min(600) {
            Some(Why::Fullscreen)
        } else {
            None
        };
        if let Some(why) = protect {
            self.phase = Phase::Work;
            self.why = why;
            self.left = goal.saturating_sub(self.worked).max(c.meeting.unwrap_or(0));
            return false;
        }
        if self.phase == Phase::Warn {
            let extra = d.saturating_sub(self.left);
            self.left = self.left.saturating_sub(d);
            if self.left == 0 {
                if c.idle < 2 && self.grace > extra {
                    self.grace -= extra;
                    self.why = Why::Typing;
                } else {
                    self.start(rest, false)
                }
            }
            return false;
        }
        self.left = goal.saturating_sub(self.worked);
        self.why = reason;
        if self.left == 0 {
            let extra = (rest / 5).min(60);
            self.duration = if self.worked + 300 <= work {
                rest - extra
            } else if self.worked >= work + 300 {
                rest + extra
            } else {
                rest
            };
            self.phase = Phase::Warn;
            self.anchor = None;
            self.delay = 0;
            self.left = 15;
            self.grace = 15;
        } else if self.left <= 120 && !self.announced && !self.busy && !c.fullscreen {
            self.announced = true;
            return true;
        }
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn active(n: u32) -> Clock {
        Clock { worked: n, last: Some(0), ..Default::default() }
    }
    fn step(clock: &mut Clock, now: u64, c: Context) {
        clock.tick(now, c, 2400, 300);
    }
    #[test]
    fn normal_baseline_input_grace_rest_and_finish() {
        let mut clock = active(2399);
        step(&mut clock, 1, Context::default());
        assert_eq!((clock.phase, clock.left, clock.duration), (Phase::Warn, 15, 300));
        step(&mut clock, 16, Context::default());
        assert_eq!(clock.why, Why::Typing);
        step(&mut clock, 17, Context { idle: 2, ..Default::default() });
        assert_eq!((clock.phase, clock.left), (Phase::Rest, 300));
        step(&mut clock, 317, Context { idle: 300, ..Default::default() });
        assert_eq!(clock.phase, Phase::Done);
        clock.reset();
        assert_eq!(clock.worked, 0);
    }
    #[test]
    fn idle_lock_and_sleep() {
        let mut clock = active(1020);
        step(&mut clock, 1, Context { idle: 120, ..Default::default() });
        step(&mut clock, 2, Context { away: true, ..Default::default() });
        assert_eq!(clock.worked, 1020);
        step(&mut clock, 3, Context { idle: 600, ..Default::default() });
        assert_eq!(clock.worked, 0);
        clock.worked = 100;
        step(&mut clock, 603, Context::default());
        assert_eq!(clock.worked, 0);
        clock.toggle();
        step(&mut clock, 604, Context::default());
        assert!(clock.paused);
        assert_eq!(clock.worked, 0);
    }
    #[test]
    fn task_end_focus_and_timeline() {
        let mut clock = active(1940);
        step(&mut clock, 1, Context { running: true, ..Default::default() });
        assert_eq!(clock.left, 759);
        step(&mut clock, 2, Context::default());
        assert_eq!((clock.phase, clock.why, clock.duration), (Phase::Warn, Why::Gap, 240));
        let mut clock = active(2399);
        step(&mut clock, 1, Context { focus: Some(310), ..Default::default() });
        assert_eq!((clock.why, clock.left), (Why::Focus, 310));
        let mut c = Context::default();
        c.event(-600, 2600, true);
        step(&mut clock, 2, c);
        assert_eq!((clock.why, clock.left), (Why::Timeline, 599));
        clock.worked = 2999;
        step(&mut clock, 3, c);
        assert_eq!((clock.phase, clock.duration), (Phase::Warn, 360));
    }
    #[test]
    fn schedule_and_screen_protection() {
        let mut clock = active(2060);
        let mut ctx = Context::default();
        ctx.event(375, 1700, false);
        step(&mut clock, 1, ctx);
        assert_eq!((clock.why, clock.phase), (Why::BeforeEvent, Phase::Warn));
        ctx.event(-2, 200, false);
        step(&mut clock, 2, ctx);
        assert_eq!((clock.why, clock.phase), (Why::Meeting, Phase::Work));
        clock.worked = 3010;
        step(&mut clock, 3, Context { presenting: true, ..Default::default() });
        assert_eq!((clock.why, clock.phase), (Why::Presentation, Phase::Work));
        step(&mut clock, 4, Context::default());
        assert_eq!((clock.phase, clock.left), (Phase::Warn, 15));
    }
    #[test]
    fn earlier_and_later_share_a_single_baseline() {
        let mut clock = active(99);
        step(&mut clock, 1, Context::default());
        clock.set_delay(-10);
        assert_eq!((clock.worked, clock.left, clock.why), (100, 1700, Why::Earlier));
        step(&mut clock, 2, Context { running: true, ..Default::default() });
        assert_eq!(clock.left, 1699);
        clock.set_delay(5);
        assert_eq!(clock.left, 2599);
        clock.set_delay(-45);
        assert_eq!((clock.delay(), clock.left), (-30, 499));
        step(&mut clock, 3, Context { idle: 150, ..Default::default() });
        assert_eq!(clock.left, 499);
        clock.set_delay(0);
        step(&mut clock, 4, Context::default());
        assert_eq!((clock.worked, clock.left, clock.why), (102, 2298, Why::Normal));
    }
    #[test]
    fn early_drag_never_skips_the_warning() {
        let mut clock = active(2278);
        step(&mut clock, 1, Context::default());
        assert_eq!(clock.left, 121);
        clock.set_delay(i32::MIN);
        assert_eq!((clock.delay(), clock.left, clock.phase), (-2, 1, Phase::Work));
        step(&mut clock, 2, Context::default());
        assert_eq!((clock.phase, clock.left, clock.why), (Phase::Warn, 15, Why::Earlier));
        clock.set_delay(-5);
        assert_eq!((clock.phase, clock.left, clock.delay()), (Phase::Warn, 15, 0));
        clock.set_delay(1);
        assert_eq!((clock.phase, clock.left), (Phase::Work, 60));
        let mut clock = active(2339);
        step(&mut clock, 1, Context::default());
        clock.set_delay(-1);
        assert_eq!((clock.left, clock.delay()), (60, 0));
    }
    #[test]
    fn drag_is_absolute_for_one_cycle_and_preserves_elapsed_time() {
        let mut clock = active(99);
        step(&mut clock, 1, Context::default());
        assert_eq!((clock.worked, clock.left), (100, 2300));
        clock.set_delay(5);
        clock.set_delay(15);
        assert_eq!((clock.worked, clock.left, clock.delay()), (100, 3200, 15));
        step(&mut clock, 2, Context { running: true, ..Default::default() });
        assert_eq!((clock.worked, clock.left), (101, 3199));
        clock.set_delay(6);
        assert_eq!(clock.left, 2659);
        clock.set_delay(90);
        assert_eq!(clock.delay(), MAX_DELAY);
        clock.set_delay(0);
        step(&mut clock, 3, Context { running: true, ..Default::default() });
        assert_eq!((clock.why, clock.left), (Why::Task, 2598));
        clock.set_delay(8);
        clock.reset();
        assert_eq!((clock.worked, clock.delay()), (0, 0));
    }
    #[test]
    fn drag_respects_warning_idle_and_protection() {
        let mut clock = active(2399);
        step(&mut clock, 1, Context::default());
        assert_eq!(clock.phase, Phase::Warn);
        clock.set_delay(10);
        assert_eq!((clock.phase, clock.left), (Phase::Work, 600));
        step(&mut clock, 2, Context { idle: 150, ..Default::default() });
        assert_eq!(clock.left, 600);
        step(&mut clock, 3, Context { presenting: true, ..Default::default() });
        clock.set_delay(1);
        assert_eq!((clock.why, clock.delay()), (Why::Presentation, 10));
        step(&mut clock, 4, Context { idle: 601, ..Default::default() });
        assert_eq!((clock.delay(), clock.left), (0, 2400));
        clock.start(300, true);
        clock.set_delay(20);
        assert_eq!((clock.phase, clock.left), (Phase::Rest, 300));
    }
    #[test]
    fn emergency_delay_is_active_time() {
        let mut clock = active(2312);
        clock.start(300, true);
        clock.postpone(300);
        step(&mut clock, 1, Context { idle: 121, ..Default::default() });
        for t in 2..301 {
            step(&mut clock, t, Context::default())
        }
        assert_eq!((clock.phase, clock.left), (Phase::Work, 1));
        step(&mut clock, 301, Context::default());
        assert_eq!(clock.phase, Phase::Warn);
    }
}
