//! A piece of glass: backdrop, tint, rim, shadow and content that all follow one shape.
//!
//! The shape is five numbers in one property set. Springs run on those numbers inside the
//! compositor, and everything else is an expression of them, so no part can lag behind another.
use crate::effect::Effect;
use crate::gfx::Gfx;
use crate::{
    liquid_gpu::{GpuLens, LiquidGpu},
    Bitmap, Layer,
};
use smooth_motion::{Animated, Spring};
use smooth_shapes::color::{Color, Palette};
use smooth_shapes::{rect, Rect};
use std::cell::{Cell, RefCell};
use std::rc::Rc;
use std::time::{Duration, Instant};
use windows::core::*;
use windows::Foundation::{IReference, PropertyValue, TimeSpan};
use windows::Graphics::Effects::IGraphicsEffectSource;
use windows::UI::Composition::*;
use windows_numerics::{Vector2, Vector3};

mod liquid;
mod optical;
use liquid::*;
use optical::Lens;

pub fn ui_color(c: Color) -> windows::UI::Color {
    let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() as u8;
    windows::UI::Color { A: q(c.a), R: q(c.r), G: q(c.g), B: q(c.b) }
}
pub fn single(v: f32) -> Result<IReference<f32>> {
    PropertyValue::CreateSingle(v)?.cast()
}
pub fn span(d: Duration) -> TimeSpan {
    TimeSpan { Duration: (d.as_nanos() / 100) as i64 }
}

/// How the glass is made; shared by all pieces on one screen.
#[derive(Clone)]
pub enum Backdrop {
    /// What is behind the window, blurred live by the compositor.
    Live,
    /// The wallpaper, blurred once. Placed at the origin of the overlay.
    Wallpaper(CompositionBrush),
    Solid,
}

/// Liquid Glass optical parameters (adapted from `SaMaili/liquid-glass-renderer`'s
/// `background-refraction-edge.frag` / `background-all.frag` math).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Liquid {
    /// Refraction displacement strength, 0–100.
    pub refraction: f32,
    /// Bevel/lens depth in logical pixels, 4–60.
    pub depth: f32,
    /// Chromatic aberration (RGB split) strength, 0–100.
    pub dispersion: f32,
    /// Diffusion blur radius inside the glass, 0–24.
    pub frost: f32,
    /// Light direction in degrees, -180–180.
    pub light_angle: f32,
    /// Specular rim & caustic intensity, 0–100.
    pub light_intensity: f32,
    /// Inner bevel sheen spread, 0–100.
    pub splay: f32,
    /// Subtle outer/inner glass border outline opacity, 0–100 (0 removes the border).
    pub border: f32,
}

pub struct GlassStyle {
    scale: f32,
    pub backdrop: Backdrop,
    pub liquid: Option<Liquid>,
    pub wall: Option<Rc<Bitmap>>,
    pub flex: f32,
    pub fade: Duration,
    /// None at all, if nobody wants one.
    shadow: Option<CompositionNineGridBrush>,
    shadow_reach: f32,
    /// How far it falls, and which way.
    shadow_drop: (f32, f32),
}

fn rounded(c: &Compositor, expr: impl Fn(&HSTRING) -> Result<ExpressionAnimation>, (x, y): (&str, &str), inset: f32) -> Result<RectangleClip> {
    let clip = c.CreateRectangleClip()?;
    let run = |name: String, e: String| clip.StartAnimation(&HSTRING::from(name), &expr(&HSTRING::from(e))?);
    run("Left".into(), format!("{x} + {inset}"))?;
    run("Top".into(), format!("{y} + {inset}"))?;
    run("Right".into(), format!("{x} + Max(g.w - {inset}, {inset})"))?;
    run("Bottom".into(), format!("{y} + Max(g.h - {inset}, {inset})"))?;
    for corner in ["TopLeft", "TopRight", "BottomLeft", "BottomRight"] {
        for axis in ["X", "Y"] {
            run(format!("{corner}Radius{axis}"), format!("Max(Min(g.r, Min(g.w, g.h) / 2) - {inset}, 0)"))?;
        }
    }
    Ok(clip)
}

impl GlassStyle {
    /// `round`: 1 for a shadow of round corners, 0 for one of square ones. `way`: where it falls, `(0, 1)` is down.
    pub fn new(gfx: &Rc<Gfx>, backdrop: Backdrop, scale: f32, (strength, round): (f32, f32), way: (f32, f32)) -> Result<GlassStyle> {
        let (reach, corner) = ((34.0 * scale).round(), (22.0 * scale * round).round());
        let make = || -> Result<CompositionNineGridBrush> {
            let inset = reach + corner;
            let n = (inset * 2.0) as u32 + 2;
            let px = shadow_pixels(n, reach, corner, strength);
            let layer = gfx.layer()?;
            layer.paint(n as f32, n as f32, 1.0, |p| p.raw(n, n, &px))?;
            layer.stretch()?;
            let nine = gfx.compositor.CreateNineGridBrush()?;
            nine.SetInsets(inset)?;
            nine.SetSource(layer.brush())?;
            Ok(nine)
        };
        let shadow = if strength > 0.0 { Some(make()?) } else { None };
        let drop = (reach * 0.18).round();
        Ok(GlassStyle { scale, liquid: None, flex: 1., wall: None, fade: Duration::ZERO, backdrop, shadow, shadow_reach: reach, shadow_drop: (way.0 * drop, way.1 * drop) })
    }
}

fn shadow_pixels(n: u32, reach: f32, corner: f32, strength: f32) -> Vec<u8> {
    let half = n as f32 / 2.0;
    let edge = half - reach;
    let mut out = Vec::with_capacity((n * n * 4) as usize);
    for y in 0..n {
        for x in 0..n {
            let (px, py) = ((x as f32 + 0.5 - half).abs(), (y as f32 + 0.5 - half).abs());
            let (qx, qy) = (px - edge + corner, py - edge + corner);
            let d = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - corner;
            // A wide soft fall-off plus a tight contact shadow.
            let soft = (1.0 - (d / reach + 0.12).clamp(0.0, 1.0)).powi(3) * 0.62;
            let tight = (1.0 - (d / (reach * 0.22)).clamp(0.0, 1.0)).powi(2) * 0.30;
            let a = ((soft + tight) * strength).clamp(0.0, 1.0);
            out.extend_from_slice(&[0, 0, 0, (a * 255.0).round() as u8]);
        }
    }
    out
}

/// Where a piece of glass is, in physical pixels of its overlay. `ax`/`ay` say which point of it
/// stays put while it grows: `(0.5, 1.0)` is the middle of the bottom edge.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shape {
    pub rect: Rect,
    pub radius: f32,
}

#[derive(Clone)]
pub struct Pane {
    /// Clipped to the shape; its origin is the overlay's origin.
    pub content: ContainerVisual,
    /// Not clipped; its origin is the overlay's origin too.
    pub above: ContainerVisual,
}

impl Pane {
    fn new(c: &Compositor) -> Result<Pane> {
        Ok(Pane { content: c.CreateContainerVisual()?, above: c.CreateContainerVisual()? })
    }
}

pub struct Glass {
    gfx: Rc<Gfx>,
    pub root: ContainerVisual,
    props: CompositionPropertySet,
    backdrop: SpriteVisual,
    tint: SpriteVisual,
    /// Hardly a trace of white, and only while the glass is drawn anew.
    veil: SpriteVisual,
    shadow: SpriteVisual,
    shadow_tuning: Cell<Option<(f32, f32, f32)>>,
    rim: ShapeVisual,
    pub own: Pane,
    lens: RefCell<Option<Lens>>,
    anchor: Cell<(f32, f32)>,
    values: RefCell<[Animated; 5]>,
    visible: Cell<bool>,
    pressed: Cell<bool>,
    bare: Cell<bool>,
    lifted: Cell<(f32, f32)>,
    fade_until: Cell<Option<Instant>>,
    /// Blurs what other glass of the same window shows underneath.
    frost: RefCell<Option<SpriteVisual>>,
    unit: Cell<f32>,
    thick: RefCell<Animated>,
    flex: RefCell<Animated>,
    limber: Cell<f32>,
    tinted: Cell<Option<(Color, Color)>>,
}

const NAMES: [&HSTRING; 5] = [h!("px"), h!("py"), h!("w"), h!("h"), h!("r")];

impl Glass {
    pub fn new(gfx: &Rc<Gfx>, overlay: (f32, f32)) -> Result<Glass> {
        let c = &gfx.compositor;
        let props = c.CreatePropertySet()?;
        for n in NAMES.iter().chain(&[h!("ax"), h!("ay")]) {
            props.InsertScalar(n, 0.0)?;
        }
        props.InsertScalar(h!("k"), 1.0)?;
        props.InsertVector2(h!("goal"), Vector2::default())?;
        props.InsertScalar(h!("f"), 0.0)?;
        let expr = |e: &HSTRING| -> Result<ExpressionAnimation> {
            let x = c.CreateExpressionAnimationWithExpression(e)?;
            x.SetReferenceParameter(h!("g"), &props)?;
            Ok(x)
        };
        let pos3 = expr(&HSTRING::from("Vector3(g.px - g.w * g.ax, g.py - g.h * g.ay, 0)"))?;
        let size = expr(h!("Vector2(g.w, g.h)"))?;

        let root = c.CreateContainerVisual()?;
        let shadow = c.CreateSpriteVisual()?;
        let body = c.CreateContainerVisual()?;
        body.SetSize(Vector2 { X: overlay.0, Y: overlay.1 })?;
        body.SetClip(&rounded(c, expr, ("(g.px - g.w * g.ax)", "(g.py - g.h * g.ay)"), 0.0)?)?;
        let (backdrop, tint, veil) = (c.CreateSpriteVisual()?, c.CreateSpriteVisual()?, c.CreateSpriteVisual()?);
        veil.SetBrush(&c.CreateColorBrushWithColor(windows::UI::Color { A: 1, R: 255, G: 255, B: 255 })?)?;
        veil.SetOpacity(0.0)?;
        for v in [&backdrop, &tint, &veil] {
            v.StartAnimation(h!("Offset"), &pos3)?;
            v.StartAnimation(h!("Size"), &size)?;
            body.Children()?.InsertAtTop(v)?;
        }
        let own = Pane::new(c)?;
        body.Children()?.InsertAtTop(&own.content)?;

        let rim = c.CreateShapeVisual()?;
        rim.SetSize(Vector2 { X: overlay.0, Y: overlay.1 })?;
        let line = c.CreateRoundedRectangleGeometry()?;
        line.StartAnimation(h!("Offset"), &expr(h!("Vector2(g.px - g.w * g.ax + 0.5, g.py - g.h * g.ay + 0.5)"))?)?;
        line.StartAnimation(h!("Size"), &expr(h!("Vector2(Max(g.w - 1, 0), Max(g.h - 1, 0))"))?)?;
        line.StartAnimation(h!("CornerRadius"), &expr(h!("Vector2(Max(Min(g.r, Min(g.w, g.h) / 2) - 0.5, 0), Max(Min(g.r, Min(g.w, g.h) / 2) - 0.5, 0))"))?)?;
        let shape = c.CreateSpriteShapeWithGeometry(&line)?;
        shape.SetStrokeThickness(1.0)?;
        rim.Shapes()?.Append(&shape)?;

        let kids = root.Children()?;
        kids.InsertAtTop(&shadow)?;
        kids.InsertAtTop(&body)?;
        kids.InsertAtTop(&rim)?;
        kids.InsertAtTop(&own.above)?;
        root.StartAnimation(
            h!("TransformMatrix"),
            &expr(h!("Matrix4x4.CreateFromTranslation(Vector3(-g.px, -g.py, 0)) * Matrix4x4.CreateFromScale(Vector3(1 + g.f, 1 - g.f, 1)) * Matrix4x4.CreateFromTranslation(Vector3(g.px, g.py, 0))"))?,
        )?;
        root.SetIsVisible(false)?;
        Ok(Glass {
            gfx: gfx.clone(),
            root,
            props,
            backdrop,
            tint,
            veil,
            shadow,
            shadow_tuning: Cell::new(None),
            rim,
            own,
            lens: RefCell::new(None),
            anchor: Cell::new((0.0, 0.0)),
            values: RefCell::new([Animated::new(0.0); 5]),
            visible: Cell::new(false),
            pressed: Cell::new(false),
            bare: Cell::new(false),
            lifted: Cell::new((0.0, 0.0)),
            fade_until: Cell::new(None),
            frost: RefCell::new(None),
            unit: Cell::new(0.0),
            thick: RefCell::new(Animated::new(1.0)),
            flex: RefCell::new(Animated::new(0.0)),
            limber: Cell::new(1.0),
            tinted: Cell::new(None),
        })
    }

    /// For glass that lies on other glass. The live backdrop only knows what is behind the window, so
    /// without this the text underneath would shine through. Call it before `style`.
    pub fn over(&self) -> Result<()> {
        let v = self.gfx.compositor.CreateSpriteVisual()?;
        v.StartAnimation(h!("Offset"), &self.expr(h!("Vector3(g.px - g.w * g.ax, g.py - g.h * g.ay, 0)"))?)?;
        v.StartAnimation(h!("Size"), &self.expr(h!("Vector2(g.w, g.h)"))?)?;
        self.backdrop.Parent()?.Children()?.InsertAbove(&v, &self.backdrop)?;
        self.frost.replace(Some(v));
        Ok(())
    }
    /// A formula in which `g` is the shape.
    fn expr(&self, e: &HSTRING) -> Result<ExpressionAnimation> {
        let x = self.gfx.compositor.CreateExpressionAnimationWithExpression(e)?;
        x.SetReferenceParameter(h!("g"), &self.props)?;
        Ok(x)
    }

    /// Adjust the shadow without rebuilding the nine-grid brush or changing hit testing.
    pub fn set_shadow(&self, x: f32, y: f32, opacity: f32) -> Result<()> {
        let next = Some((x, y, opacity));
        if self.shadow_tuning.get() != next {
            self.props.InsertScalar(h!("shadowX"), x)?;
            self.props.InsertScalar(h!("shadowY"), y)?;
            self.props.InsertScalar(h!("shadowOpacity"), opacity.clamp(0.0, 1.0))?;
            self.shadow_tuning.set(next);
        }
        Ok(())
    }

    pub fn style(&self, s: &GlassStyle, p: &Palette) -> Result<()> {
        let c = &self.gfx.compositor;
        self.unit.set(if s.flex > 0.0 { s.scale } else { 0.0 });
        self.limber.set(s.flex);
        self.backdrop.SetIsVisible(true)?;
        match &s.backdrop {
            Backdrop::Live => {
                if let Ok(behind) = c.CreateHostBackdropBrush() {
                    // Raw blur washes colours out; put some life back.
                    let saturated = || -> Result<()> {
                        let src = CompositionEffectSourceParameter::Create(h!("behind"))?;
                        let fx = Effect::saturation(src.cast::<IGraphicsEffectSource>()?, if p.dark { 1.55 } else { 1.35 });
                        let brush = c.CreateEffectFactory(&fx)?.CreateBrush()?;
                        brush.SetSourceParameter(h!("behind"), &behind)?;
                        self.backdrop.SetBrush(&brush)
                    };
                    // Older drivers may support host blur without supporting the colour effect.
                    saturated().or_else(|_| self.backdrop.SetBrush(&behind))?;
                } else {
                    self.backdrop.SetBrush(&c.CreateColorBrushWithColor(ui_color(p.solid))?)?;
                }
            }
            Backdrop::Wallpaper(b) => self.backdrop.SetBrush(b)?,
            Backdrop::Solid => self.backdrop.SetBrush(&c.CreateColorBrushWithColor(ui_color(p.solid))?)?,
        }
        let mut slot = self.lens.borrow_mut();
        if let Some((params, wall)) = s.liquid.zip(s.wall.clone()) {
            if let Some(l) = slot.as_mut() {
                l.params = params;
                l.wall = wall;
                l.dark = p.dark;
                l.scale = s.scale;
                l.last = None;
            } else {
                *slot = Lens::new(self, params, wall, s.scale, p.dark).ok();
            }
        } else if let Some(l) = slot.take() {
            self.backdrop.Parent()?.Children()?.Remove(&l.visual)?;
            // Detach the animated visual from its swap chain before the next compositor commit.
            let _ = l.visual.StopAnimation(h!("Scale"));
            let _ = l.visual.StopAnimation(h!("CenterPoint"));
            let _ = l.visual.SetBrush(None::<&CompositionBrush>);
        }
        if let Some(l) = slot.as_ref().filter(|_| self.bare.get()) {
            l.visual.SetIsVisible(false)?;
        }
        drop(slot);
        if let Some(f) = &*self.frost.borrow() {
            let live = matches!(s.backdrop, Backdrop::Live);
            if live {
                let src = CompositionEffectSourceParameter::Create(h!("below"))?;
                let brush = c.CreateEffectFactory(&Effect::blur(src.cast::<IGraphicsEffectSource>()?, s.shadow_reach * 0.6))?.CreateBrush()?;
                brush.SetSourceParameter(h!("below"), &c.CreateBackdropBrush()?)?;
                f.SetBrush(&brush)?;
            }
            f.SetIsVisible(live)?;
        }
        // The wallpaper is drawn as if the sprite were the whole screen.
        let expr = |e: &HSTRING| self.expr(e);
        if let Backdrop::Wallpaper(_) = s.backdrop {
            self.backdrop.StopAnimation(h!("Offset"))?;
            self.backdrop.StopAnimation(h!("Size"))?;
            self.backdrop.SetOffset(Vector3::default())?;
            self.backdrop.SetSize(self.rim.Size()?)?;
        } else {
            self.backdrop.StartAnimation(h!("Offset"), &expr(h!("Vector3(g.px - g.w * g.ax, g.py - g.h * g.ay, 0)"))?)?;
            self.backdrop.StartAnimation(h!("Size"), &expr(h!("Vector2(g.w, g.h)"))?)?;
        }
        let tint = c.CreateLinearGradientBrush()?;
        tint.SetStartPoint(Vector2 { X: 0.0, Y: 0.0 })?;
        tint.SetEndPoint(Vector2 { X: 0.0, Y: 1.0 })?;
        let colors = if s.liquid.is_some() {
            if p.dark {
                (Color { r: 0.08, g: 0.09, b: 0.11, a: p.tint.0.a * 0.62 }, Color { r: 0.05, g: 0.06, b: 0.08, a: p.tint.1.a * 0.66 })
            } else {
                (Color::WHITE.alpha(p.tint.0.a * 0.50), Color::WHITE.alpha(p.tint.1.a * 0.44))
            }
        } else {
            p.tint
        };
        let was = self.tinted.replace(Some(colors)).filter(|_| !s.fade.is_zero()).unwrap_or(colors);
        for (at, from, to) in [(0., was.0, colors.0), (1., was.1, colors.1)] {
            let stop = c.CreateColorGradientStopWithOffsetAndColor(at, ui_color(to))?;
            if from != to {
                let a = c.CreateColorKeyFrameAnimation()?;
                a.InsertKeyFrame(0.0, ui_color(from))?;
                a.InsertKeyFrame(1.0, ui_color(to))?;
                a.SetDuration(span(s.fade))?;
                stop.StartAnimation(h!("Color"), &a)?;
            }
            tint.ColorStops()?.Append(&stop)?;
        }
        self.tint.SetBrush(&tint)?;

        self.rim.SetIsVisible(self.lens.borrow().is_none())?;
        let rim = c.CreateLinearGradientBrush()?;
        rim.SetStartPoint(Vector2 { X: 0.0, Y: 0.0 })?;
        rim.SetEndPoint(Vector2 { X: 0.0, Y: 1.0 })?;
        rim.ColorStops()?.Append(&c.CreateColorGradientStopWithOffsetAndColor(0.0, ui_color(p.rim.0))?)?;
        rim.ColorStops()?.Append(&c.CreateColorGradientStopWithOffsetAndColor(1.0, ui_color(p.rim.1))?)?;
        let line = self.rim.Shapes()?.GetAt(0)?.cast::<CompositionSpriteShape>()?;
        line.SetStrokeBrush(&rim)?;
        line.SetStrokeThickness(if p.edge.is_some() { 2.0 } else { 1.0 })?;

        let Some(shadow) = &s.shadow else { return self.shadow.SetBrush(None::<&CompositionBrush>) };
        self.shadow.SetBrush(shadow)?;
        let (r, (dx, dy)) = (s.shadow_reach, s.shadow_drop);
        if self.shadow_tuning.get().is_none() {
            self.set_shadow(dx, dy, 1.0)?;
        }
        // Transform the cached nine-grid so its corner is the current spring
        // radius. Cancel the scale on the inner size, not the user's offset.
        let corner = (22.0 * s.scale).round().max(1.);
        let k = format!("Max(0.25, Min(g.r, Min(g.w,g.h) / 2) / {corner})");
        self.shadow.StartAnimation(h!("Scale.XY"), &expr(&HSTRING::from(format!("Vector2(1,1) * {k}")))?)?;
        self.shadow.StartAnimation(h!("Offset"), &expr(&HSTRING::from(format!("Vector3(g.px - g.w * g.ax - {r} * {k} + g.shadowX, g.py - g.h * g.ay - {r} * {k} + g.shadowY, 0)")))?)?;
        self.shadow.StartAnimation(h!("Opacity"), &expr(&HSTRING::from(format!("g.shadowOpacity * Min(1, 1.35 / {k})")))?)?;
        self.shadow.StartAnimation(h!("Size"), &expr(&HSTRING::from(format!("Vector2(g.w,g.h) * (1 / {k}) + Vector2({0},{0})", r * 2.0)))?)
    }

    pub fn resize_overlay(&self, w: f32, h: f32) -> Result<()> {
        let s = Vector2 { X: w, Y: h };
        self.rim.SetSize(s)?;
        self.backdrop.Parent()?.SetSize(s)
    }

    /// Tie content of size `w`×`h` to the resting point: while the glass grows from its bottom
    /// edge the content stays on that edge and is only uncovered.
    pub fn pin(&self, v: &ContainerVisual, w: f32, h: f32) -> Result<()> {
        v.SetSize(Vector2 { X: w, Y: h })?;
        let x = self.gfx.compositor.CreateExpressionAnimationWithExpression(&HSTRING::from(format!("Vector3(g.px - {w} * g.ax, g.py - {h} * g.ay, 0)")))?;
        x.SetReferenceParameter(h!("g"), &self.props)?;
        v.StartAnimation(h!("Offset"), &x)
    }

    pub fn top(&self, v: &ContainerVisual, w: f32, h: f32) -> Result<()> {
        v.SetSize(Vector2 { X: w, Y: h })?;
        v.StartAnimation(h!("Offset"), &self.expr(h!("Vector3(g.px - g.w * g.ax, g.py - g.h * g.ay, 0)"))?)
    }

    fn numbers(&self, s: Shape) -> [f32; 5] {
        let (ax, ay) = self.anchor.get();
        [s.rect.x + s.rect.w * ax, s.rect.y + s.rect.h * ay, s.rect.w, s.rect.h, s.radius]
    }

    /// Change the resting point without moving anything.
    pub fn set_anchor(&self, ax: f32, ay: f32) -> Result<()> {
        if self.anchor.get() == (ax, ay) {
            return Ok(());
        }
        let now = Instant::now();
        let shape = self.shape(now);
        self.anchor.set((ax, ay));
        self.props.InsertScalar(h!("ax"), ax)?;
        self.props.InsertScalar(h!("ay"), ay)?;
        self.move_to(shape, None)
    }

    /// Head for a shape. `None` jumps there.
    pub fn move_to(&self, s: Shape, spring: Option<Spring>) -> Result<()> {
        let now = Instant::now();
        let target = self.numbers(s);
        let unit = self.unit.get();
        let mut vals = self.values.borrow_mut();
        let far = [2, 3].map(|i| target[i] - vals[i].target());
        let flows = unit > 0.0 && far.iter().any(|d| d.abs() > FAR * unit);
        let Some(on) = spring.filter(|_| flows) else {
            drop(vals);
            return self.glide_to(s, spring);
        };
        let grows = far.iter().sum::<f32>() > 0.0;
        self.props.InsertVector2(h!("goal"), Vector2 { X: s.rect.w, Y: s.rect.h })?;
        for (i, a) in vals.iter_mut().enumerate() {
            if a.target() == target[i] && i != 4 {
                continue;
            }
            let pace = if grows { SPREADING[i] } else { GATHERING[i] };
            let pace = 1.0 + (pace - 1.0) * self.limber.get().min(1.0);
            let s = Spring::new(on.omega * pace, on.zeta);
            let bulge = if i == 4 { s.kick((target[2].min(target[3]) * BULGE.0).min(BULGE.1 * unit) * self.limber.get()) } else { 0.0 };
            launch(&self.props, NAMES[i], a, target[i], s, bulge, now)?;
        }
        self.swell(POURED)?;
        self.bend(stretch(far, (target[2], target[3]), unit), on)
    }
    pub fn glide_to(&self, s: Shape, spring: Option<Spring>) -> Result<()> {
        self.glide_from(Instant::now(), s, spring)
    }
    fn glide_from(&self, now: Instant, s: Shape, spring: Option<Spring>) -> Result<()> {
        let target = self.numbers(s);
        if (self.values.borrow()[2].target(), self.values.borrow()[3].target()) != (s.rect.w, s.rect.h) {
            self.props.InsertVector2(h!("goal"), Vector2 { X: s.rect.w, Y: s.rect.h })?;
        }
        for (i, a) in self.values.borrow_mut().iter_mut().enumerate() {
            if a.target() == target[i] && (spring.is_some() || a.settled(now)) {
                continue;
            }
            drive(&self.gfx.compositor, &self.props, NAMES[i], a, target[i], spring, now)?;
        }
        Ok(())
    }
    /// Put what has arrived where it belongs once more. A spring that runs while the screen is off can get
    /// stuck on its way, and nothing tells.
    pub fn settle(&self) -> Result<()> {
        let now = Instant::now();
        for (a, name) in self.values.borrow_mut().iter_mut().zip(NAMES) {
            if a.settled(now) {
                let to = a.target();
                drive(&self.gfx.compositor, &self.props, name, a, to, None, now)?;
            }
        }
        Ok(())
    }
    /// Where it is on screen right now.
    pub fn shape(&self, now: Instant) -> Shape {
        let v = self.values.borrow();
        let [px, py, w, h, r] = [0, 1, 2, 3, 4].map(|i| v[i].value(now));
        let (ax, ay) = self.anchor.get();
        Shape { rect: rect(px - w * ax, py - h * ay, w, h), radius: r }
    }
    pub fn target(&self) -> Shape {
        let v = self.values.borrow();
        let [px, py, w, h, r] = [0, 1, 2, 3, 4].map(|i| v[i].target());
        let (ax, ay) = self.anchor.get();
        Shape { rect: rect(px - w * ax, py - h * ay, w, h), radius: r }
    }
    /// How long until nothing of it is more than a pixel from where it belongs.
    pub fn left(&self, now: Instant) -> Duration {
        self.values.borrow().iter().map(|v| v.left(now, 1.0)).max().unwrap_or_default()
    }
    pub fn settled(&self, now: Instant) -> bool {
        self.values.borrow().iter().all(|v| v.settled(now))
    }
    pub fn moving(&self, now: Instant) -> bool {
        (self.visible() || self.leaving()) && !(self.settled(now) && self.flex.borrow().settled(now))
    }
    pub fn visible(&self) -> bool {
        self.visible.get()
    }
    pub fn show(&self) -> Result<()> {
        self.visible.set(true);
        self.fade_until.set(None);
        self.root.SetIsVisible(true)?;
        fade(&self.root, None, 1.0, Duration::ZERO, Duration::ZERO)?;
        scale(&self.root, None, 1.0, None, Duration::ZERO)
    }
    pub fn hide(&self) -> Result<()> {
        self.visible.set(false);
        self.fade_until.set(None);
        self.root.SetIsVisible(false)
    }
    /// Have all of it drawn again for a moment. Windows keeps the blur it has until something in front of
    /// it changes, even one that was made while other glass was open.
    pub fn freshen(&self) -> Result<()> {
        fade(&self.veil, Some(1.0), 0.0, Duration::from_millis(1500), Duration::ZERO)
    }
    /// Only what is in it can be seen, because it lies on glass that is there for several.
    pub fn bare(&self, on: bool, time: Duration) -> Result<()> {
        if self.bare.get() == on {
            return Ok(());
        }
        // style() binds shadow opacity to an expression on every restyle. Hide the
        // sprite itself so a shared pane never inherits its members' shadows.
        self.shadow.SetIsVisible(!on)?;
        if let Some(l) = self.lens.borrow_mut().as_mut().filter(|_| on) {
            l.visual.SetIsVisible(false)?;
            l.last = None;
        }
        let parts: [Visual; 3] = [self.backdrop.cast()?, self.tint.cast()?, self.rim.cast()?];
        parts.iter().try_for_each(|v| fade(v, None, if on { 0.0 } else { 1.0 }, time, Duration::ZERO))?;
        self.bare.set(on);
        Ok(())
    }
    /// It ends where windows begin, so it throws no shadow on them.
    pub fn flat(&self) -> Result<()> {
        self.shadow.SetIsVisible(false)
    }
    /// Give way a little under the finger.
    pub fn press(&self, down: bool, on: Option<Spring>) -> Result<()> {
        if self.pressed.replace(down) == down {
            return Ok(());
        }
        let r = self.target().rect;
        self.root.SetCenterPoint(Vector3 { X: r.cx(), Y: r.cy(), Z: 0.0 })?;
        if let Some(s) = on.filter(|_| self.unit.get() > 0.0) {
            if down {
                self.swell(PRESSED)?;
            }
            self.bend(if down { SQUASH } else { -SQUASH }, s)?;
        }
        scale(&self.root, None, if down { 0.955 } else { 1.0 }, on, Duration::ZERO)
    }
    /// Rise towards the pointer by so many pixels; none to lie down again.
    pub fn lift(&self, by: (f32, f32), on: Option<Spring>) -> Result<()> {
        let was = self.lifted.replace(by);
        if was.0 != by.0 {
            go(&self.root, h!("Offset.X"), None, by.0, on, Duration::ZERO)?;
        }
        if was.1 != by.1 {
            go(&self.root, h!("Offset.Y"), None, by.1, on, Duration::ZERO)?;
        }
        Ok(())
    }
    /// The point that stays while the glass grows, for expressions about it.
    pub(crate) fn rest(&self, v: &Visual) -> Result<()> {
        let x = self.gfx.compositor.CreateExpressionAnimationWithExpression(h!("Vector3(g.px, g.py, 0)"))?;
        x.SetReferenceParameter(h!("g"), &self.props)?;
        v.StartAnimation(h!("CenterPoint"), &x)
    }
    pub fn anchor(&self) -> (f32, f32) {
        self.anchor.get()
    }
    /// Fade and scale in from the point nearest its owner.
    pub fn pop_in(&self, from: (f32, f32), time: Duration, on: Option<Spring>) -> Result<()> {
        self.show()?;
        if time.is_zero() {
            return Ok(());
        }
        if self.unit.get() > 0.0 && on.is_some() {
            let full = self.target();
            self.move_to(self.drop_at(from), None)?;
            self.move_to(full, on)?;
            fade(&self.root, Some(0.0), 1.0, time.mul_f32(0.6), Duration::ZERO)?;
            return [&self.own.content, &self.own.above].into_iter().try_for_each(|v| fade(v, Some(0.0), 1.0, time * 2, time.mul_f32(0.4)));
        }
        self.root.SetCenterPoint(Vector3 { X: from.0, Y: from.1, Z: 0.0 })?;
        fade(&self.root, Some(0.0), 1.0, time, Duration::ZERO)?;
        zoom(&self.root, Some(0.93), 1.0, time)
    }
    pub fn pop_out(&self, time: Duration, on: Option<Spring>) -> Result<()> {
        if time.is_zero() || !self.visible() {
            return self.hide();
        }
        self.fade_out(time)?;
        if self.unit.get() > 0.0 && on.is_some() {
            let (r, (ax, ay)) = (self.target().rect, self.anchor.get());
            return self.move_to(self.drop_at((r.x + r.w * ax, r.y + r.h * ay)), on);
        }

        zoom(&self.root, None, 0.96, time)
    }
    /// Appear in place. On its way out it turns around where it is.
    pub fn fade_in(&self, time: Duration) -> Result<()> {
        let from = (!self.leaving()).then_some(0.0);
        self.visible.set(true);
        self.fade_until.set(None);
        self.root.SetIsVisible(true)?;
        fade(&self.root, from, 1.0, time, Duration::ZERO)
    }
    pub fn fade_out(&self, time: Duration) -> Result<()> {
        self.visible.set(false);
        self.fade_until.set(Some(Instant::now() + time));
        fade(&self.root, None, 0.0, time, Duration::ZERO)
    }
    /// On its way out, but still to be seen.
    pub fn leaving(&self) -> bool {
        self.fade_until.get().is_some()
    }
    /// Finish a `pop_out`. Returns when to call again.
    pub fn tick(&self, now: Instant) -> Result<Option<Instant>> {
        let mixed = self.draw_lens(now);
        match self.fade_until.get() {
            Some(t) if now >= t => self.hide().map(|_| mixed),
            other => Ok(other.into_iter().chain(mixed).min()),
        }
    }
}

/// Run one number on a spring in the compositor, starting from where it is and how fast it moves.
pub fn drive(c: &Compositor, props: &CompositionPropertySet, name: &HSTRING, a: &mut Animated, target: f32, spring: Option<Spring>, now: Instant) -> Result<()> {
    let from = a.value(now);
    let v = a.go(now, target, spring);
    match spring {
        Some(s) if !a.settled(now) => spin(c, props, name, s, (from, v, target)),
        _ => {
            props.InsertScalar(name, target)?;
            put(props, name, target)
        }
    }
}

pub fn fade(v: &impl Interface, from: Option<f32>, to: f32, time: Duration, delay: Duration) -> Result<()> {
    fade_by(ease, v, from, to, time, delay)
}
/// Stays in sight for most of the time, for what should be seen leaving.
pub fn fade_late(v: &impl Interface, to: f32, time: Duration, delay: Duration) -> Result<()> {
    fade_by(|c| c.CreateCubicBezierEasingFunction(Vector2 { X: 0.4, Y: 0.0 }, Vector2 { X: 0.85, Y: 1.0 }), v, None, to, time, delay)
}
fn fade_by(ease: impl Fn(&Compositor) -> Result<CubicBezierEasingFunction>, v: &impl Interface, from: Option<f32>, to: f32, time: Duration, delay: Duration) -> Result<()> {
    let v: Visual = v.cast()?;
    if time.is_zero() {
        v.SetOpacity(to)?;
        return put(&v, h!("Opacity"), to);
    }
    let c = v.Compositor()?;
    let a = c.CreateScalarKeyFrameAnimation()?;
    if let Some(f) = from {
        a.InsertKeyFrame(0.0, f)?;
    }
    a.InsertKeyFrameWithEasingFunction(1.0, to, &ease(&c)?)?;
    a.SetDuration(span(time))?;
    if !delay.is_zero() {
        a.SetDelayTime(span(delay))?;
        a.SetDelayBehavior(AnimationDelayBehavior::SetInitialValueBeforeDelay)?;
    }
    v.StartAnimation(h!("Opacity"), &a)
}

/// Both sides of a visual's size, each animated on its own: other movements touch only one of them.
const SIDES: [&HSTRING; 2] = [h!("Scale.X"), h!("Scale.Y")];

pub fn zoom(v: &impl Interface, from: Option<f32>, to: f32, time: Duration) -> Result<()> {
    let v: Visual = v.cast()?;
    let c = v.Compositor()?;
    let a = c.CreateScalarKeyFrameAnimation()?;
    if let Some(f) = from {
        a.InsertKeyFrame(0.0, f)?;
    }
    a.InsertKeyFrameWithEasingFunction(1.0, to, &ease(&c)?)?;
    a.SetDuration(span(time.max(Duration::from_millis(1))))?;
    SIDES.iter().try_for_each(|n| v.StartAnimation(n, &a))
}

/// Set one number of something that may be moving, at once. An animation surely takes the place of
/// the one before. A value set after stopping that one can get lost, because the compositor skips
/// what it believes to be there already and does not know where the animation has got to.
pub fn put(o: &impl Interface, name: &HSTRING, v: f32) -> Result<()> {
    let o: CompositionObject = o.cast()?;
    let a = o.Compositor()?.CreateScalarKeyFrameAnimation()?;
    a.InsertKeyFrame(0.0, v)?;
    a.InsertKeyFrame(1.0, v)?;
    a.SetDuration(span(Duration::from_millis(1)))?;
    o.StartAnimation(name, &a)
}

/// Send one number of something to a value: on a spring that starts from where it is, as fast as it
/// moves, or from `from`; without a spring at once. It sets out `after` a while.
pub fn go(o: &impl Interface, name: &HSTRING, from: Option<f32>, to: f32, on: Option<Spring>, after: Duration) -> Result<()> {
    go_at(o, name, from, to, on, after, None)
}
/// The same with a speed of its own to set out with.
pub fn go_at(o: &impl Interface, name: &HSTRING, from: Option<f32>, to: f32, on: Option<Spring>, after: Duration, speed: Option<f32>) -> Result<()> {
    let o: CompositionObject = o.cast()?;
    let c = o.Compositor()?;
    // A spring without a way to go would not even start, and leave everything as it is.
    let Some(s) = on.filter(|_| from != Some(to)) else {
        return put(&o, name, to);
    };
    let a = c.CreateSpringScalarAnimation()?;
    a.SetDampingRatio(s.zeta)?;
    a.SetPeriod(span(s.period()))?;
    a.SetFinalValue(&single(to)?)?;
    if let Some(f) = from {
        a.SetInitialValue(&single(f)?)?;
    }
    if let Some(v) = speed {
        a.SetInitialVelocity(v)?;
    }
    if !after.is_zero() {
        a.SetDelayTime(span(after))?;
        a.SetDelayBehavior(AnimationDelayBehavior::SetInitialValueBeforeDelay)?;
    }
    o.StartAnimation(name, &a)
}
pub fn scale(v: &impl Interface, from: Option<f32>, to: f32, on: Option<Spring>, after: Duration) -> Result<()> {
    SIDES.iter().try_for_each(|n| go(v, n, from, to, on, after))
}

/// Quick start, long soft landing.
pub fn ease(c: &Compositor) -> Result<CubicBezierEasingFunction> {
    c.CreateCubicBezierEasingFunction(Vector2 { X: 0.16, Y: 1.0 }, Vector2 { X: 0.3, Y: 1.0 })
}

#[cfg(test)]
mod tests;
