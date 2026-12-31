use super::*;
use smooth_motion::{Motion, Speed, Style};
use windows::System::DispatcherQueueController;

const SMALL: (f32, f32) = (180.0, 48.0);
const WIDE: (f32, f32) = (330.0, 48.0);
const PANEL: (f32, f32) = (520.0, 815.0);
const LONG: u64 = 3000;

fn stage() -> (DispatcherQueueController, Rc<Gfx>) {
    use windows::Win32::System::WinRT::*;
    let options = DispatcherQueueOptions { dwSize: size_of::<DispatcherQueueOptions>() as u32, threadType: DQTYPE_THREAD_CURRENT, apartmentType: DQTAT_COM_STA };
    let queue = unsafe { CreateDispatcherQueueController(options) }.unwrap();
    (queue, Gfx::new().unwrap())
}
fn motions() -> impl Iterator<Item = Motion> {
    [Style::Springy, Style::Calm].into_iter().flat_map(|style| [Speed::Relaxed, Speed::Normal, Speed::Snappy].map(|speed| Motion { style, speed, reduced: false }))
}
fn sized((w, h): (f32, f32)) -> Shape {
    Shape { rect: rect(960.0 - w / 2.0, 1070.0 - h, w, h), radius: (h / 2.0).min(28.0) }
}
fn island(gfx: &Rc<Gfx>, size: (f32, f32)) -> Glass {
    let g = Glass::new(gfx, (1920.0, 1080.0)).unwrap();
    g.unit.set(1.0);
    g.set_anchor(0.5, 1.0).unwrap();
    g.move_to(sized(size), None).unwrap();
    g
}
fn over_time<T>(from: Instant, f: impl Fn(Instant) -> T) -> Vec<T> {
    (0..LONG).map(|ms| f(from + Duration::from_millis(ms))).collect()
}

#[test]
fn an_island_that_stays_one_only_glides() {
    let (_queue, gfx) = stage();
    for m in motions() {
        let g = island(&gfx, SMALL);
        for (from, to) in [(SMALL, WIDE), (WIDE, SMALL)] {
            g.move_to(sized(from), None).unwrap();
            g.glide_to(sized(to), m.glide()).unwrap();
            let start = Instant::now();
            let widths = over_time(start, |t| g.shape(t).rect.w);
            let (low, high) = (from.0.min(to.0), from.0.max(to.0));
            assert!(widths.iter().all(|w| (low - 0.01..=high + 0.01).contains(w)), "{m:?}");
            assert!(widths.windows(2).all(|w| (w[1] - w[0]) * (to.0 - from.0) >= -0.01), "{m:?}");
            assert_eq!(*widths.last().unwrap(), to.0);
            assert!(over_time(start, |t| (g.flex.borrow().value(t), g.thick.borrow().value(t))).iter().all(|v| *v == (0.0, 1.0)));
            assert!(over_time(start, |t| g.shape(t).radius).iter().all(|r| *r == sized(to).radius));
        }
    }
}
#[test]
fn neighbours_keep_their_distance_even_when_interrupted() {
    let (_queue, gfx) = stage();
    const GAP: f32 = 8.0;
    let beside = |size: (f32, f32)| {
        let s = sized(size);
        Shape { rect: rect(s.rect.right() + GAP, s.rect.y, SMALL.0, s.rect.h), radius: s.radius }
    };
    for m in motions() {
        let (a, b) = (island(&gfx, SMALL), island(&gfx, SMALL));
        b.move_to(beside(SMALL), None).unwrap();
        let mut now = Instant::now();
        for size in [WIDE, SMALL, (200.0, 48.0)] {
            a.glide_from(now, sized(size), m.glide()).unwrap();
            b.glide_from(now, beside(size), m.glide()).unwrap();
            let gaps = over_time(now, |t| b.shape(t).rect.x - a.shape(t).rect.right());
            assert!(gaps.iter().all(|g| (g - GAP).abs() < 0.01), "{m:?}");
            now += Duration::from_millis(40);
        }
    }
}
#[test]
fn a_panel_stretches_and_swings_back_once() {
    let (_queue, gfx) = stage();
    for m in motions() {
        let g = island(&gfx, SMALL);
        g.move_to(sized(PANEL), m.panel()).unwrap();
        let start = Instant::now();
        let flex = over_time(start, |t| g.flex.borrow().value(t));
        let first = flex.iter().copied().fold(0.0, f32::min);
        let second = flex.iter().copied().fold(0.0, f32::max);
        let (pixels, share) = (-first * PANEL.1, second / -first);
        assert!((FLEX.0 * 0.8..=FLEX.0 + 0.5).contains(&pixels), "{m:?}: {pixels}");
        assert!(share < if m.style == Style::Calm { 0.06 } else { 0.1 }, "{m:?}: {share}");
        let tallest = over_time(start, |t| g.shape(t).rect.h).into_iter().fold(0.0, f32::max);
        let over = (tallest - PANEL.1) / PANEL.1;
        println!("{m:?}: stretch {pixels:.1} px, back {:.1} px ({share:.3}), size over by {over:.4}", second * PANEL.1);
        assert!(over < if m.style == Style::Calm { 0.01 } else { 0.03 }, "{over}");
    }
}
#[test]
fn it_stretches_the_way_it_grows() {
    let tall = stretch([0.0, 700.0], (520.0, 815.0), 1.0);
    let wide = stretch([300.0, 0.0], (520.0, 48.0), 1.0);
    assert!(tall < 0.0 && wide > 0.0);
    assert!(stretch([0.0, -700.0], (520.0, 115.0), 1.0) > 0.0 && stretch([-300.0, 0.0], (220.0, 48.0), 1.0) < 0.0);
    assert!(stretch([40.0, 0.0], (520.0, 48.0), 1.0) < wide / 2.0);
    assert!((stretch([0.0, 1400.0], (1040.0, 1630.0), 2.0) - tall).abs() < 1e-4);
    assert!(tall.abs() * 815.0 <= FLEX.0 + 0.01);
}
#[test]
fn shared_glass_keeps_only_the_outer_shadow_across_restyles() {
    let (_queue, gfx) = stage();
    let outer = island(&gfx, WIDE);
    let cell = island(&gfx, SMALL);
    let palette = |dark| Palette::liquid(dark, smooth_shapes::color::rgb(0x387d92), 0.95);
    let style = GlassStyle::new(&gfx, Backdrop::Live, 1.0, (0.8, 1.), (0., 1.)).unwrap();
    for g in [&outer, &cell] {
        g.style(&style, &palette(false)).unwrap();
        g.show().unwrap();
    }
    for dark in [true, false] {
        cell.bare(true, Duration::ZERO).unwrap();
        cell.set_shadow(1., 5., 0.75).unwrap();
        cell.style(&style, &palette(dark)).unwrap();
        cell.bare(true, Duration::ZERO).unwrap();
        assert!(outer.shadow.IsVisible().unwrap());
        assert!(!cell.shadow.IsVisible().unwrap());
        assert!(cell.own.content.IsVisible().unwrap());
        cell.bare(false, Duration::from_millis(100)).unwrap();
        assert!(cell.shadow.IsVisible().unwrap());
        assert_eq!(cell.shadow_tuning.get(), Some((1., 5., 0.75)));
    }
}

#[test]
fn shared_cells_do_not_draw_their_own_liquid_bevel() {
    let (_queue, gfx) = stage();
    let cell = island(&gfx, SMALL);
    let palette = Palette::liquid(false, smooth_shapes::color::rgb(0x387d92), 0.95);
    let mut style = GlassStyle::new(&gfx, Backdrop::Solid, 1., (0.5, 1.), (0., 1.)).unwrap();
    style.wall = Some(Bitmap::new(320, 180, vec![80; 320 * 180 * 4]));
    style.liquid = Some(Liquid { refraction: 70., depth: 23., dispersion: 24., frost: 0., light_angle: -180., light_intensity: 10., splay: 40., border: 9. });
    cell.show().unwrap();
    cell.bare(true, Duration::ZERO).unwrap();
    cell.style(&style, &palette).unwrap();
    for grouped in [true, false, true, false] {
        cell.bare(grouped, Duration::ZERO).unwrap();
        cell.tick(Instant::now()).unwrap();
        let lens = cell.lens.borrow();
        assert_eq!(lens.as_ref().unwrap().visual.IsVisible().unwrap(), !grouped);
        assert_eq!(cell.shadow.IsVisible().unwrap(), !grouped);
    }
}

#[test]
fn every_kind_of_glass_can_be_made() {
    let (_queue, gfx) = stage();
    for dark in [true, false] {
        let p = Palette::liquid(dark, smooth_shapes::color::rgb(0x0091ff), 0.5);
        let picture = gfx.layer().unwrap();
        picture.paint(64.0, 36.0, 1.0, |_| {}).unwrap();
        let wall: CompositionBrush = picture.brush().cast().unwrap();
        for wall in [Some(&wall), None] {
            let mut style = GlassStyle::new(&gfx, wall.cloned().map_or(Backdrop::Solid, Backdrop::Wallpaper), 1.5, (0.5, 1.), (0., 1.)).unwrap();
            style.liquid = Some(Liquid { refraction: 70., depth: 23., dispersion: 24., frost: 0., light_angle: -180., light_intensity: 0., splay: 40., border: 9. });
            style.wall = Some(Bitmap::new(64, 36, vec![128; 64 * 36 * 4]));
            for all in [0.0, 1.0, 2.0] {
                style.flex = all;
                let glass = Glass::new(&gfx, (1920.0, 1080.0)).unwrap();
                glass.style(&style, &p).unwrap();
                glass.press(true, Some(Spring::new(10.0, 0.6))).unwrap();
                assert_eq!(glass.flex.borrow().settled(Instant::now()), all == 0.0);
            }
        }
        for scale in [1.0, 1.5] {
            let sky = |moon| crate::Sky { moon, rays: !moon, stars: moon };
            let sun = crate::Orb::new(&gfx, (20.0, 20.0), scale, p.text, sky(dark), None).unwrap();
            sun.go(sky(!dark), Some(Spring::new(10.0, 0.6))).unwrap();
            let after = crate::Orb::new(&gfx, (20.0, 20.0), scale, p.text, sky(!dark), Some(sun.turn())).unwrap();
            after.go(sky(!dark), None).unwrap();
            assert!(after.turn().iter().all(|a| a.settled(Instant::now())));
        }
        for backdrop in [Backdrop::Live, Backdrop::Solid, Backdrop::Wallpaper(wall)] {
            let style = GlassStyle::new(&gfx, backdrop, 1.5, (0.5, 1.), (0., 1.)).unwrap();
            let glass = Glass::new(&gfx, (1920.0, 1080.0)).unwrap();
            glass.over().unwrap();
            glass.style(&style, &p).unwrap();
            glass.move_to(sized(SMALL), None).unwrap();
            glass.move_to(sized(PANEL), motions().next().unwrap().panel()).unwrap();
            assert!(!glass.flex.borrow().settled(Instant::now()));
            let mut disabled = style;
            disabled.flex = 0.;
            glass.style(&disabled, &p).unwrap();
            assert_eq!(glass.unit.get(), 0.);
        }
    }
}

#[test]
#[ignore = "Needs a hardware Direct3D 11 device and an interactive Windows session"]
fn gpu_glass_live_patch() {
    let (_q, gfx) = stage();
    let wall = Bitmap::new(320, 180, vec![80; 320 * 180 * 4]);
    let mut style = GlassStyle::new(&gfx, Backdrop::Solid, 1., (0.5, 1.), (0., 1.)).unwrap();
    style.wall = Some(wall.clone());
    let p = Palette::liquid(true, smooth_shapes::color::rgb(0x0091ff), 0.4);
    let g = island(&gfx, SMALL);
    g.show().unwrap();
    for frost in [0., 12., 24.] {
        style.liquid = Some(Liquid { refraction: 70., depth: 23., dispersion: 24., frost, light_angle: -180., light_intensity: 10., splay: 40., border: 9. });
        g.style(&style, &p).unwrap();
        assert!(LiquidGpu::patch(&wall, (0, 0, 8, 8), &[200; 256]));
        assert!(!LiquidGpu::patch(&wall, (318, 178, 8, 8), &[200; 256]));
        for size in [SMALL, PANEL, (4., 4.)] {
            g.move_to(sized(size), None).unwrap();
            g.tick(Instant::now()).unwrap();
            assert!(!g.backdrop.IsVisible().unwrap());
            assert!(g.lens.borrow().as_ref().unwrap().visual.IsVisible().unwrap());
        }
    }
    let old = std::rc::Rc::downgrade(&LiquidGpu::shared().unwrap());
    style.liquid = None;
    style.wall = None;
    g.style(&style, &p).unwrap();
    LiquidGpu::release();
    assert!(old.upgrade().is_none());
    assert_eq!(std::rc::Rc::strong_count(&wall), 1);
    assert!(LiquidGpu::patch(&wall, (0, 0, 8, 8), &[200; 256]));
    LiquidGpu::close();
}

#[test]
#[ignore = "Reads synthetic gradient pixels from an actual hardware D3D11 swap chain"]
fn gpu_motion_pin() {
    let (_q, gfx) = stage();
    let mut lens = GpuLens::new(&gfx.compositor, LiquidGpu::shared().unwrap(), 4, 4).unwrap();
    let wall = Bitmap::new(320, 240, (0..320 * 240).flat_map(|i| [(i % 320) as u8, (i / 320) as u8, 121, 255]).collect());
    let mut params = Liquid { refraction: 50., depth: 26., dispersion: 38.6, frost: 11.4, light_angle: -174., light_intensity: 0., splay: 42., border: 100. };
    let bounds = rect(10., 8., 300., 232.);
    lens.probe = Some((150, 162, [0; 4]));
    for frost in [0., 11.4] {
        params.frost = frost;
        let mut previous = None;
        for i in (0..=30).chain((0..30).rev()) {
            let t = i as f32 / 30.;
            let shape = Shape { rect: rect(104. - 75. * t, 134. - 110. * t, 112. + 150. * t, 76. + 110. * t), radius: 30. };
            lens.render(&wall, (320., 240.), shape, bounds, &params, 1., true).unwrap();
            let pixel = lens.probe.unwrap().2;
            assert!(pixel[0].abs_diff(160) <= 2 && pixel[1].abs_diff(170) <= 2 && pixel[3] == 255, "{pixel:?}");
            assert_eq!(*previous.get_or_insert(pixel), pixel);
        }
    }
    LiquidGpu::close();
}
