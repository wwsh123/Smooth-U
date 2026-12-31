//! Normal topmost windows, not a secure desktop. No keyboard hooks, cursor
//! confinement, input injection, screenshots, or changes to the taskbar.
use super::{
    card::{self, Card, Frame, Mode},
    Command,
};
use crate::win::{self, Ev};
use smooth_compose::Gfx;
use smooth_platform::util::{self, Monitor};
use std::cell::RefCell;
use std::collections::HashMap;
use windows::core::{w, Result, HSTRING};
use windows::Win32::Foundation::*;
use windows::Win32::Graphics::Gdi::*;
use windows::Win32::System::LibraryLoader::GetModuleHandleW;
use windows::Win32::UI::Controls::{EM_SETLIMITTEXT, EM_SETREADONLY};
use windows::Win32::UI::Input::KeyboardAndMouse::SetFocus;
use windows::Win32::UI::WindowsAndMessaging::*;

struct Surface {
    x: i32,
    y: i32,
    frame: Frame,
}
thread_local! {static SURFACES:RefCell<HashMap<isize,Surface>>=RefCell::new(HashMap::new());}
unsafe extern "system" fn proc(h: HWND, msg: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    let key = h.0 as isize;
    match msg {
        WM_ERASEBKGND => return LRESULT(1),
        WM_PAINT => {
            let mut ps = PAINTSTRUCT::default();
            let dc = BeginPaint(h, &mut ps);
            SetDCBrushColor(dc, COLORREF(0x211c0b));
            FillRect(dc, &ps.rcPaint, HBRUSH(GetStockObject(DC_BRUSH).0));
            SURFACES.with_borrow(|map| {
                if let Some(s) = map.get(&key) {
                    let f = &s.frame;
                    let info = BITMAPINFO {
                        bmiHeader: BITMAPINFOHEADER {
                            biSize: size_of::<BITMAPINFOHEADER>() as u32,
                            biWidth: f.w,
                            biHeight: -f.h,
                            biPlanes: 1,
                            biBitCount: 32,
                            biCompression: BI_RGB.0,
                            ..Default::default()
                        },
                        ..Default::default()
                    };
                    StretchDIBits(dc, s.x, s.y, f.w, f.h, 0, 0, f.w, f.h, Some(f.pixels.as_ptr().cast()), &info, DIB_RGB_COLORS, SRCCOPY);
                }
            });
            let _ = EndPaint(h, &ps);
        }
        WM_CTLCOLOREDIT | WM_CTLCOLORSTATIC => {
            let dc = HDC(w.0 as _);
            SetTextColor(dc, COLORREF(0xf5f7ec));
            SetBkColor(dc, COLORREF(0x2a230a));
            SetDCBrushColor(dc, COLORREF(0x2a230a));
            return LRESULT(GetStockObject(DC_BRUSH).0 as isize);
        }
        WM_LBUTTONUP => {
            let hit = SURFACES.with_borrow(|map| {
                let s = map.get(&key)?;
                let x = (l.0 as i16 as i32 - s.x) as f32 / s.frame.scale;
                let y = ((l.0 >> 16) as i16 as i32 - s.y) as f32 / s.frame.scale;
                s.frame.buttons.iter().find(|(r, _)| r.contains(x, y)).map(|(_, c)| *c)
            });
            if let Some(act) = hit {
                win::push(Ev::Oclock(act))
            }
        }
        WM_CLOSE => win::push(Ev::Oclock(Command::Close)),
        WM_NCDESTROY => {
            SURFACES.with_borrow_mut(|map| map.remove(&key));
            return DefWindowProcW(h, msg, w, l);
        }
        _ => return DefWindowProcW(h, msg, w, l),
    }
    LRESULT(0)
}

struct Pane {
    h: HWND,
    edit: Option<HWND>,
    font: HFONT,
    mode: Mode,
    scale: f32,
    x: i32,
    y: i32,
    readonly: bool,
}
impl Drop for Pane {
    fn drop(&mut self) {
        unsafe {
            let _ = DestroyWindow(self.h);
            if !self.font.is_invalid() {
                let _ = DeleteObject(self.font.into());
            }
        }
    }
}
impl Pane {
    fn new(m: &Monitor, mode: Mode, text: &str) -> Result<Self> {
        unsafe {
            let instance = HINSTANCE(GetModuleHandleW(None)?.0);
            let name = w!("SmoothU.Oclock");
            let class = WNDCLASSW { lpfnWndProc: Some(proc), hInstance: instance, hCursor: LoadCursorW(None, IDC_ARROW)?, lpszClassName: name, ..Default::default() };
            RegisterClassW(&class);
            let (w, h) = mode.size();
            let scale = m.scale.min((m.w as f32 - 20.) / w).min((m.h as f32 - 20.) / h).max(0.25);
            let px = |v: f32| (scale * v).round() as i32;
            let (width, height) = if matches!(mode, Mode::Rest | Mode::Side) { (m.w, m.h) } else { (px(w), px(h)) };
            let (mut left, mut top) = (m.x + (m.w - width) / 2, m.y + (m.h - height) / 2);
            let mut style = WS_EX_TOPMOST | WS_EX_TOOLWINDOW;
            if mode == Mode::Warn {
                style |= WS_EX_NOACTIVATE;
                left = (m.x + m.w - width - px(26.)).max(m.x);
                top = (m.y + m.h - height - px(86.)).max(m.y);
            }
            let handle = CreateWindowExW(style, name, w!("Smooth U · oclock"), WS_POPUP | WS_CLIPCHILDREN, left, top, width, height, None, None, Some(instance), None)?;
            let (x, y) = ((width - px(w)) / 2, (height - px(h)) / 2);
            let mut pane = Self { h: handle, edit: None, font: HFONT::default(), mode, scale, x, y, readonly: false };
            if matches!(mode, Mode::Warn | Mode::Journal) {
                let region = CreateRoundRectRgn(0, 0, width + 1, height + 1, px(36.), px(36.));
                if SetWindowRgn(handle, Some(region), false) == 0 {
                    let _ = DeleteObject(region.into());
                }
            }
            if mode.edit() {
                let r = card::field();
                let style = WS_CHILD | WS_VISIBLE | WS_VSCROLL | WS_TABSTOP | WINDOW_STYLE((ES_MULTILINE | ES_WANTRETURN | ES_AUTOVSCROLL) as u32);
                let edit = CreateWindowExW(WINDOW_EX_STYLE(0), w!("EDIT"), &HSTRING::from(text), style, x + px(r.x), y + px(r.y), px(r.w), px(r.h), Some(handle), None, Some(instance), None)?;
                pane.edit = Some(edit);
                pane.font = CreateFontW(-px(16.), 0, 0, 0, 400, 0, 0, 0, DEFAULT_CHARSET, OUT_DEFAULT_PRECIS, CLIP_DEFAULT_PRECIS, CLEARTYPE_QUALITY, 0, w!("Microsoft YaHei UI"));
                SendMessageW(edit, WM_SETFONT, Some(WPARAM(pane.font.0 as usize)), Some(LPARAM(1)));
                SendMessageW(edit, EM_SETLIMITTEXT, Some(WPARAM(16384)), None);
            }
            Ok(pane)
        }
    }
    fn paint(&mut self, gfx: &Gfx, card: &Card, readonly: bool) -> Result<()> {
        let frame = card.paint(gfx, self.mode, self.scale)?;
        let area = RECT { left: self.x, top: self.y, right: self.x + frame.w, bottom: self.y + frame.h };
        SURFACES.with_borrow_mut(|map| map.insert(self.h.0 as isize, Surface { x: self.x, y: self.y, frame }));
        unsafe {
            if readonly != self.readonly {
                if let Some(h) = self.edit {
                    SendMessageW(h, EM_SETREADONLY, Some(WPARAM(readonly as usize)), None);
                }
                self.readonly = readonly;
            }
            let _ = InvalidateRect(Some(self.h), Some(&area), false);
        }
        Ok(())
    }
    fn text(&self) -> Option<String> {
        let edit = self.edit?;
        unsafe {
            let mut text = vec![0; GetWindowTextLengthW(edit) as usize + 1];
            let n = GetWindowTextW(edit, &mut text);
            Some(String::from_utf16_lossy(&text[..n as usize]))
        }
    }
}

#[derive(Default)]
pub struct Windows {
    panes: Vec<Pane>,
    screens: Vec<Monitor>,
}
impl Windows {
    pub fn close(&mut self) {
        self.panes.clear();
        self.screens.clear();
    }
    pub fn text(&self) -> Option<String> {
        self.panes.iter().find_map(Pane::text)
    }
    pub fn clear_text(&self) {
        if let Some(edit) = self.panes.iter().find_map(|p| p.edit) {
            unsafe {
                let _ = SetWindowTextW(edit, w!(""));
            }
        }
    }
    pub fn mode(&self) -> Option<Mode> {
        self.panes.first().map(|p| p.mode)
    }
    pub fn show(&mut self, gfx: &Gfx, mode: Mode, card: &Card, text: &str, readonly: bool) -> Result<()> {
        let screens = util::monitors();
        let rebuild = self.mode() != Some(mode) || self.screens != screens;
        if rebuild {
            self.close();
            let (x, y) = util::cursor();
            let target = util::monitor_at(x, y);
            let Some(main) = screens.iter().find(|s| s.id == target).or(screens.first()) else { return Ok(()) };
            self.panes.push(Pane::new(main, mode, text)?);
            if mode == Mode::Rest {
                for other in screens.iter().filter(|s| s.id != main.id) {
                    self.panes.push(Pane::new(other, Mode::Side, "")?);
                }
            }
            self.screens = screens;
        }
        for pane in &mut self.panes {
            pane.paint(gfx, card, readonly)?;
        }
        if rebuild {
            unsafe {
                for p in self.panes.iter().rev() {
                    SetWindowPos(p.h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_SHOWWINDOW)?;
                }
                let main = &self.panes[0];
                if let Some(edit) = main.edit {
                    let _ = SetForegroundWindow(main.h);
                    let _ = SetFocus(Some(edit));
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn hidden_native_editor_round_trip() {
        let m = Monitor { id: 1, name: String::new(), x: -1920, y: 0, w: 1920, h: 1080, scale: 1.5, primary: true };
        let pane = Pane::new(&m, Mode::Rest, "心得\r\n下一步").unwrap();
        assert!(!unsafe { IsWindowVisible(pane.h).as_bool() });
        assert_eq!(pane.text().unwrap(), "心得\r\n下一步");
        let side = Pane::new(&m, Mode::Side, "").unwrap();
        assert_eq!(side.text(), None);
        assert!(!unsafe { IsWindowVisible(side.h).as_bool() });
    }
}
