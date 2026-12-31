//! A notification on a card of its own, in a corner of the screen.
use crate::state::*;
use crate::ui::*;
use smooth_compose::painter::Shared;
use smooth_compose::{Align, TextStyle};
use smooth_core::color::Color;
use smooth_core::i18n::{pair, tr};
use smooth_core::{rect, Rect};

const W: f32 = 360.0;
/// Where the words begin, and how wide they may be.
const X: f32 = 66.0;
const WORDS: f32 = W - X - 18.0;
const TOP: f32 = 54.0;
/// Four lines.
const MOST: f32 = 68.0;

/// What it says, and where a click on it leads.
pub fn whole(t: &Toast) -> (String, Act) {
    let act = match &t.to {
        To::Sender if !t.note.actions.is_empty() => Act::NoteOptions(t.note.id),
        To::Sender | To::Flash | To::Timer(_) | To::Event(_) => Act::NoteOpen(t.note.id),
        To::Thread(id) => Act::Agent(id.clone()),
        To::File(p) if smooth_core::downloads::starts_something(p) => Act::Reveal(p.clone()),
        To::File(p) => Act::Url(p.clone()),
        To::Update => Act::Open(What::Update),
    };
    (pair(t.note.whole_sender(), format!("{}. {}", t.note.title, t.note.body)), act)
}
/// A right click on it leads to a menu about whoever sent it, if that is not us.
pub fn about(st: &State, n: &smooth_platform::notify::Note, flash: bool) -> Option<Act> {
    (!n.aumid.is_empty()).then(|| Act::Open(What::Menu(Menu::Sender(st.sender(n), flash))))
}
/// What else can be done about it: the words on the button, what they mean, and how wide it is.
pub fn extra(st: &State, sh: &Shared, t: &Toast) -> Option<(String, &'static str, Act, f32)> {
    let (label, name, act) = match &t.to {
        To::Sender if !t.note.actions.is_empty() => (tr("Notifications").to_owned(), tr("Notifications"), Act::NoteOptions(t.note.id)),
        To::Sender => {
            let (label, act) = crate::xyos::suggestions::banner(st, t)?;
            (label.into(), label, act)
        }
        To::Timer(_) => (format!("+5 {}", tr("min")), tr("Five more minutes"), Act::Snooze),
        To::Event(Some(link)) => (tr("Join").into(), tr("Join"), Act::Join(link.clone())),
        _ => return None,
    };
    let w = sh.measure(&label, 13.0, 600, None).0.ceil() + 24.0;
    Some((label, name, act, w))
}
/// Who it is from, or the file or the colour it is about.
pub fn face(ui: &mut Ui, t: &Toast, r: Rect) {
    let n = &t.note;
    if let To::File(p) = &t.to {
        return ui.picture(&IconRef::File(p.clone()), r.center(32.0, 32.0));
    }
    match Color::parse(&n.body) {
        _ if !n.aumid.is_empty() || n.face.is_some() => ui.sender(n, r.center(34.0, 34.0)),
        Some(picked) => ui.p.fill(r.center(30.0, 30.0), 9.0, picked),
        None if n.app == smooth_core::APP => super::welcome::mark(ui, r.center(26.0, 26.0)),
        None => ui.p.icon(g::BELL, r, 20.0, ui.c.dim),
    }
}

pub fn size(st: &State, sh: &Shared) -> (f32, f32) {
    let body = st.toast.as_ref().map_or("", |t| &t.note.body);
    let h = if body.is_empty() { 0.0 } else { sh.measure(body, 12.5, 400, Some(WORDS)).1.min(MOST).ceil() + 1.0 };
    (W, TOP + h + 14.0 + if st.toast.as_ref().is_some_and(|t| !t.note.actions.is_empty() || crate::xyos::suggestions::banner(st, t).is_some()) { 34. } else { 0. })
}
pub fn draw(ui: &mut Ui) {
    let (st, c, a) = (ui.st, ui.c, ui.p.area());
    let Some(t) = &st.toast else { return };
    let n = &t.note;
    let (label, act) = whole(t);
    let s = ui.spot(a, &label, super::radius(st, &What::Note, (a.w, a.h)), act);
    s.take = super::bar::offered(st);
    s.alt = about(st, n, t.to == To::Flash).unwrap_or(Act::None);
    face(ui, t, rect(16.0, 16.0, 36.0, 36.0));
    ui.text(&n.app, rect(X, 13.0, WORDS - 58.0, 17.0), 11.5, 400, c.faint);
    ui.headline(if n.title.is_empty() { &n.app } else { &n.title }, n.source.as_deref(), rect(X, 31.0, WORDS, 20.0), 13.5);
    ui.p.text(
        &n.body,
        rect(X, TOP, WORDS, a.h - TOP - 14.0 - if n.actions.is_empty() && crate::xyos::suggestions::banner(st, t).is_none() { 0. } else { 34. }),
        TextStyle { size: 12.5, weight: 400, align: Align::Left, color: c.dim, wrap: true },
    );
    if let Some((label, name, act, w)) = extra(st, ui.p.shared(), t) {
        ui.button(rect(a.w - w - 14.0, a.h - 42.0, w, 28.0), None, &label, Kind::Normal, act).label = name.into();
    }
    ui.icon_button(rect(a.w - 38.0, 8.0, 28.0, 28.0), g::CLOSE, tr("Dismiss"), Act::NoteDismiss(n.id));
    if let To::File(p) = &t.to {
        ui.icon_button(rect(a.w - 68.0, 8.0, 28.0, 28.0), g::FOLDER, tr("Show in folder"), Act::Reveal(p.clone()));
    }
}

type Note = smooth_platform::notify::Note;
pub(super) fn action_rows(ui: &mut Ui, n: &Note, a: &mut Rect) {
    for (i, button) in n.actions.iter().enumerate() {
        let mut line = a.cut_top(36.).inset(8., 2.);
        let width = (ui.p.measure(&button.label, 13., 600) + 26.).clamp(72., line.w.min(155.));
        let b = if let Some((_, placeholder)) = &button.input {
            let b = line.cut_right(width);
            line.cut_right(8.);
            ui.field(line, Field::Reply(n.id, i), placeholder, None, 13.);
            b
        } else {
            line
        };
        ui.button(b, None, &button.label, Kind::Normal, Act::NoteAction(n.id, i));
    }
}
pub fn action_size(st: &State, sh: &Shared, id: u32) -> (f32, f32) {
    let Some(n) = st.note(id) else { return (W, 80.) };
    let body = if n.body.is_empty() { 0. } else { sh.measure(&n.body, 12.5, 400, Some(WORDS)).1.ceil().min(136.) + 2. };
    (W, TOP + body + 20. + 36. * n.actions.len() as f32)
}
pub fn action_card(ui: &mut Ui, id: u32) {
    let (st, c, a) = (ui.st, ui.c, ui.p.area());
    let Some(n) = st.note(id) else { return };
    ui.sender(n, rect(16., 16., 34., 34.));
    ui.text(&n.app, rect(X, 12., WORDS - 36., 17.), 11.5, 400, c.faint);
    ui.headline(if n.title.is_empty() { &n.app } else { &n.title }, n.source.as_deref(), rect(X, 30., WORDS, 20.), 13.5);
    ui.icon_button(rect(a.w - 40., 8., 30., 30.), g::CLOSE, tr("Dismiss"), Act::NoteDismiss(id));
    let h = 36. * n.actions.len() as f32;
    ui.p.text(&n.body, rect(X, TOP, WORDS, (a.h - h - TOP - 20.).max(0.)), TextStyle { size: 12.5, weight: 400, align: Align::Left, color: c.dim, wrap: true });
    action_rows(ui, n, &mut rect(6., a.h - h - 12., a.w - 12., h));
}
