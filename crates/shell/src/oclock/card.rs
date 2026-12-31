//! The preview and native windows use exactly the same artwork and hit regions.
use super::{Clock, Command, Phase};
use crate::xyos::label;
use smooth_compose::{Align, Gfx, Painter, Step, TextStyle};
use smooth_core::{color::rgb, rect, Rect};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    Warn,
    Rest,
    Side,
    Journal,
}
impl Mode {
    pub fn size(self) -> (f32, f32) {
        match self {
            Self::Warn => (430., 180.),
            Self::Side => (554., 222.),
            _ => (554., 474.),
        }
    }
    pub fn edit(self) -> bool {
        matches!(self, Self::Rest | Self::Journal)
    }
}
pub fn field() -> Rect {
    rect(42., 288., 470., 90.)
}

pub struct Card<'a> {
    pub clock: &'a Clock,
    pub message: &'a str,
    pub enabled: bool,
    pub can_save: bool,
    pub hint: &'a str,
}
pub struct Frame {
    pub pixels: Vec<u8>,
    pub w: i32,
    pub h: i32,
    pub scale: f32,
    pub buttons: Vec<(Rect, Command)>,
}

fn landscape(p: &Painter, w: f32, h: f32) {
    let lake = 0x102e35;
    p.fill_gradient(rect(0., 0., w, h), 0., &[(0., rgb(0x102735)), (0.65, rgb(0x28616a)), (1., rgb(0x548984))], false);
    let x = w - 106.;
    for (r, opacity) in [(74., 0.035), (56., 0.06), (41., 0.08)] {
        p.circle(x, 77., r, rgb(0xffedc1).alpha(opacity));
    }
    p.circle(x, 77., 26., rgb(0xffe6ac));
    for (dx, y, r) in [(25., 35., 1.4), (108., 64., 1.2), (151., 21., 1.), (214., 62., 1.6), (239., 34., 0.8), (47., 79., 0.9), (179., 87., 1.)] {
        p.circle(w - dx, y, r, rgb(0xfff0cc).alpha(0.8));
    }
    use Step::{Curve, Line};
    for (top, d, col) in [(96., 0., 0x467c79), (113., -54., 0x2b6166), (130., 28., 0x19444e)] {
        let start = w - 345.;
        p.shape(
            (start, h),
            &[
                Curve((start + 40., h - 8.), (w - 215. + d, top - 14.), (w - 174. + d, top + 9.)),
                Curve((w - 111. + d, top + 35.), (w - 77. + d, top - 43.), (w, top - 11.)),
                Line(w, h),
                Line(start, h),
            ],
            rgb(col),
        );
    }
    p.fill_gradient(rect(0., 0., w, h), 0., &[(0., rgb(0x0d2934)), (0.38, rgb(0x0d2934).alpha(0.88)), (0.83, rgb(0x0d2934).alpha(0.))], true);
    if h > 160. {
        p.shape((0., h - 50.), &[Curve((150., h - 52.), (280., h - 2.), (407., h - 32.)), Curve((449., h - 40.), (493., h - 64.), (w, h - 58.)), Line(w, h), Line(0., h)], rgb(lake));
    }
}
impl Card<'_> {
    pub fn paint(&self, gfx: &Gfx, mode: Mode, scale: f32) -> windows::core::Result<Frame> {
        let c = self.clock;
        let (w, h) = mode.size();
        let (width, height) = ((w * scale).round() as u32, (h * scale).round() as u32);
        let mut buttons = vec![];
        let pixels = gfx.offscreen(width, height, scale, |p| {
            let ink = 0xecf7f5;
            let mint = 0x98e0c8;
            let muted = 0xb3cdcb;
            let t = |s: &str, a: Rect, size: f32, weight: u16, color: u32, align: Align| p.text(s, a, TextStyle { size, weight, color: rgb(color), align, wrap: false });
            let mut button = |a: Rect, name: &str, act: Command, primary: bool, enabled: bool| {
                let (bg, fg) = if !enabled {
                    (0x1b3c42, 0x88a3a5)
                } else if primary {
                    (mint, 0x0b3035)
                } else {
                    (0x244951, ink)
                };
                p.fill(a, 11., rgb(bg));
                t(name, a, 13.5, 600, fg, Align::Center);
                if enabled {
                    buttons.push((a, act));
                }
            };
            p.fill(p.area(), 0., rgb(0x102e35));
            let left = Align::Left;
            if mode == Mode::Warn {
                landscape(p, w, 180.);
                let title = if c.left == 0 { label("稍停片刻就开始休息", "Starting shortly") } else { label("秒后休息", "seconds until break") };
                if c.left > 0 {
                    t(&format!("{:02}", c.left), rect(22., 9., 68., 58.), 43., 600, ink, left);
                }
                t(title, rect(if c.left == 0 { 24. } else { 93. }, 20., 220., 40.), 19., 600, ink, left);
                t(&format!("{}  ·  {} {}", c.why.text(), c.duration / 60, label("分钟", "min")), rect(25., 69., 265., 25.), 13., 400, mint, left);
                button(rect(20., 127., 118., 36.), label("现在休息", "Start now"), Command::Start, true, true);
                for (i, n) in [1, 2, 5].iter().enumerate() {
                    button(rect(146. + i as f32 * 90., 127., 82., 36.), &format!("+{n} {}", label("分钟", "min")), Command::Later(n * 60), false, true);
                }
                return;
            }
            landscape(p, w, 210.);
            let status = mode == Mode::Journal;
            let done = c.phase == Phase::Done;
            let tag = if done {
                label("休息结束", "Break complete")
            } else if status {
                label("动态休息", "Adaptive breaks")
            } else {
                label("片刻休息", "A moment to rest")
            };
            p.circle(34., 35., 4., rgb(mint));
            let by = if status || c.why == super::Why::Normal || c.why == super::Why::Manual { "OCLOCK" } else { c.why.text() };
            t(&format!("{tag}    /    {by}"), rect(48., 21., 336., 28.), 13., 600, mint, left);
            t(&c.display(), rect(26., 44., 288., 83.), 62., 600, ink, left);
            let advice = if status {
                c.why.text()
            } else if done {
                label("准备好了，就从这里继续。", "Ready when you are.")
            } else {
                match (c.duration.saturating_sub(c.left) / 45) % 3 {
                    0 => label("放松肩膀，把视线移向远处。", "Relax your shoulders. Look into the distance."),
                    1 => label("起身走几步，喝一口水。", "Take a short walk and a sip of water."),
                    _ => label("慢慢呼吸，让双手也休息一下。", "Breathe slowly. Rest your hands."),
                }
            };
            t(advice, rect(32., 134., 381., 27.), 15., 400, ink, left);
            let progress = if status { c.worked as f32 / (c.worked + c.left).max(1) as f32 } else { 1. - c.left as f32 / c.duration.max(1) as f32 };
            p.fill(rect(32., 186., 490., 4.), 2., rgb(0x34565d));
            p.fill(rect(32., 186., (490. * progress).max(4.), 4.), 2., rgb(mint));
            if mode == Mode::Side {
                return;
            }
            t(label("休息心得", "Reflection"), rect(32., 207., 132., 28.), 17., 600, ink, left);
            t(self.message, rect(169., 208., 352., 26.), 12.5, 400, mint, Align::Right);
            t(self.hint, rect(32., 235., 490., 27.), 13., 400, muted, left);
            p.fill(rect(28., 274., 498., 118.), 14., rgb(0x0a232a));
            if status {
                button(rect(28., 410., 82., 40.), label("收起", "Close"), Command::Close, false, true);
                button(rect(118., 410., 86., 40.), if c.paused { label("继续", "Resume") } else { label("暂停", "Pause") }, Command::Toggle, false, true);
                button(rect(212., 410., 118., 40.), label("现在休息", "Start now"), Command::Start, false, true);
            } else if done {
                button(rect(28., 410., 171., 40.), label("返回工作", "Back to work"), Command::Close, true, true);
            } else {
                button(rect(28., 410., 171., 40.), label("紧急延后 5 分钟", "Snooze 5 min"), Command::Later(300), false, true);
            }
            let submit = if self.enabled { label("写入逍遥日记", "Save to XYOS") } else { label("草稿仅保存在本机", "Local draft only") };
            button(rect(340., 410., 186., 40.), submit, Command::Save, !done, self.enabled && self.can_save);
        })?;
        Ok(Frame { pixels, w: width as i32, h: height as i32, scale, buttons })
    }
}
