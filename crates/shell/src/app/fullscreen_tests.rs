use super::*;
use windows::core::{w, HSTRING};
use windows::Win32::Foundation::{COLORREF, POINT};
use windows::Win32::UI::Input::KeyboardAndMouse::VK_ESCAPE;

#[test]
fn no_focus_steal() {
    let a = StartOrigin { window: 5, pid: 1, input: 7, may_retry: true };
    assert!(a.can_return(7));
    assert!(a.can_return(0));
    assert!(!a.can_return(9));
}

// A separate process is essential: the fullscreen detector ignores our own
// windows. The real launcher test is separately opt-in. No global keystrokes.
struct RestoreFocus(isize, u32);

impl Drop for RestoreFocus {
    fn drop(&mut self) {
        if self.1 != 0 && wins::pid(util::hwnd(self.0)) == self.1 {
            wins::front(self.0);
            std::thread::sleep(Duration::from_millis(60));
            println!("previous foreground restored: {}", wins::foreground() == self.0);
        }
    }
}

#[test]
#[ignore = "interactive Windows desktop, run alone with an empty SMOOTH_HOME"]
fn borderless_start() -> Result<()> {
    use windows::Win32::UI::HiDpi::*;
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    }
    if std::env::var_os("SMOOTH_GAME_FIXTURE").is_some() {
        let name = HSTRING::from(format!("Smooth borderless test {}", std::process::id()));
        let m = util::monitors().remove(0);
        unsafe {
            let h = CreateWindowExW(WS_EX_TOOLWINDOW | WS_EX_LAYERED, w!("STATIC"), &name, WS_POPUP, m.x, m.y, m.w, m.h, None, None, None, None)?;
            SetLayeredWindowAttributes(h, COLORREF(0), 1, LWA_ALPHA)?;
            let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
            let start = Instant::now();
            while start.elapsed() < Duration::from_secs(6) && IsWindow(Some(h)).as_bool() {
                let mut m = MSG::default();
                while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&m);
                }
                std::thread::sleep(Duration::from_millis(2));
            }
        }
        return Ok(());
    }
    assert!(std::env::var_os("SMOOTH_HOME").is_some() && !util::data_dir().exists());
    let original = wins::foreground();
    let restore = RestoreFocus(original, wins::pid(util::hwnd(original)));
    unsafe {
        RoInitialize(RO_INIT_SINGLETHREADED)?;
    }
    let _queue =
        unsafe { CreateDispatcherQueueController(DispatcherQueueOptions { dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA })? };
    unsafe {
        windows::Win32::System::Ole::OleInitialize(None)?;
    }
    let mut app = App::new(Run { logon: true, hands_off: true, screens: 1 })?;
    assert_eq!(app.st.cfg.look.glass, Glass::Live);
    assert!(app.waiting(Tick::LiveBackdrop) && !app.screens[0].host_blur);
    app.settle();
    app.cancel(Tick::LiveBackdrop);
    app.restore_backdrop();
    assert!(app.screens[0].host_blur && app.waiting(Tick::LiveBackdrop));
    app.cancel(Tick::LiveBackdrop);
    app.restore_backdrop();
    assert!(!app.waiting(Tick::LiveBackdrop));
    println!("logon fallback transitioned to a live DWM source and stopped retrying");
    let screen = &app.screens[0];
    let (show, input, m) = (screen.show, screen.input, screen.m.clone());
    let (x, y, w, height) = screen.input_bounds;
    win::place(show, m.x, m.y, m.w / 2, m.h);
    win::place(input, m.x, m.y, 8, 8);
    app.event(Ev::Resumed);
    assert!(app.waiting(Tick::Display) && app.waiting(Tick::LiveBackdrop));
    app.tick(Tick::Display);
    assert_eq!(app.screens[0].show, show);
    assert!(!win::restore_bounds(show, (m.x, m.y, m.w, m.h)));
    assert!(!win::restore_bounds(input, (m.x + x, m.y + y, w, height)));
    println!("restored display and hit region on unchanged monitor after simulated resume");
    app.st.cfg.general.replace_taskbar = false;
    // Drive the handler directly without installing global keyboard hooks.
    app.st.cfg.general.win_key = false;
    app.st.cfg.general.alt_tab = false;
    app.st.cfg.general.media_keys = false;
    app.st.cfg.general.clips_key = false;
    app.st.cfg.games.step_aside = true;
    let mut child =
        std::process::Command::new(std::env::current_exe().unwrap()).env("SMOOTH_GAME_FIXTURE", "1").args(["--exact", "app::fullscreen_tests::borderless_start", "--ignored"]).spawn().unwrap();
    let name = HSTRING::from(format!("Smooth borderless test {}", child.id()));
    let start = Instant::now();
    let h = loop {
        if let Ok(h) = unsafe { FindWindowW(w!("STATIC"), &name) } {
            if wins::pid(h) == child.id() && wins::fullscreen(util::id(h)).is_some() {
                break util::id(h);
            }
        }
        assert!(start.elapsed() < Duration::from_secs(3), "borderless window not detected");
        std::thread::sleep(Duration::from_millis(10));
    };
    let input = app.screens[0].input;
    let pt = POINT { x: app.screens[0].m.x + 15, y: app.screens[0].m.y + 15 };
    wins::front(h);
    std::thread::sleep(Duration::from_millis(60));
    app.st.cfg.games.exes.push(std::env::current_exe().unwrap().file_name().unwrap().to_string_lossy().into_owned());
    for mode in ["outside click", "escape", "win"] {
        assert_eq!(wins::foreground(), h, "fixture must have focus");
        app.windows();
        app.look_around();
        assert!(app.game && !keys::WIN_ONLY.load(Relaxed));
        assert!(!unsafe { IsWindowVisible(util::hwnd(input)).as_bool() });
        app.run.hands_off = false;
        app.key(keys::Key::Win);
        app.settle();
        app.check_start_focus();
        assert!(app.panel() == Some(&What::Start));
        assert!(unsafe { IsWindowVisible(util::hwnd(input)).as_bool() });
        assert_eq!(wins::foreground(), input, "Start needs keyboard focus");
        assert_eq!(unsafe { util::id(WindowFromPoint(pt)) }, input);
        match mode {
            "outside click" => {
                app.event(Ev::Press(input, win::Button::Left, pt.x, pt.y));
                assert!(app.panel().is_some());
                app.event(Ev::Release(input, win::Button::Left, pt.x, pt.y));
            }
            "escape" => app.event(Ev::Key(VK_ESCAPE.0)),
            _ => app.key(keys::Key::Win),
        }
        app.run.hands_off = true;
        app.settle();
        assert!(app.panel().is_none() && app.start_origin.is_none() && !app.screens[0].dismiss_outside);
        std::thread::sleep(Duration::from_millis(45));
        assert_eq!(wins::foreground(), h, "focus after {mode}");
        assert_ne!(unsafe { util::id(WindowFromPoint(pt)) }, input);
        assert!(!unsafe { IsIconic(util::hwnd(h)).as_bool() });
        println!("{mode}: returned to borderless fixture without minimizing");
    }
    let native = (std::env::var("SMOOTH_NATIVE_START_TEST").as_deref() == Ok("1")).then(|| test_native_start(&mut app, h, input));
    wins::close(h);
    assert!(child.wait().unwrap().success());
    drop(restore);
    native.transpose()?;
    Ok(())
}

fn test_native_start(app: &mut App, game: isize, input: isize) -> Result<()> {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    // Deliberately bypass keyboard handling, as if the game took the hook.
    // No new global hook is installed by the fixture.
    app.run.hands_off = false;
    app.st.cfg.general.win_key = true;
    assert!(!app.game && wins::foreground() == game);
    app.message(Msg::Windows(wins::Change::Foreground));
    let bar = taskbar::explorer_bars()[0];
    unsafe {
        PostMessageW(Some(bar), WM_SYSCOMMAND, WPARAM(SC_TASKLIST as usize), LPARAM(0))?;
    }
    let start = Instant::now();
    let mut seen = false;
    let mut last = game;
    let mut took = None;
    let mut observed_event = false;
    while start.elapsed() < Duration::from_millis(1600) {
        let mut m = MSG::default();
        unsafe {
            while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                DispatchMessageW(&m);
            }
        }
        // Only feed the actual foreground notifications to the production
        // handlers. Do not infer a foreground change by polling the HWND.
        while let Some(e) = win::next() {
            if matches!(e, Ev::Shell(4 | 0x8004, _) | Ev::Active(_, _)) {
                app.event(e);
            }
        }
        while let Ok(m) = app.rx.try_recv() {
            if matches!(m, Msg::Windows(wins::Change::Foreground)) {
                observed_event = true;
                app.message(m);
            }
        }
        let front = wins::foreground();
        if front != last {
            last = front;
            let mut class = [0u16; 128];
            let n = unsafe { GetClassNameW(util::hwnd(front), &mut class) };
            let exe = util::process_path(wins::pid(util::hwnd(front))).map(|p| util::file_stem(&p));
            println!("exe={exe:?} class={} visible={}", String::from_utf16_lossy(&class[..n as usize]), wins::launcher_visible(front));
            println!("{:?} host={} ours={} game={} transitional={}", start.elapsed(), wins::start_host(front), front == input, front == game, wins::shell_transition(front));
        }
        if !seen && wins::start_host(front) && wins::launcher_visible(front) {
            seen = true;
            println!("{:?} native Start confirmed", start.elapsed());
        }
        let now = Instant::now();
        for tick in [Tick::NativeStart, Tick::StartFocus] {
            if app.timers.iter().any(|(t, at)| *t == tick && *at <= now) {
                app.cancel(tick);
                app.tick(tick);
            }
        }
        app.settle();
        if front == input && app.panel() == Some(&What::Start) {
            if took.get_or_insert_with(Instant::now).elapsed() >= Duration::from_millis(220) {
                break;
            }
        } else {
            took = None;
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    let front = wins::foreground();
    if wins::start_host(front) && wins::launcher_visible(front) {
        let _ = wins::dismiss_launcher(front);
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(observed_event && seen && took.is_some() && front == input, "native Start was not replaced");
    assert_eq!(app.before, game);
    app.key(keys::Key::Win);
    app.run.hands_off = true;
    app.settle();
    std::thread::sleep(Duration::from_millis(80));
    assert_eq!(wins::foreground(), game);
    assert!(app.panel().is_none() && app.start_origin.is_none() && !app.screens[0].dismiss_outside);
    println!("native Start replaced and keyboard returned to the fixture");
    Ok(())
}

#[test]
#[ignore = "requires an isolated SMOOTH_HOME and interactive Windows desktop"]
fn glass_mode_cycles() -> Result<()> {
    assert!(std::env::var_os("SMOOTH_HOME").is_some() && !util::data_dir().exists());
    unsafe {
        RoInitialize(RO_INIT_SINGLETHREADED)?;
    }
    let _queue =
        unsafe { CreateDispatcherQueueController(DispatcherQueueOptions { dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA })? };
    unsafe {
        windows::Win32::System::Ole::OleInitialize(None)?;
    }
    let mut app = App::new(Run { logon: true, hands_off: true, screens: 1 })?;

    app.restore_backdrop();
    app.restore_backdrop();
    let mut live_samples = Vec::new();
    for step in 0..=20 {
        let mut captured = false;
        let mode = if step % 2 == 0 { Glass::Live } else { Glass::Liquid };
        app.set(|c| c.look.glass = mode);
        app.shown.panel = Some(Panel { what: What::Settings(Page::Look), monitor: app.screens[0].m.id, from: rect(0., 0., 0., 0.) });
        app.restyle();
        let start = Instant::now();
        while start.elapsed()
            < Duration::from_millis(if mode == Glass::Live {
                1200
            } else if captured {
                750
            } else {
                4000
            })
        {
            unsafe {
                let mut m = MSG::default();
                while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&m);
                }
            }
            app.link.awake();
            while let Ok(m) = app.rx.try_recv() {
                if let Msg::GlassFrame(frames) = &m {
                    captured |= frames.iter().any(|f| f.epoch == jobs::glass_epoch() && !f.p.bgra.is_empty());
                }
                app.message(m);
            }
            if app.waiting(Tick::ReleaseGlass) && start.elapsed() >= Duration::from_millis(900) {
                app.cancel(Tick::ReleaseGlass);
                app.tick(Tick::ReleaseGlass);
            }
            app.settle();
            std::thread::sleep(Duration::from_millis(8));
        }
        if mode == Glass::Live {
            assert!(jobs::capture_released());
            assert!(app.walls.values().all(|w| w.w < app.screens[0].m.w as u32));
        } else {
            assert!(captured, "no fresh frame in cycle {step}");
            assert!(!app.walls.is_empty());
        }
        unsafe extern "system" {
            fn K32GetProcessMemoryInfo(h: isize, data: *mut usize, len: u32) -> i32;
        }
        // PROCESS_MEMORY_COUNTERS_EX2 on 64-bit Windows. The two initial DWORDs
        // occupy one word, followed by eleven SIZE_T counters.
        let mut data = [0usize; 12];
        unsafe {
            assert_ne!(K32GetProcessMemoryInfo(-1, data.as_mut_ptr(), size_of_val(&data) as u32), 0);
        }
        if mode == Glass::Live {
            live_samples.push(data[10] / 1024);
        }
        println!("{mode:?} private={} ws={} private_ws={}", data[9] / 1024, data[2] / 1024, data[10] / 1024);
    }
    app.leave();
    // Ignore startup and compare three samples at either end, allowing for heap noise.
    let sum = |v: &[usize]| v.iter().sum::<usize>();
    assert!(sum(&live_samples[8..]) <= sum(&live_samples[1..4]) + 3 * 8192, "{live_samples:?}");
    Ok(())
}

#[test]
#[ignore = "isolated shell with synthetic icons and a temporary profile"]
fn interaction_regression() -> Result<()> {
    assert!(std::env::var_os("SMOOTH_HOME").is_some() && !util::data_dir().exists());
    unsafe {
        RoInitialize(RO_INIT_SINGLETHREADED)?;
    }
    let _queue =
        unsafe { CreateDispatcherQueueController(DispatcherQueueOptions { dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA })? };
    unsafe {
        windows::Win32::System::Ole::OleInitialize(None)?;
    }
    let mut app = App::new(Run { logon: true, hands_off: true, screens: 1 })?;

    let old = (app.screens[0].side, app.st.cfg.status.seconds, app.st.cfg.compact.time);
    app.screens[0].side = Side::Compact;
    app.st.cfg.status.seconds = true;
    app.st.cfg.compact.time = true;
    app.demand();
    assert!(app.waiting(Tick::Clock));
    app.st.cfg.compact.time = false;
    app.demand();
    assert!(!app.waiting(Tick::Clock));
    (app.screens[0].side, app.st.cfg.status.seconds, app.st.cfg.compact.time) = old;
    // A player without its own thumbnail must keep a resolved local cover across progress ticks.
    let mut track = crate::state::tests::track("cloudmusic.exe", true);
    app.track(Some(track.clone()));
    let key = app.art.clone().expect("artwork lookup independent of lyrics");
    let art = std::sync::Arc::new(os::image::Pixels { w: 1, h: 1, bgra: vec![255; 4] });
    app.message(Msg::Artwork((key.clone(), art.clone())));
    track.position += 1.;
    app.track(Some(track.clone()));
    assert!(std::sync::Arc::ptr_eq(&app.st.cover.as_ref().unwrap().0, &art));
    track.title.push('2');
    app.track(Some(track));
    app.message(Msg::Artwork((key, art)));
    assert!(app.st.cover.is_none());
    app.track(None);
    let monitor = app.screens[0].m.id;
    let panel = |what| Some(Panel { what, monitor, from: rect(0., 0., 0., 0.) });
    use smooth_core::start::{Folder, Pin, StartPins};
    app.st.cfg.bar.start_pins = Some(StartPins(vec![Pin::Folder(Folder { id: 1, name: "Folder".into(), apps: vec!["a".into(), "b".into()] })]));
    app.st.cfg.bar.lock_apps = true;
    app.st.cfg.bar.hide = Hide::Never;
    app.shown.panel = panel(What::Start);
    app.dirty = topic::ALL;
    app.settle();
    app.act(Act::EditFolder(1), app.keyboard());
    for c in "常用工具".chars() {
        app.typed(c);
    }
    app.submit(Field::FolderName);
    assert_eq!(app.st.cfg.bar.start_pins.as_ref().unwrap().folder(1).unwrap().name, "常用工具");
    let apps = app.screens[0].island(Island::Apps).unwrap();
    app.shown.panel = panel(What::Quick(Quick::Main));
    let icons = ["a", "b", "c"].map(|key| {
        let mut i = tray::Icon::default();
        i.pin_key = key.into();
        i.image = Some(os::image::Pixels { w: 1, h: 1, bgra: vec![255; 4] }.into());
        i
    });
    app.tray(tray::Event::Icons(icons.into()));
    app.dirty = topic::ALL;
    app.settle();
    let screen = &app.screens[0];
    assert_eq!(screen.island(Island::Apps).unwrap().x, apps.x);
    let slot = app.front().unwrap().1;
    let spots: Vec<_> = screen
        .surface(slot)
        .unwrap()
        .page
        .order()
        .into_iter()
        .filter_map(|place| {
            let (s, r) = screen.spot(slot, place)?;
            matches!(s.act, Act::Tray(_)).then_some((place, r, s.drag.clone()))
        })
        .collect();
    assert_eq!(spots.len(), 3);
    let h = screen.input;
    let x = screen.m.x + ((spots[2].1.cx() + 6.) * screen.scale).round() as i32;
    let y = screen.m.y + (spots[2].1.cy() * screen.scale).round() as i32;
    // Neither setting may lose the built-in tip when the application has no native popup.
    for enabled in [false, true] {
        app.set(|c| c.bar.tray_preview = enabled);
        app.hover = Some((h, slot, Some(spots[0].0)));
        app.pointer = Some((h, spots[0].1.cx(), spots[0].1.cy()));
        app.show_tip();
        assert!(matches!(app.shown.tip.as_ref().map(|p| &p.what), Some(What::Tip(t)) if !t.is_empty()));
        assert!(app.tray_hover.is_none());
        app.shown.tip = None;
    }
    app.grab = crate::input::Grab::Press {
        win: h,
        slot,
        place: spots[0].0,
        label: String::new(),
        window: None,
        shift: false,
        pin: None,
        button: win::Button::Left,
        x: spots[0].1.cx(),
        y: spots[0].1.cy(),
        drag: spots[0].2.clone(),
        take: None,
    };
    app.input(Ev::Move(h, x, y));
    assert!(app.st.tray_drag.is_some());
    app.show_tip();
    assert!(app.shown.tip.is_none() && app.tray_hover.is_none());
    app.input(Ev::Release(h, win::Button::Left, x, y));
    assert_eq!(app.st.cfg.bar.tray_order, ["b", "c", "a"]);
    assert!(!app.waiting(Tick::Tip));
    app.open(What::Home, Some(monitor), None);
    let day = smooth_core::date::Date::new(2026, 2, 17);
    app.act(Act::Day(day), app.keyboard());
    app.act(Act::Open(What::Calendar), app.keyboard());
    assert_eq!(app.st.day, day);
    app.act(Act::Open(What::Home), app.keyboard());
    assert_eq!(app.st.day, day);
    let actions = smooth_core::toast::actions(
        r#"<toast><visual></visual><audio silent="true"/><actions><input type="text" id="text"/><action content="Reply" arguments="reply" hint-inputId="text"/><action content="Open" arguments="open"/><action content="Dismiss" activationType="system" arguments="dismiss"/></actions></toast>"#,
    );
    let n = notify::Note {
        id: 9123,
        app: "Test".into(),
        aumid: "example".into(),
        title: "Prompt".into(),
        body: "Question".into(),
        at: 0,
        face: None,
        click: None,
        source: None,
        tray: None,
        asks: false,
        actions,
    };
    app.st.notes.push(n.clone());
    app.st.toast = Some(Toast { note: n, source: None, until: None, to: To::Sender });
    app.act(Act::NoteOptions(9123), app.keyboard());
    app.settle();
    assert_eq!(app.panel(), Some(&What::Notification(9123)));
    let slot = app.front().unwrap().1;
    let screen = &app.screens[0];
    let spots: Vec<_> = screen.surface(slot).unwrap().page.order().into_iter().filter_map(|place| screen.spot(slot, place).map(|(s, _)| s.act.clone())).collect();
    assert_eq!(spots.iter().filter(|a| matches!(a, Act::NoteAction(9123, _))).count(), 3);
    assert!(spots.iter().any(|a| matches!(a, Act::Field(Field::Reply(9123, 0)))));
    app.act(Act::Field(Field::Reply(9123, 0)), app.keyboard());
    app.typed('中');
    assert_eq!(app.st.draft(Field::Reply(9123, 0)), "中");
    // Simulate the sender removing its request. No Windows notifications are touched.
    app.notes(notify::Event::All(vec![], Default::default()));
    assert_eq!(app.panel(), None);
    // Reproduce HSHELL_FLASH during *both* phases, including a queued
    // minimize flash received before the second click. Only test HWNDs.
    unsafe {
        let make = || -> Result<wins::Win> {
            let h = CreateWindowExW(WS_EX_APPWINDOW, w!("STATIC"), w!("Desktop alert regression"), WS_OVERLAPPEDWINDOW, -30000, -30000, 140, 100, None, None, None, None)?;
            let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
            Ok(wins::Win { hwnd: h.0 as isize, pid: wins::pid(h), title: String::new(), aumid: String::new(), exe: String::new(), monitor, minimized: false })
        };
        let windows = [make()?, make()?];
        let other = make()?;
        app.st.cfg.alerts.repeat_hop = true;
        app.st.owner.insert(other.hwnd, "untouched".into());
        app.st.tasks.push(smooth_core::tasks::Task { id: "untouched".into(), windows: vec![other.hwnd], pinned: false });
        for minimized in [true, false] {
            app.desktop.toggle(&windows);
            for _ in 0..15 {
                let mut m = MSG::default();
                while PeekMessageW(&mut m, None, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&m);
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            for w in &windows {
                assert_eq!(wins::minimized(w.hwnd), minimized);
                app.shell(0x8006, w.hwnd);
                assert!(!app.st.attention.contains(&w.hwnd));
            }
            app.shell(0x8006, other.hwnd);
            assert!(app.st.attention.contains(&other.hwnd));
            assert!(app.waiting(Tick::AlertHop));
            app.st.acknowledge("untouched", None);
            app.cancel(Tick::AlertHop);
            app.alert_hop();
            assert!(!app.waiting(Tick::AlertHop));
        }
        for w in windows.iter().chain([&other]) {
            DestroyWindow(util::hwnd(w.hwnd))?;
        }
    }
    app.leave();
    Ok(())
}
