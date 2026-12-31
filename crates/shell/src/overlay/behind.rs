use super::*;

#[derive(Clone, Copy, Debug, PartialEq)]
struct Coat {
    haze: Option<Haze>,
    device: u64,
}

pub(super) struct Wall {
    layer: Layer,
    from: Rc<Bitmap>,
    coat: Coat,
}

fn dry<T>(have: (&Rc<T>, Coat), want: (&Rc<T>, Coat)) -> bool {
    Rc::ptr_eq(have.0, want.0) && have.1 == want.1
}

impl Overlay {
    pub(super) fn paper(&mut self, b: &Rc<Bitmap>, haze: Option<Haze>) -> Result<CompositionBrush> {
        let coat = Coat { haze, device: self.gfx.generation() };
        if let Some(w) = self.wall.as_ref().filter(|w| dry((&w.from, w.coat), (b, coat))) {
            return w.layer.brush().cast();
        }
        let settled = haze.map(|haze| {
            let mut px = b.bgra.clone();
            haze.settle(&mut px);
            Bitmap::new(b.w, b.h, px)
        });
        let layer = self.gfx.layer()?;
        let mut uploaded = false;
        layer.paint(b.w as f32, b.h as f32, 1.0, |p| uploaded = p.wallpaper(settled.as_ref().unwrap_or(b)))?;
        if !uploaded {
            return Err(windows::Win32::Foundation::E_FAIL.into());
        }
        layer.stretch()?;
        let brush = layer.brush().cast()?;
        self.wall = Some(Wall { layer, from: b.clone(), coat });
        Ok(brush)
    }
    pub fn regions(&self, now: Instant) -> crate::jobs::GlassAreas {
        use smooth_core::live::around;
        let Some(l) = self.style.liquid.filter(|_| !self.suspended && (self.side != Side::Gone || self.hide_at.is_some())) else { return [None; 2] };
        let seen = |i: Island| self.side.shows(i) || self.carriers.iter().any(|c| c.0 == i && c.1.seen(now));
        let bar = self.bar.iter().filter(|b| seen(b.0)).map(|b| &b.1.glass).chain(self.backdrops());
        let panels = [&self.pop, &self.sheet, &self.menu, &self.tip, &self.cargo].into_iter().flatten().chain(self.leaving.iter().map(|l| &l.0)).map(|s| &s.glass);
        let rects = |g: &Glass| [g.capture_rect(now), g.target().rect];
        let visible = |g: &&Glass| g.visible() || g.leaving();
        let room = (4. + l.frost * 3.) * self.scale;
        let size = (self.m.w, self.m.h);
        [around(bar.filter(visible).flat_map(rects), room, size), around(panels.filter(visible).flat_map(rects), room, size)]
    }
    pub fn patch(&mut self, at: smooth_core::live::Area, pixels: Vec<u8>) {
        let Some(wall) = self.style.wall.as_ref() else { return };
        let (x, y, w, h) = at;
        if x < 0 || y < 0 || w <= 0 || h <= 0 || x + w > wall.w as i32 || y + h > wall.h as i32 || pixels.len() != w as usize * h as usize * 4 {
            return;
        }
        let gpu = !self.glasses().any(Glass::software_lens) && smooth_compose::liquid_gpu::LiquidGpu::patch(wall, at, &pixels);
        if !gpu {
            let mut data = wall.bgra.clone();
            for (r, line) in pixels.chunks_exact(w as usize * 4).enumerate() {
                let i = ((y as usize + r) * wall.w as usize + x as usize) * 4;
                data[i..i + line.len()].copy_from_slice(line);
            }
            self.style.wall = Some(Bitmap::new(wall.w, wall.h, data));
        }
        let wall = self.style.wall.as_ref().unwrap();
        for g in self.glasses() {
            g.update_wall(wall, gpu.then_some(at));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn a_wallpaper_is_painted_again_only_for_a_reason() {
        let (one, two) = (Rc::new(1), Rc::new(1));
        let coat = Coat { haze: Some(Haze::full(true)), device: 1 };
        assert!(dry((&one, coat), (&one.clone(), coat)));
        assert!(!dry((&one, coat), (&two, coat)));
        for other in [Coat { haze: Some(Haze::full(false)), ..coat }, Coat { haze: Some(Haze::new(true, 0.1)), ..coat }, Coat { haze: None, ..coat }, Coat { device: 2, ..coat }] {
            assert!(!dry((&one, coat), (&one, other)));
        }
    }
}
