// Adapted from Smooth Light bd03031. See docs/liquid-glass.md.
use super::*;
enum Renderer {
    Gpu(Box<GpuLens>),
    Cpu(Layer),
}
pub(super) struct Lens {
    pub visual: SpriteVisual,
    renderer: Renderer,
    pub wall: Rc<Bitmap>,
    pub scale: f32,
    pub dark: bool,
    pub params: Liquid,
    canvas: Rect,
    pub last: Option<(Shape, Liquid, Rect)>,
}
impl Lens {
    pub fn new(owner: &Glass, params: Liquid, wall: Rc<Bitmap>, scale: f32, dark: bool) -> Result<Self> {
        let gpu = LiquidGpu::shared().and_then(|g| GpuLens::new(&owner.gfx.compositor, g, 4, 4).ok());
        let (visual, renderer) = if let Some(g) = gpu {
            (g.visual.clone(), Renderer::Gpu(Box::new(g)))
        } else {
            let l = owner.gfx.layer()?;
            let v = owner.gfx.compositor.CreateSpriteVisual()?;
            v.SetBrush(l.brush())?;
            (v, Renderer::Cpu(l))
        };
        // Cancel only the elastic scale inherited from the parent. The compositor
        // clips this stationary picture using the same rounded clip as the UI.
        visual.StartAnimation(h!("CenterPoint"), &owner.expr(h!("Vector3(g.px - this.Target.Offset.X, g.py - this.Target.Offset.Y, 0)"))?)?;
        visual.StartAnimation(h!("Scale"), &owner.expr(h!("Vector3(1 / Max(0.1, 1 + g.f), 1 / Max(0.1, 1 - g.f), 1)"))?)?;
        owner.backdrop.Parent()?.Children()?.InsertAbove(&visual, &owner.backdrop)?;
        Ok(Self { visual, renderer, wall, scale, dark, params, canvas: Rect::default(), last: None })
    }
}
// Give the texture room for both endpoints and spring overshoot. It must not
// resize on every frame, or sample pixels relative to the moving clip.
fn canvas(previous: Rect, current: Rect, goal: Rect, moving: bool) -> Rect {
    let left = current.x.min(goal.x);
    let top = current.y.min(goal.y);
    let right = current.right().max(goal.right());
    let bottom = current.bottom().max(goal.bottom());
    let inside = previous.x <= left && previous.y <= top && previous.right() >= right && previous.bottom() >= bottom;
    if inside && (moving || previous.w * previous.h <= 2.0 * goal.w.max(8.) * goal.h.max(8.)) {
        return previous;
    }
    let pad = |n: f32| if moving { (n * 0.095).ceil() + 5. } else { (n * 0.04).ceil() + 2. };
    let (dx, dy) = (pad(right - left), pad(bottom - top));
    rect(left.floor() - dx, top.floor() - dy, right.ceil() - left.floor() + 2. * dx, bottom.ceil() - top.floor() + 2. * dy)
}

impl Glass {
    pub fn capture_rect(&self, now: Instant) -> Rect {
        self.lens.borrow().as_ref().map(|l| l.canvas).filter(|r| r.w > 0.).unwrap_or_else(|| self.shape(now).rect)
    }

    pub fn software_lens(&self) -> bool {
        self.lens.borrow().as_ref().is_some_and(|l| matches!(l.renderer, Renderer::Cpu(_)))
    }
    pub fn tune(&self, params: Liquid) {
        if let Some(l) = self.lens.borrow_mut().as_mut() {
            l.params = params;
            l.last = None;
        }
    }
    pub fn update_wall(&self, wall: &Rc<Bitmap>, area: Option<(i32, i32, i32, i32)>) {
        if let Some(l) = self.lens.borrow_mut().as_mut() {
            if let Some((x, y, w, h)) = area {
                let r = self.target().rect;
                let pad = (l.params.frost * 3. + 4.) * l.scale;
                if !self.moving(Instant::now()) && (r.right() + pad < x as f32 || r.bottom() + pad < y as f32 || r.x - pad > (x + w) as f32 || r.y - pad > (y + h) as f32) {
                    return;
                }
            }
            l.wall = wall.clone();
            l.last = None;
        }
    }
    pub(super) fn draw_lens(&self, now: Instant) -> Option<Instant> {
        if self.bare.get() || !(self.visible() || self.leaving()) {
            return None;
        }
        let mut slot = self.lens.borrow_mut();
        let l = slot.as_mut()?;
        let moving = !self.settled(now) || !self.flex.borrow().settled(now);
        let active = moving || !self.thick.borrow().settled(now);
        let goal = self.target();
        let mut shape = if moving { self.shape(now) } else { goal };
        let next = active.then(|| now + Duration::from_millis(if matches!(l.renderer, Renderer::Cpu(_)) { 32 } else { 12 }));
        if shape.rect.w < 1. || shape.rect.h < 1. {
            return next;
        }

        let f = self.flex.borrow().value(now);
        let (ax, ay) = self.anchor.get();
        let r = shape.rect;
        shape.rect = rect(r.x - r.w * ax * f, r.y + r.h * ay * f, r.w * (1. + f), r.h * (1. - f));
        let bounds = canvas(l.canvas, shape.rect, goal.rect, moving);
        // The composition spring advances independently of swap-chain presents.
        // Soften the bevel when it would otherwise trail the clip by many pixels.
        let mut params = l.params;
        params.depth = (params.depth * self.thick.borrow().value(now)).clamp(4., 60.);
        if moving {
            let speed = self.values.borrow().iter().map(|v| v.at(now).1.abs()).fold(0.0_f32, f32::max);
            let distance = self.numbers(shape).into_iter().zip(self.numbers(goal)).map(|(x, y)| (x - y).abs()).fold(0.0_f32, f32::max);
            let k = (1. - (speed * 0.018 + distance * 0.16) / (params.depth * l.scale)).clamp(0., 1.);
            let k = k * k * (3. - 2. * k);
            params.refraction *= k;
            params.dispersion *= k;
            params.light_intensity *= k;
            params.border *= k;
            if k == 0. {
                // During a fast reveal the compositor alone uncovers the live
                // background. New desktop frames still invalidate the cache.
                params.depth = 4.;
                shape = Shape { rect: bounds, radius: 0. };
            }
        }
        let key = (shape, params, bounds);
        if l.last == Some(key) {
            return next;
        }
        let size = self.rim.Size().ok()?;
        let ov = (size.X, size.Y);
        let drawn = match &mut l.renderer {
            Renderer::Gpu(g) => g.render(&l.wall, ov, shape, bounds, &params, l.scale, l.dark),
            Renderer::Cpu(layer) => {
                let (w, h, pixels) = render_liquid_pixels(&l.wall, ov, shape, bounds, &params, l.scale, l.dark);
                layer.paint(w as f32, h as f32, 1., |p| p.raw(w, h, &pixels)).and_then(|_| layer.stretch())
            }
        };
        if drawn.is_ok() && bounds != l.canvas {
            l.visual.SetSize(Vector2 { X: bounds.w, Y: bounds.h }).ok()?;
            l.visual.SetOffset(Vector3 { X: bounds.x, Y: bounds.y, Z: 0. }).ok()?;
            l.canvas = bounds;
        }
        let ok = drawn.is_ok();
        let _ = l.visual.SetIsVisible(ok);
        let _ = self.backdrop.SetIsVisible(!ok);
        let _ = self.rim.SetIsVisible(!ok);
        l.last = ok.then_some(key);
        next
    }
}
fn meniscus_deflect(u: f32, ior: f32) -> f32 {
    let sin_a = ((1.0 - u) * 0.78).clamp(0.0, 0.78);
    let cos_a = (1.0 - sin_a * sin_a).max(0.08).sqrt();
    let sin_b = sin_a / ior;
    let cos_b = (1.0 - sin_b * sin_b).max(0.01).sqrt();
    let raw = ((sin_a / cos_a) - (sin_b / cos_b)).min(1.5);
    let smooth = (1.0 - u).powf(1.55);
    raw * smooth
}

/// Separable 3-pass box blur over a small BGRA buffer (fast approximation of Gaussian diffusion).
fn box_blur_bgra(buf: &mut [u8], w: usize, h: usize, radius: usize) {
    if w == 0 || h == 0 || radius == 0 {
        return;
    }
    let r = radius.min(w.max(h));
    let mut tmp = vec![0u8; buf.len()];
    let pass = |src: &[u8], dst: &mut [u8], n: usize, lines: usize, step: usize, line: usize| {
        let div = (2 * r + 1) as u32;
        for l in 0..lines {
            let at = |i: isize| l * line + (i.clamp(0, n as isize - 1) as usize) * step;
            for c in 0..3 {
                let mut sum: u32 = (-(r as isize)..=r as isize).map(|i| src[at(i) + c] as u32).sum();
                for i in 0..n as isize {
                    dst[at(i) + c] = (sum / div) as u8;
                    sum = sum + src[at(i + r as isize + 1) + c] as u32 - src[at(i - r as isize) + c] as u32;
                }
            }
            for i in 0..n {
                dst[l * line + i * step + 3] = 255;
            }
        }
    };
    for _ in 0..3 {
        pass(buf, &mut tmp, w, h, 4, w * 4);
        pass(&tmp, buf, h, w, w * 4, 4);
    }
}

/// Bilinear sample of RGB channels (BGRA layout) in one index calculation.
#[inline]
fn sample_rgb(buf: &[u8], w: usize, h: usize, x: f32, y: f32) -> (f32, f32, f32) {
    let fx = x.clamp(0.0, (w - 1) as f32);
    let fy = y.clamp(0.0, (h - 1) as f32);
    let x0 = fx.floor() as usize;
    let y0 = fy.floor() as usize;
    let x1 = (x0 + 1).min(w - 1);
    let y1 = (y0 + 1).min(h - 1);
    let tx = fx - x0 as f32;
    let ty = fy - y0 as f32;
    let itx = 1.0 - tx;
    let ity = 1.0 - ty;
    let w00 = itx * ity;
    let w10 = tx * ity;
    let w01 = itx * ty;
    let w11 = tx * ty;
    let i00 = (y0 * w + x0) * 4;
    let i10 = (y0 * w + x1) * 4;
    let i01 = (y1 * w + x0) * 4;
    let i11 = (y1 * w + x1) * 4;
    let b = buf[i00] as f32 * w00 + buf[i10] as f32 * w10 + buf[i01] as f32 * w01 + buf[i11] as f32 * w11;
    let g = buf[i00 + 1] as f32 * w00 + buf[i10 + 1] as f32 * w10 + buf[i01 + 1] as f32 * w01 + buf[i11 + 1] as f32 * w11;
    let r = buf[i00 + 2] as f32 * w00 + buf[i10 + 2] as f32 * w10 + buf[i01 + 2] as f32 * w01 + buf[i11 + 2] as f32 * w11;
    (r, g, b)
}

/// Exact port of Apple iOS 26's `aberrate()` triangular linear dispersion kernel from
/// `SaMaili/liquid-glass-renderer` (`shaders/background-all.frag`).
/// Weights sum to exactly `(R=1.000, G=1.000, B=1.000)` so neutral areas never gain a tint cast.
#[inline]
fn aberrate_sample(buf: &[u8], w: usize, h: usize, cx: f32, cy: f32, ox: f32, oy: f32) -> (f32, f32, f32) {
    const FWD: [f32; 3] = [1.0, 2.0 / 3.0, 1.0 / 3.0];
    const BWD: [f32; 4] = [0.0, 1.0 / 3.0, 2.0 / 3.0, 1.0];
    let (mut sr, mut sg, mut sb) = (0.0f32, 0.0f32, 0.0f32);
    for t in FWD {
        let (r, g, _) = sample_rgb(buf, w, h, cx + t * ox, cy + t * oy);
        sr += r * t;
        sg += g * (1.0 - t);
    }
    for t in BWD {
        let (_, g, b) = sample_rgb(buf, w, h, cx - t * ox, cy - t * oy);
        sg += g * (1.0 - t);
        sb += b * t;
    }
    (sr * 0.5, sg * (1.0 / 3.0), sb * 0.5)
}
fn render_liquid_pixels(src: &Bitmap, overlay: (f32, f32), shape: Shape, canvas: Rect, liq: &Liquid, scale: f32, dark: bool) -> (u32, u32, Vec<u8>) {
    let area = (canvas.w * canvas.h).max(1.);
    let res = (1_000_000. / area).sqrt().min(1.).min(1920. / canvas.w).min(1200. / canvas.h);
    let rw = ((canvas.w * res).round() as usize).max(4);
    let rh = ((canvas.h * res).round() as usize).max(4);
    let (ow, oh) = (overlay.0.max(1.0), overlay.1.max(1.0));
    let (sw, sh) = (src.w.max(1) as usize, src.h.max(1) as usize);
    let sx_scale = sw as f32 / ow;
    let sy_scale = sh as f32 / oh;

    let half_w = shape.rect.w * res * 0.5;
    let half_h = shape.rect.h * res * 0.5;
    let min_half = half_w.min(half_h).max(1.0);
    let corner = (shape.radius * res).min(min_half).max(1.0);
    let depth_px = (liq.depth * scale * res).clamp(3.0_f32.min(min_half), min_half);
    let inv_depth = 1.0 / depth_px;

    let has_frost = liq.frost > 0.01;
    // When frost > 0, cover the entire surface (including corners and center) with smooth
    // Figma/iOS Gaussian diffusion instead of mixing with muddy DWM Acrylic underneath.

    let refr_amp = (liq.refraction / 100.0) * depth_px * 1.45;
    let disp_amp = (liq.dispersion / 100.0) * 0.65;
    let disp_base = if disp_amp > 0.01 { refr_amp.max(depth_px * 0.16 * disp_amp) } else { refr_amp };
    let use_prism = disp_amp > 0.01 && disp_base > 0.05;

    // Optional aggressively downsampled Gaussian frost buffer (never ds=1!).
    // `mappedFace()` vibrancy & milky veil are pre-baked onto the tiny buffer ONCE
    // instead of running per pixel across the entire panel.
    let blur_sigma = if has_frost { liq.frost * scale * res * 0.85 } else { 0.0 };
    // Anchor the downsample grid while the optical depth changes.
    let pad = ((blur_sigma * 3.).ceil() as usize + 8).next_multiple_of(8);
    let frost_buf: Option<(Vec<u8>, usize, usize, f32)> = if has_frost {
        let ds: usize = if blur_sigma >= 12.0 {
            8
        } else if blur_sigma >= 3.0 {
            4
        } else {
            2
        };
        let ds_f = ds as f32;
        let cw = rw + pad * 2;
        let ch = rh + pad * 2;
        let dw = (cw / ds).max(4);
        let dh = (ch / ds).max(4);
        let mut buf = vec![0u8; dw * dh * 4];
        for y in 0..dh {
            let oy = canvas.y + ((y as f32 + 0.5) * ds_f - pad as f32) / res;
            let sy = oy * sy_scale;
            for x in 0..dw {
                let ox = canvas.x + ((x as f32 + 0.5) * ds_f - pad as f32) / res;
                let sx = ox * sx_scale;
                let (r, g, b) = sample_rgb(&src.bgra, sw, sh, sx, sy);
                let idx = (y * dw + x) * 4;
                buf[idx] = b.round().clamp(0.0, 255.0) as u8;
                buf[idx + 1] = g.round().clamp(0.0, 255.0) as u8;
                buf[idx + 2] = r.round().clamp(0.0, 255.0) as u8;
                buf[idx + 3] = 255;
            }
        }
        let r_ds = (blur_sigma / ds_f).round().max(1.0) as usize;
        box_blur_bgra(&mut buf, dw, dh, r_ds);
        Some((buf, dw, dh, ds_f))
    } else {
        None
    };

    // Unified sampling helper: zero-copy straight from `src` when frost == 0,
    // bilinear upsample from the pre-mapped downsampled frost buffer when frost > 0.
    let (sample_buf, sample_w, sample_h, map_origin_x, map_origin_y, map_scale_x, map_scale_y) = match &frost_buf {
        Some((buf, dw, dh, ds_f)) => (buf.as_slice(), *dw, *dh, pad as f32 / *ds_f, pad as f32 / *ds_f, 1.0 / *ds_f, 1.0 / *ds_f),
        None => (src.bgra.as_slice(), sw, sh, canvas.x * sx_scale, canvas.y * sy_scale, sx_scale / res, sy_scale / res),
    };

    let rad = liq.light_angle.to_radians();
    let (ldx, ldy) = (rad.cos(), rad.sin());
    let intensity = (liq.light_intensity / 100.0).clamp(0.0, 1.0);
    let splay = (liq.splay / 100.0).clamp(0.0, 1.0);
    let ior = 1.52;
    // Smooth corner transition width so normals never snap diagonally when depth > corner.
    let corner_blend_w = depth_px.max(corner) * 0.70;

    let mut out = vec![0u8; rw * rh * 4];
    for y in 0..rh {
        let sy = (y as f32 + 0.5) - (shape.rect.cy() - canvas.y) * res;
        let py = sy.abs();
        let qy = py - half_h + corner;
        for x in 0..rw {
            let sx = (x as f32 + 0.5) - (shape.rect.cx() - canvas.x) * res;
            let px = sx.abs();
            let qx = px - half_w + corner;
            let d = qx.max(0.0).hypot(qy.max(0.0)) + qx.max(qy).min(0.0) - corner;
            let idx = (y * rw + x) * 4;

            // Fast path for flat interior pixels well inside the bevel.
            if d < -depth_px - 3.5 || d > 0. {
                let fx = map_origin_x + x as f32 * map_scale_x;
                let fy = map_origin_y + y as f32 * map_scale_y;
                let (r, g, b) = sample_rgb(sample_buf, sample_w, sample_h, fx, fy);
                out[idx] = b.round().clamp(0.0, 255.0) as u8;
                out[idx + 1] = g.round().clamp(0.0, 255.0) as u8;
                out[idx + 2] = r.round().clamp(0.0, 255.0) as u8;
                out[idx + 3] = 255;
                continue;
            }

            // Smooth corner-wrapping outward normal (eliminates uncovered corners / 45° seams when depth > corner).
            let (gx, gy) = if qx > 0.0 || qy > 0.0 {
                let (mx, my) = (qx.max(0.0), qy.max(0.0));
                let len = mx.hypot(my).max(1e-5);
                (mx / len * sx.signum(), my / len * sy.signum())
            } else {
                let t = ((qx - qy) / corner_blend_w * 0.5 + 0.5).clamp(0.0, 1.0);
                let s = t * t * (3.0 - 2.0 * t);
                let nx = s * sx.signum();
                let ny = (1.0 - s) * sy.signum();
                let len = nx.hypot(ny).max(1e-5);
                (nx / len, ny / len)
            };

            let u = (-d * inv_depth).clamp(0.0, 1.0);
            let bevel_mask = (1.0 - u).powf(1.10);
            let deflect = meniscus_deflect(u, ior);
            let shift = deflect * refr_amp;
            let cx = map_origin_x + x as f32 * map_scale_x;
            let cy = map_origin_y + y as f32 * map_scale_y;
            let bx = cx - gx * shift * map_scale_x;
            let by = cy - gy * shift * map_scale_y;

            // Apple iOS 26 neutral-balanced chromatic aberration along the bevel normal.
            let (mut r, mut g, mut b) = if use_prism {
                let disp = deflect * disp_base * disp_amp;
                aberrate_sample(sample_buf, sample_w, sample_h, bx, by, gx * disp * map_scale_x, gy * disp * map_scale_y)
            } else {
                sample_rgb(sample_buf, sample_w, sample_h, bx, by)
            };

            if !has_frost {
                // Subtle vibrancy lift along the clear refracted bevel.
                let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                let sat = 1.0 + (if dark { 0.28 } else { 0.22 }) * bevel_mask;
                r = (luma + (r - luma) * sat).clamp(0.0, 255.0);
                g = (luma + (g - luma) * sat).clamp(0.0, 255.0);
                b = (luma + (b - luma) * sat).clamp(0.0, 255.0);
            }

            // Directional specular crescent + opposite caustic bounce + inner thickness shadow.
            let ndotl = -(gx * ldx + gy * ldy);
            let bevel_pow = bevel_mask * bevel_mask;
            let bevel_hi = ndotl.max(0.0).powi(2) * bevel_pow * intensity * (0.18 + 0.22 * splay) * 255.0;
            let bevel_opp = (-ndotl).max(0.0).powf(2.4) * bevel_pow * intensity * 0.12 * 255.0;
            let bevel_add = bevel_hi + bevel_opp;
            r = (r + bevel_add).clamp(0.0, 255.0);
            g = (g + bevel_add).clamp(0.0, 255.0);
            b = (b + bevel_add).clamp(0.0, 255.0);

            let shade_band = (1.0 - (d + 2.2).abs() / 1.8).clamp(0.0, 1.0);
            let border = (liq.border / 100.0).clamp(0.0, 1.0);
            let shade_a = shade_band * border * (if dark { 0.16 } else { 0.10 }) * (0.5 + 0.5 * ndotl.abs());
            r *= 1.0 - shade_a;
            g *= 1.0 - shade_a;
            b *= 1.0 - shade_a;

            let border_band = (1.0 - (d + 0.75).abs() / 1.05).clamp(0.0, 1.0);
            let fresnel = (1.0 - (-d).max(0.0) / 3.2).clamp(0.0, 1.0).powi(2);
            let spec = ndotl.max(0.0).powf(1.8) * intensity;
            let opp = (-ndotl).max(0.0).powf(2.2) * intensity * 0.55;
            let base_rim = (if dark { 0.18 } else { 0.26 }) * border;
            let rim_a = (border_band * (base_rim + (0.85 * spec + 0.65 * opp) * border.max(0.0)) + fresnel * 0.10 * border).clamp(0.0, 0.96);

            let pre_b = 255. * rim_a + b * (1. - rim_a);
            let pre_g = 255. * rim_a + g * (1. - rim_a);
            let pre_r = 255. * rim_a + r * (1. - rim_a);
            out[idx] = pre_b.round().clamp(0.0, 255.0) as u8;
            out[idx + 1] = pre_g.round().clamp(0.0, 255.0) as u8;
            out[idx + 2] = pre_r.round().clamp(0.0, 255.0) as u8;
            out[idx + 3] = 255;
        }
    }
    (rw as u32, rh as u32, out)
}

#[test]
fn software_lens_small_and_frosted() {
    let bmp = Bitmap::new(32, 32, [50, 160, 72, 255].repeat(32 * 32));
    for frost in [0., 24.] {
        let l = Liquid { refraction: 70., depth: 23., dispersion: 24., frost, light_angle: 0., light_intensity: 20., splay: 40., border: 9. };
        for side in [2., 64.] {
            let (w, h, data) = render_liquid_pixels(&bmp, (64., 64.), Shape { rect: rect(0., 0., side, side), radius: side / 2. }, rect(0., 0., side, side), &l, 1., true);
            assert_eq!(data.len(), (w * h * 4) as usize);
            assert!(data.iter().any(|&b| b != 0));
        }
    }
}

#[test]
fn stationary_background_while_revealing_and_retracting() {
    let pixels = (0..256 * 192).flat_map(|i| [(i % 256) as u8, (i / 256) as u8, 122, 255]).collect();
    let bmp = Bitmap::new(256, 192, pixels);
    let start = rect(84., 130., 88., 44.);
    let end = rect(32., 18., 192., 156.);
    let bounds = canvas(Rect::default(), start, end, true);
    let mut sample = None;
    let mut l = Liquid { refraction: 50., depth: 26., dispersion: 38., frost: 11.4, light_angle: -174., light_intensity: 0., splay: 42., border: 100. };
    for n in [0, 1, 3, 6, 8, 10, 11, 7, 4, 0] {
        let t = n as f32 / 10.;
        let r = rect(84. - 52. * t, 130. - 112. * t, 88. + 104. * t, 44. + 112. * t);
        assert_eq!(canvas(bounds, r, end, true), bounds);
        l.depth = 7. + 7. * t;
        let (w, _, bgra) = render_liquid_pixels(&bmp, (256., 192.), Shape { rect: r, radius: 20. }, bounds, &l, 1., true);
        assert!(bgra.as_chunks::<4>().0.iter().all(|p| p[3] == 255));
        let at = ((152. - bounds.y) as usize * w as usize + (128. - bounds.x) as usize) * 4;
        let rgb = bgra[at..at + 3].to_vec();
        assert_eq!(sample.get_or_insert(rgb.clone()), &rgb);
    }
}
