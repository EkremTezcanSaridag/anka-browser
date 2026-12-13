// Anka Browser - Sıfır Bağımlılıklı HTML5 `<canvas>` 2D Çizim Motoru (`CanvasRenderingContext2D`)
// - 2D afin dönüşüm matrisi (`translate`, `scale`, `rotate`, `setTransform`), `save`/`restore` yığını
// - Saf Rust RGBA rasterizer: döndürülebilir `fillRect`/`clearRect`/`strokeRect`, `arc`/Bézier/poligon
//   scanline `fill()`, anti-aliased kalın `stroke()`, lineer gradyanlar ve 5x7 bitmap `fillText`
// - Canlı `<canvas>` bitmap aktarımı ve saf Rust 32-bit BGRA BMP `toDataURL()` kodlayıcı

use std::collections::BTreeMap;

use crate::JsValue;

const MAX_CANVAS_DIM: u32 = 2048;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CanvasRgba {
    pub r: u8,
    pub g: u8,
    pub b: u8,
    pub a: u8,
}

impl CanvasRgba {
    pub const fn new(r: u8, g: u8, b: u8, a: u8) -> Self {
        Self { r, g, b, a }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum CanvasPaint {
    Color(CanvasRgba),
    LinearGradient {
        x0: f64,
        y0: f64,
        x1: f64,
        y1: f64,
        stops: Vec<(f64, CanvasRgba)>,
    },
}

impl CanvasPaint {
    fn sample(&self, px: f64, py: f64) -> CanvasRgba {
        match self {
            Self::Color(c) => *c,
            Self::LinearGradient {
                x0,
                y0,
                x1,
                y1,
                stops,
            } => {
                if stops.is_empty() {
                    return CanvasRgba::new(0, 0, 0, 255);
                }
                if stops.len() == 1 {
                    return stops[0].1;
                }
                let dx = x1 - x0;
                let dy = y1 - y0;
                let len2 = dx * dx + dy * dy;
                let t = if len2 <= 1e-6 {
                    0.0
                } else {
                    (((px - x0) * dx + (py - y0) * dy) / len2).clamp(0.0, 1.0)
                };
                if t <= stops[0].0 {
                    return stops[0].1;
                }
                for w in stops.windows(2) {
                    let (t0, c0) = w[0];
                    let (t1, c1) = w[1];
                    if t <= t1 {
                        let span = (t1 - t0).max(1e-6);
                        let f = ((t - t0) / span).clamp(0.0, 1.0);
                        let lerp = |a: u8, b: u8| -> u8 {
                            (a as f64 + (b as f64 - a as f64) * f)
                                .round()
                                .clamp(0.0, 255.0) as u8
                        };
                        return CanvasRgba::new(
                            lerp(c0.r, c1.r),
                            lerp(c0.g, c1.g),
                            lerp(c0.b, c1.b),
                            lerp(c0.a, c1.a),
                        );
                    }
                }
                stops.last().unwrap().1
            }
        }
    }
}

#[derive(Debug, Clone)]
pub struct CanvasDrawState {
    pub fill_paint: CanvasPaint,
    pub stroke_paint: CanvasPaint,
    pub line_width: f64,
    pub global_alpha: f64,
    pub font_px: f64,
    pub text_align: String,
    /// `[a, b, c, d, e, f]`: x' = a*x + c*y + e, y' = b*x + d*y + f
    pub transform: [f64; 6],
}

impl Default for CanvasDrawState {
    fn default() -> Self {
        Self {
            fill_paint: CanvasPaint::Color(CanvasRgba::new(0, 0, 0, 255)),
            stroke_paint: CanvasPaint::Color(CanvasRgba::new(0, 0, 0, 255)),
            line_width: 1.0,
            global_alpha: 1.0,
            font_px: 12.0,
            text_align: "left".to_string(),
            transform: [1.0, 0.0, 0.0, 1.0, 0.0, 0.0],
        }
    }
}

#[derive(Debug, Clone)]
struct Subpath {
    points: Vec<(f64, f64)>,
    closed: bool,
}

#[derive(Debug, Clone)]
pub struct CanvasSurface {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
    pub state: CanvasDrawState,
    stack: Vec<CanvasDrawState>,
    subpaths: Vec<Subpath>,
    pub revision: u64,
}

impl CanvasSurface {
    pub fn new(width: u32, height: u32) -> Self {
        let w = width.clamp(1, MAX_CANVAS_DIM);
        let h = height.clamp(1, MAX_CANVAS_DIM);
        Self {
            width: w,
            height: h,
            rgba: vec![0u8; (w as usize) * (h as usize) * 4],
            state: CanvasDrawState::default(),
            stack: Vec::new(),
            subpaths: Vec::new(),
            revision: 0,
        }
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        let w = width.clamp(1, MAX_CANVAS_DIM);
        let h = height.clamp(1, MAX_CANVAS_DIM);
        self.width = w;
        self.height = h;
        self.rgba = vec![0u8; (w as usize) * (h as usize) * 4];
        self.state = CanvasDrawState::default();
        self.stack.clear();
        self.subpaths.clear();
        self.revision += 1;
    }

    fn transform_pt(&self, x: f64, y: f64) -> (f64, f64) {
        let [a, b, c, d, e, f] = self.state.transform;
        (a * x + c * y + e, b * x + d * y + f)
    }

    fn multiply_transform(&mut self, m: [f64; 6]) {
        let [a1, b1, c1, d1, e1, f1] = self.state.transform;
        let [a2, b2, c2, d2, e2, f2] = m;
        self.state.transform = [
            a1 * a2 + c1 * b2,
            b1 * a2 + d1 * b2,
            a1 * c2 + c1 * d2,
            b1 * c2 + d1 * d2,
            a1 * e2 + c1 * f2 + e1,
            b1 * e2 + d1 * f2 + f1,
        ];
    }

    pub fn save(&mut self) {
        if self.stack.len() < 64 {
            self.stack.push(self.state.clone());
        }
    }

    pub fn restore(&mut self) {
        if let Some(prev) = self.stack.pop() {
            self.state = prev;
        }
    }

    pub fn translate(&mut self, tx: f64, ty: f64) {
        self.multiply_transform([1.0, 0.0, 0.0, 1.0, tx, ty]);
    }

    pub fn scale(&mut self, sx: f64, sy: f64) {
        self.multiply_transform([sx, 0.0, 0.0, sy, 0.0, 0.0]);
    }

    pub fn rotate(&mut self, angle: f64) {
        let (s, c) = angle.sin_cos();
        self.multiply_transform([c, s, -s, c, 0.0, 0.0]);
    }

    pub fn set_transform(&mut self, a: f64, b: f64, c: f64, d: f64, e: f64, f: f64) {
        self.state.transform = [a, b, c, d, e, f];
    }

    pub fn reset_transform(&mut self) {
        self.state.transform = [1.0, 0.0, 0.0, 1.0, 0.0, 0.0];
    }

    fn blend_pixel(&mut self, px: i32, py: i32, src: CanvasRgba, extra_alpha: f64) {
        if px < 0 || py < 0 || px >= self.width as i32 || py >= self.height as i32 {
            return;
        }
        let eff_a = ((src.a as f64 / 255.0) * self.state.global_alpha * extra_alpha).clamp(0.0, 1.0);
        if eff_a <= 0.0 {
            return;
        }
        let idx = ((py as usize) * (self.width as usize) + (px as usize)) * 4;
        let dst_r = self.rgba[idx] as f64 / 255.0;
        let dst_g = self.rgba[idx + 1] as f64 / 255.0;
        let dst_b = self.rgba[idx + 2] as f64 / 255.0;
        let dst_a = self.rgba[idx + 3] as f64 / 255.0;

        let src_r = src.r as f64 / 255.0;
        let src_g = src.g as f64 / 255.0;
        let src_b = src.b as f64 / 255.0;

        let out_a = eff_a + dst_a * (1.0 - eff_a);
        if out_a <= 1e-6 {
            self.rgba[idx..idx + 4].fill(0);
            return;
        }
        let out_r = (src_r * eff_a + dst_r * dst_a * (1.0 - eff_a)) / out_a;
        let out_g = (src_g * eff_a + dst_g * dst_a * (1.0 - eff_a)) / out_a;
        let out_b = (src_b * eff_a + dst_b * dst_a * (1.0 - eff_a)) / out_a;
        self.rgba[idx] = (out_r * 255.0).round().clamp(0.0, 255.0) as u8;
        self.rgba[idx + 1] = (out_g * 255.0).round().clamp(0.0, 255.0) as u8;
        self.rgba[idx + 2] = (out_b * 255.0).round().clamp(0.0, 255.0) as u8;
        self.rgba[idx + 3] = (out_a * 255.0).round().clamp(0.0, 255.0) as u8;
    }

    pub fn begin_path(&mut self) {
        self.subpaths.clear();
    }

    pub fn move_to(&mut self, x: f64, y: f64) {
        let p = self.transform_pt(x, y);
        self.subpaths.push(Subpath {
            points: vec![p],
            closed: false,
        });
    }

    pub fn line_to(&mut self, x: f64, y: f64) {
        let p = self.transform_pt(x, y);
        if let Some(sp) = self.subpaths.last_mut() {
            sp.points.push(p);
        } else {
            self.subpaths.push(Subpath {
                points: vec![p],
                closed: false,
            });
        }
    }

    pub fn close_path(&mut self) {
        if let Some(sp) = self.subpaths.last_mut()
            && !sp.points.is_empty()
        {
            sp.closed = true;
        }
    }

    pub fn rect(&mut self, x: f64, y: f64, w: f64, h: f64) {
        let p0 = self.transform_pt(x, y);
        let p1 = self.transform_pt(x + w, y);
        let p2 = self.transform_pt(x + w, y + h);
        let p3 = self.transform_pt(x, y + h);
        self.subpaths.push(Subpath {
            points: vec![p0, p1, p2, p3],
            closed: true,
        });
    }

    fn normalize_arc_sweep(start_angle: f64, end_angle: f64, ccw: bool) -> f64 {
        let tau = std::f64::consts::PI * 2.0;
        let mut sweep = end_angle - start_angle;
        if ccw {
            if sweep >= 0.0 {
                sweep = (sweep % tau) - tau;
                if sweep.abs() < 1e-6 && (end_angle - start_angle).abs() >= tau - 1e-6 {
                    sweep = -tau;
                }
            } else if sweep < -tau {
                sweep = -tau;
            }
        } else if sweep <= 0.0 {
            sweep = (sweep % tau) + tau;
            if sweep.abs() < 1e-6 && (end_angle - start_angle).abs() >= tau - 1e-6 {
                sweep = tau;
            }
        } else if sweep > tau {
            sweep = tau;
        }
        sweep
    }

    pub fn arc(
        &mut self,
        cx: f64,
        cy: f64,
        r: f64,
        start_angle: f64,
        end_angle: f64,
        ccw: bool,
    ) {
        if r < 0.0 {
            return;
        }
        let sweep = Self::normalize_arc_sweep(start_angle, end_angle, ccw);
        let steps = ((sweep.abs() * r.max(8.0) / 2.5).ceil() as usize).clamp(16, 128);
        let first = self.transform_pt(cx + r * start_angle.cos(), cy + r * start_angle.sin());
        if let Some(sp) = self.subpaths.last_mut() {
            sp.points.push(first);
        } else {
            self.subpaths.push(Subpath {
                points: vec![first],
                closed: false,
            });
        }
        for i in 1..=steps {
            let a = start_angle + sweep * (i as f64 / steps as f64);
            let p = self.transform_pt(cx + r * a.cos(), cy + r * a.sin());
            if let Some(sp) = self.subpaths.last_mut() {
                sp.points.push(p);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn ellipse(
        &mut self,
        cx: f64,
        cy: f64,
        rx: f64,
        ry: f64,
        rotation: f64,
        start_angle: f64,
        end_angle: f64,
        ccw: bool,
    ) {
        if rx < 0.0 || ry < 0.0 {
            return;
        }
        let sweep = Self::normalize_arc_sweep(start_angle, end_angle, ccw);
        let r_max = rx.max(ry).max(8.0);
        let steps = ((sweep.abs() * r_max / 2.5).ceil() as usize).clamp(16, 128);
        let (sr, cr) = rotation.sin_cos();
        let ellipse_pt = |a: f64| -> (f64, f64) {
            let (sa, ca) = a.sin_cos();
            let lx = rx * ca;
            let ly = ry * sa;
            (cx + lx * cr - ly * sr, cy + lx * sr + ly * cr)
        };
        let (fx, fy) = ellipse_pt(start_angle);
        let first = self.transform_pt(fx, fy);
        if let Some(sp) = self.subpaths.last_mut() {
            sp.points.push(first);
        } else {
            self.subpaths.push(Subpath {
                points: vec![first],
                closed: false,
            });
        }
        for i in 1..=steps {
            let a = start_angle + sweep * (i as f64 / steps as f64);
            let (px, py) = ellipse_pt(a);
            let p = self.transform_pt(px, py);
            if let Some(sp) = self.subpaths.last_mut() {
                sp.points.push(p);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn draw_rgba_image(
        &mut self,
        src_w: u32,
        src_h: u32,
        src_rgba: &[u8],
        sx: f64,
        sy: f64,
        sw: f64,
        sh: f64,
        dx: f64,
        dy: f64,
        dw: f64,
        dh: f64,
    ) {
        if src_w == 0
            || src_h == 0
            || src_rgba.len() < (src_w as usize) * (src_h as usize) * 4
            || dw.abs() <= 1e-6
            || dh.abs() <= 1e-6
            || sw.abs() <= 1e-6
            || sh.abs() <= 1e-6
        {
            return;
        }
        let [a, b, c, d, e, f] = self.state.transform;
        let det = a * d - b * c;
        if det.abs() <= 1e-9 {
            return;
        }
        let corners = [
            self.transform_pt(dx, dy),
            self.transform_pt(dx + dw, dy),
            self.transform_pt(dx + dw, dy + dh),
            self.transform_pt(dx, dy + dh),
        ];
        let min_x = corners
            .iter()
            .map(|p| p.0.floor() as i32)
            .min()
            .unwrap_or(0)
            .max(0);
        let max_x = corners
            .iter()
            .map(|p| p.0.ceil() as i32)
            .max()
            .unwrap_or(0)
            .min(self.width as i32 - 1);
        let min_y = corners
            .iter()
            .map(|p| p.1.floor() as i32)
            .min()
            .unwrap_or(0)
            .max(0);
        let max_y = corners
            .iter()
            .map(|p| p.1.ceil() as i32)
            .max()
            .unwrap_or(0)
            .min(self.height as i32 - 1);
        if min_x > max_x || min_y > max_y {
            return;
        }

        for py in min_y..=max_y {
            let py_c = py as f64 + 0.5;
            for px in min_x..=max_x {
                let px_c = px as f64 + 0.5;
                let tx = px_c - e;
                let ty = py_c - f;
                let lx = (d * tx - c * ty) / det;
                let ly = (a * ty - b * tx) / det;
                let u = (lx - dx) / dw;
                let v = (ly - dy) / dh;
                if (0.0..1.0).contains(&u) && (0.0..1.0).contains(&v) {
                    let ix = (sx + u * sw).floor().clamp(0.0, (src_w - 1) as f64) as usize;
                    let iy = (sy + v * sh).floor().clamp(0.0, (src_h - 1) as f64) as usize;
                    let idx = (iy * (src_w as usize) + ix) * 4;
                    let col = CanvasRgba::new(
                        src_rgba[idx],
                        src_rgba[idx + 1],
                        src_rgba[idx + 2],
                        src_rgba[idx + 3],
                    );
                    self.blend_pixel(px, py, col, 1.0);
                }
            }
        }
        self.revision += 1;
    }

    pub fn quadratic_curve_to(&mut self, cpx: f64, cpy: f64, x: f64, y: f64) {
        let p_end = self.transform_pt(x, y);
        let p_ctrl = self.transform_pt(cpx, cpy);
        let p0 = self
            .subpaths
            .last()
            .and_then(|sp| sp.points.last().copied())
            .unwrap_or(p_ctrl);
        if self.subpaths.is_empty() {
            self.subpaths.push(Subpath {
                points: vec![p0],
                closed: false,
            });
        }
        let steps = 18;
        if let Some(sp) = self.subpaths.last_mut() {
            for i in 1..=steps {
                let t = i as f64 / steps as f64;
                let u = 1.0 - t;
                let qx = u * u * p0.0 + 2.0 * u * t * p_ctrl.0 + t * t * p_end.0;
                let qy = u * u * p0.1 + 2.0 * u * t * p_ctrl.1 + t * t * p_end.1;
                sp.points.push((qx, qy));
            }
        }
    }

    fn fill_polygon_list(&mut self, polys: &[Vec<(f64, f64)>], paint: &CanvasPaint) {
        let mut min_y = i32::MAX;
        let mut max_y = i32::MIN;
        for poly in polys {
            for &(_, py) in poly {
                min_y = min_y.min(py.floor() as i32);
                max_y = max_y.max(py.ceil() as i32);
            }
        }
        let y0 = min_y.max(0);
        let y1 = max_y.min(self.height as i32 - 1);
        if y0 > y1 {
            return;
        }

        let mut xs: Vec<f64> = Vec::new();
        for y in y0..=y1 {
            let scan_y = y as f64 + 0.5;
            xs.clear();
            for poly in polys {
                if poly.len() < 3 {
                    continue;
                }
                let n = poly.len();
                for i in 0..n {
                    let (ax, ay) = poly[i];
                    let (bx, by) = poly[(i + 1) % n];
                    if (ay <= scan_y && by > scan_y) || (by <= scan_y && ay > scan_y) {
                        let ix = ax + (scan_y - ay) * (bx - ax) / (by - ay);
                        xs.push(ix);
                    }
                }
            }
            xs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            for pair in xs.as_chunks::<2>().0 {
                let x_start = (pair[0].floor() as i32).max(0);
                let x_end = (pair[1].ceil() as i32).min(self.width as i32 - 1);
                for x in x_start..=x_end {
                    let cx = x as f64 + 0.5;
                    if cx >= pair[0] && cx <= pair[1] {
                        let c = paint.sample(cx, scan_y);
                        self.blend_pixel(x, y, c, 1.0);
                    }
                }
            }
        }
    }

    fn stroke_segment(&mut self, p0: (f64, f64), p1: (f64, f64), width: f64, paint: &CanvasPaint) {
        let half_w = (width.max(0.5)) * 0.5;
        let pad = (half_w + 1.5).ceil() as i32;
        let min_x = (p0.0.min(p1.0).floor() as i32 - pad).max(0);
        let max_x = (p0.0.max(p1.0).ceil() as i32 + pad).min(self.width as i32 - 1);
        let min_y = (p0.1.min(p1.1).floor() as i32 - pad).max(0);
        let max_y = (p0.1.max(p1.1).ceil() as i32 + pad).min(self.height as i32 - 1);
        let dx = p1.0 - p0.0;
        let dy = p1.1 - p0.1;
        let len2 = dx * dx + dy * dy;

        for y in min_y..=max_y {
            let py = y as f64 + 0.5;
            for x in min_x..=max_x {
                let px = x as f64 + 0.5;
                let t = if len2 <= 1e-8 {
                    0.0
                } else {
                    (((px - p0.0) * dx + (py - p0.1) * dy) / len2).clamp(0.0, 1.0)
                };
                let proj_x = p0.0 + t * dx;
                let proj_y = p0.1 + t * dy;
                let dist = ((px - proj_x).powi(2) + (py - proj_y).powi(2)).sqrt();
                if dist <= half_w + 0.5 {
                    let coverage = (half_w + 0.5 - dist).clamp(0.0, 1.0);
                    let c = paint.sample(px, py);
                    self.blend_pixel(x, y, c, coverage);
                }
            }
        }
    }

    pub fn fill_rect(&mut self, x: f64, y: f64, w: f64, h: f64) {
        let p0 = self.transform_pt(x, y);
        let p1 = self.transform_pt(x + w, y);
        let p2 = self.transform_pt(x + w, y + h);
        let p3 = self.transform_pt(x, y + h);
        let paint = self.state.fill_paint.clone();
        self.fill_polygon_list(&[vec![p0, p1, p2, p3]], &paint);
        self.revision += 1;
    }

    pub fn stroke_rect(&mut self, x: f64, y: f64, w: f64, h: f64) {
        let p0 = self.transform_pt(x, y);
        let p1 = self.transform_pt(x + w, y);
        let p2 = self.transform_pt(x + w, y + h);
        let p3 = self.transform_pt(x, y + h);
        let paint = self.state.stroke_paint.clone();
        let lw = self.state.line_width;
        self.stroke_segment(p0, p1, lw, &paint);
        self.stroke_segment(p1, p2, lw, &paint);
        self.stroke_segment(p2, p3, lw, &paint);
        self.stroke_segment(p3, p0, lw, &paint);
        self.revision += 1;
    }

    pub fn clear_rect(&mut self, x: f64, y: f64, w: f64, h: f64) {
        let pts = [
            self.transform_pt(x, y),
            self.transform_pt(x + w, y),
            self.transform_pt(x + w, y + h),
            self.transform_pt(x, y + h),
        ];
        let mut min_y = i32::MAX;
        let mut max_y = i32::MIN;
        for &(_, py) in &pts {
            min_y = min_y.min(py.floor() as i32);
            max_y = max_y.max(py.ceil() as i32);
        }
        let y0 = min_y.max(0);
        let y1 = max_y.min(self.height as i32 - 1);
        for yy in y0..=y1 {
            let scan_y = yy as f64 + 0.5;
            let mut xs = Vec::new();
            for i in 0..4 {
                let (ax, ay) = pts[i];
                let (bx, by) = pts[(i + 1) % 4];
                if (ay <= scan_y && by > scan_y) || (by <= scan_y && ay > scan_y) {
                    xs.push(ax + (scan_y - ay) * (bx - ax) / (by - ay));
                }
            }
            xs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
            for pair in xs.as_chunks::<2>().0 {
                let xs_i = (pair[0].floor() as i32).max(0);
                let xe_i = (pair[1].ceil() as i32).min(self.width as i32 - 1);
                for xx in xs_i..=xe_i {
                    let cx = xx as f64 + 0.5;
                    if cx >= pair[0] && cx <= pair[1] {
                        let idx = ((yy as usize) * (self.width as usize) + (xx as usize)) * 4;
                        self.rgba[idx..idx + 4].fill(0);
                    }
                }
            }
        }
        self.revision += 1;
    }

    pub fn fill(&mut self) {
        let polys: Vec<Vec<(f64, f64)>> = self
            .subpaths
            .iter()
            .filter(|sp| sp.points.len() >= 3)
            .map(|sp| sp.points.clone())
            .collect();
        let paint = self.state.fill_paint.clone();
        self.fill_polygon_list(&polys, &paint);
        self.revision += 1;
    }

    pub fn stroke(&mut self) {
        let subpaths = self.subpaths.clone();
        let paint = self.state.stroke_paint.clone();
        let lw = self.state.line_width;
        for sp in &subpaths {
            if sp.points.len() < 2 {
                continue;
            }
            for w in sp.points.windows(2) {
                self.stroke_segment(w[0], w[1], lw, &paint);
            }
            if sp.closed {
                self.stroke_segment(*sp.points.last().unwrap(), sp.points[0], lw, &paint);
            }
        }
        self.revision += 1;
    }

    pub fn draw_text(&mut self, text: &str, x: f64, y: f64, is_fill: bool) {
        if text.is_empty() {
            return;
        }
        let scale = (self.state.font_px / 7.0).clamp(1.0, 12.0);
        let glyph_w = 5.0 * scale;
        let advance = 6.0 * scale;
        let chars: Vec<char> = text.chars().collect();
        let total_w = (chars.len() as f64) * advance - scale;
        let start_x = match self.state.text_align.as_str() {
            "center" => x - total_w * 0.5,
            "right" | "end" => x - total_w,
            _ => x,
        };
        let top_y = y - 6.0 * scale;
        let paint = if is_fill {
            self.state.fill_paint.clone()
        } else {
            self.state.stroke_paint.clone()
        };
        for (ci, ch) in chars.into_iter().enumerate() {
            let cols = glyph_5x7(ch);
            let gx = start_x + (ci as f64) * advance;
            for (col_idx, &bits) in cols.iter().enumerate() {
                for row_idx in 0..7 {
                    if (bits & (1 << row_idx)) != 0 {
                        let rx = gx + (col_idx as f64) * (glyph_w / 5.0);
                        let ry = top_y + (row_idx as f64) * scale;
                        let p0 = self.transform_pt(rx, ry);
                        let p1 = self.transform_pt(rx + scale, ry);
                        let p2 = self.transform_pt(rx + scale, ry + scale);
                        let p3 = self.transform_pt(rx, ry + scale);
                        self.fill_polygon_list(&[vec![p0, p1, p2, p3]], &paint);
                    }
                }
            }
        }
        self.revision += 1;
    }

    /// 32-bit BGRA BMP kodlaması + `data:image/bmp;base64,...` üretir.
    pub fn to_bmp_bytes(&self) -> Vec<u8> {
        let w = self.width as usize;
        let h = self.height as usize;
        let row_bytes = w * 4;
        let pixel_bytes = row_bytes * h;
        let file_size = (54 + pixel_bytes) as u32;
        let mut out = Vec::with_capacity(54 + pixel_bytes);
        out.extend_from_slice(b"BM");
        out.extend_from_slice(&file_size.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&54u32.to_le_bytes());
        out.extend_from_slice(&40u32.to_le_bytes());
        out.extend_from_slice(&(self.width as i32).to_le_bytes());
        out.extend_from_slice(&(self.height as i32).to_le_bytes()); // bottom-up
        out.extend_from_slice(&1u16.to_le_bytes());
        out.extend_from_slice(&32u16.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&(pixel_bytes as u32).to_le_bytes());
        out.extend_from_slice(&2835u32.to_le_bytes());
        out.extend_from_slice(&2835u32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());

        for y in (0..h).rev() {
            let row = &self.rgba[y * row_bytes..(y + 1) * row_bytes];
            for px in row.as_chunks::<4>().0 {
                // RGBA -> BGRA
                out.push(px[2]);
                out.push(px[1]);
                out.push(px[0]);
                out.push(px[3]);
            }
        }
        out
    }

    pub fn to_data_url(&self) -> String {
        let bmp = self.to_bmp_bytes();
        format!("data:image/bmp;base64,{}", base64_encode(&bmp))
    }
}

fn base64_encode(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = *chunk.get(1).unwrap_or(&0) as u32;
        let b2 = *chunk.get(2).unwrap_or(&0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((n >> 18) & 0x3f) as usize] as char);
        out.push(TABLE[((n >> 12) & 0x3f) as usize] as char);
        out.push(if chunk.len() > 1 {
            TABLE[((n >> 6) & 0x3f) as usize] as char
        } else {
            '='
        });
        out.push(if chunk.len() > 2 {
            TABLE[(n & 0x3f) as usize] as char
        } else {
            '='
        });
    }
    out
}

pub fn parse_canvas_color(raw: &str) -> Option<CanvasRgba> {
    let s = raw.trim().to_ascii_lowercase();
    if let Some(hex) = s.strip_prefix('#') {
        if hex.len() == 6 {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            return Some(CanvasRgba::new(r, g, b, 255));
        }
        if hex.len() == 8 {
            let r = u8::from_str_radix(&hex[0..2], 16).ok()?;
            let g = u8::from_str_radix(&hex[2..4], 16).ok()?;
            let b = u8::from_str_radix(&hex[4..6], 16).ok()?;
            let a = u8::from_str_radix(&hex[6..8], 16).ok()?;
            return Some(CanvasRgba::new(r, g, b, a));
        }
        if hex.len() == 3 {
            let r = u8::from_str_radix(&hex[0..1], 16).ok()? * 17;
            let g = u8::from_str_radix(&hex[1..2], 16).ok()? * 17;
            let b = u8::from_str_radix(&hex[2..3], 16).ok()? * 17;
            return Some(CanvasRgba::new(r, g, b, 255));
        }
    }
    if let Some(inner) = s.strip_prefix("rgba(").and_then(|v| v.strip_suffix(')')) {
        let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
        if parts.len() == 4 {
            let r = parts[0].parse::<f64>().ok()?.round().clamp(0.0, 255.0) as u8;
            let g = parts[1].parse::<f64>().ok()?.round().clamp(0.0, 255.0) as u8;
            let b = parts[2].parse::<f64>().ok()?.round().clamp(0.0, 255.0) as u8;
            let a_f = parts[3].parse::<f64>().ok()?.clamp(0.0, 1.0);
            return Some(CanvasRgba::new(r, g, b, (a_f * 255.0).round() as u8));
        }
    }
    if let Some(inner) = s.strip_prefix("rgb(").and_then(|v| v.strip_suffix(')')) {
        let parts: Vec<&str> = inner.split(',').map(str::trim).collect();
        if parts.len() == 3 {
            let r = parts[0].parse::<f64>().ok()?.round().clamp(0.0, 255.0) as u8;
            let g = parts[1].parse::<f64>().ok()?.round().clamp(0.0, 255.0) as u8;
            let b = parts[2].parse::<f64>().ok()?.round().clamp(0.0, 255.0) as u8;
            return Some(CanvasRgba::new(r, g, b, 255));
        }
    }
    match s.as_str() {
        "black" => Some(CanvasRgba::new(0, 0, 0, 255)),
        "white" => Some(CanvasRgba::new(255, 255, 255, 255)),
        "red" => Some(CanvasRgba::new(239, 68, 68, 255)),
        "green" => Some(CanvasRgba::new(22, 163, 74, 255)),
        "blue" => Some(CanvasRgba::new(37, 99, 235, 255)),
        "yellow" => Some(CanvasRgba::new(234, 179, 8, 255)),
        "orange" => Some(CanvasRgba::new(249, 115, 22, 255)),
        "purple" => Some(CanvasRgba::new(147, 51, 234, 255)),
        "cyan" | "aqua" => Some(CanvasRgba::new(6, 182, 212, 255)),
        "gray" | "grey" => Some(CanvasRgba::new(100, 116, 139, 255)),
        "transparent" => Some(CanvasRgba::new(0, 0, 0, 0)),
        _ => None,
    }
}

pub fn parse_css_font_px(font: &str) -> Option<f64> {
    for tok in font.split_whitespace() {
        if let Some(num) = tok.strip_suffix("px")
            && let Ok(v) = num.parse::<f64>()
        {
            return Some(v.clamp(5.0, 96.0));
        }
    }
    None
}

pub fn build_canvas_context_js(canon_ref: &str, width: u32, height: u32) -> JsValue {
    let mut canvas_ref_obj = BTreeMap::new();
    canvas_ref_obj.insert("width".to_string(), JsValue::Number(width as f64));
    canvas_ref_obj.insert("height".to_string(), JsValue::Number(height as f64));

    let mut ctx = BTreeMap::new();
    ctx.insert(
        "__canvas2d_ref".to_string(),
        JsValue::Str(canon_ref.to_string()),
    );
    ctx.insert(
        "fillStyle".to_string(),
        JsValue::Str("#000000".to_string()),
    );
    ctx.insert(
        "strokeStyle".to_string(),
        JsValue::Str("#000000".to_string()),
    );
    ctx.insert("lineWidth".to_string(), JsValue::Number(1.0));
    ctx.insert("globalAlpha".to_string(), JsValue::Number(1.0));
    ctx.insert(
        "font".to_string(),
        JsValue::Str("12px sans-serif".to_string()),
    );
    ctx.insert("textAlign".to_string(), JsValue::Str("left".to_string()));
    ctx.insert("canvas".to_string(), JsValue::Object(canvas_ref_obj));
    JsValue::Object(ctx)
}

/// 5x7 saf Rust bitmap yazı tipi sütunları (her sütun alt-üç 7 bit = satır 0..6):
fn glyph_5x7(ch: char) -> [u8; 5] {
    let mapped = match ch {
        'ç' | 'Ç' => 'C',
        'ğ' | 'Ğ' => 'G',
        'ı' | 'İ' => 'I',
        'ö' | 'Ö' => 'O',
        'ş' | 'Ş' => 'S',
        'ü' | 'Ü' => 'U',
        _ => ch,
    };
    match mapped {
        ' ' => [0x00, 0x00, 0x00, 0x00, 0x00],
        '!' => [0x00, 0x00, 0x5f, 0x00, 0x00],
        '"' => [0x00, 0x07, 0x00, 0x07, 0x00],
        '#' => [0x14, 0x7f, 0x14, 0x7f, 0x14],
        '$' => [0x24, 0x2a, 0x7f, 0x2a, 0x12],
        '%' => [0x23, 0x13, 0x08, 0x64, 0x62],
        '&' => [0x36, 0x49, 0x55, 0x22, 0x50],
        '\'' => [0x00, 0x05, 0x03, 0x00, 0x00],
        '(' => [0x00, 0x1c, 0x22, 0x41, 0x00],
        ')' => [0x00, 0x41, 0x22, 0x1c, 0x00],
        '*' => [0x14, 0x08, 0x3e, 0x08, 0x14],
        '+' => [0x08, 0x08, 0x3e, 0x08, 0x08],
        ',' => [0x00, 0x50, 0x30, 0x00, 0x00],
        '-' => [0x08, 0x08, 0x08, 0x08, 0x08],
        '.' => [0x00, 0x60, 0x60, 0x00, 0x00],
        '/' => [0x20, 0x10, 0x08, 0x04, 0x02],
        '0' => [0x3e, 0x51, 0x49, 0x45, 0x3e],
        '1' => [0x00, 0x42, 0x7f, 0x40, 0x00],
        '2' => [0x42, 0x61, 0x51, 0x49, 0x46],
        '3' => [0x21, 0x41, 0x45, 0x4b, 0x31],
        '4' => [0x18, 0x14, 0x12, 0x7f, 0x10],
        '5' => [0x27, 0x45, 0x45, 0x45, 0x39],
        '6' => [0x3c, 0x4a, 0x49, 0x49, 0x30],
        '7' => [0x01, 0x71, 0x09, 0x05, 0x03],
        '8' => [0x36, 0x49, 0x49, 0x49, 0x36],
        '9' => [0x06, 0x49, 0x49, 0x29, 0x1e],
        ':' => [0x00, 0x36, 0x36, 0x00, 0x00],
        ';' => [0x00, 0x56, 0x36, 0x00, 0x00],
        '<' => [0x08, 0x14, 0x22, 0x41, 0x00],
        '=' => [0x14, 0x14, 0x14, 0x14, 0x14],
        '>' => [0x00, 0x41, 0x22, 0x14, 0x08],
        '?' => [0x02, 0x01, 0x51, 0x09, 0x06],
        '@' => [0x32, 0x49, 0x79, 0x41, 0x3e],
        'A' => [0x7e, 0x11, 0x11, 0x11, 0x7e],
        'B' => [0x7f, 0x49, 0x49, 0x49, 0x36],
        'C' => [0x3e, 0x41, 0x41, 0x41, 0x22],
        'D' => [0x7f, 0x41, 0x41, 0x22, 0x1c],
        'E' => [0x7f, 0x49, 0x49, 0x49, 0x41],
        'F' => [0x7f, 0x09, 0x09, 0x09, 0x01],
        'G' => [0x3e, 0x41, 0x49, 0x49, 0x7a],
        'H' => [0x7f, 0x08, 0x08, 0x08, 0x7f],
        'I' => [0x00, 0x41, 0x7f, 0x41, 0x00],
        'J' => [0x20, 0x40, 0x41, 0x3f, 0x01],
        'K' => [0x7f, 0x08, 0x14, 0x22, 0x41],
        'L' => [0x7f, 0x40, 0x40, 0x40, 0x40],
        'M' => [0x7f, 0x02, 0x0c, 0x02, 0x7f],
        'N' => [0x7f, 0x04, 0x08, 0x10, 0x7f],
        'O' => [0x3e, 0x41, 0x41, 0x41, 0x3e],
        'P' => [0x7f, 0x09, 0x09, 0x09, 0x06],
        'Q' => [0x3e, 0x41, 0x51, 0x21, 0x5e],
        'R' => [0x7f, 0x09, 0x19, 0x29, 0x46],
        'S' => [0x46, 0x49, 0x49, 0x49, 0x31],
        'T' => [0x01, 0x01, 0x7f, 0x01, 0x01],
        'U' => [0x3f, 0x40, 0x40, 0x40, 0x3f],
        'V' => [0x1f, 0x20, 0x40, 0x20, 0x1f],
        'W' => [0x3f, 0x40, 0x38, 0x40, 0x3f],
        'X' => [0x63, 0x14, 0x08, 0x14, 0x63],
        'Y' => [0x07, 0x08, 0x70, 0x08, 0x07],
        'Z' => [0x61, 0x51, 0x49, 0x45, 0x43],
        '[' => [0x00, 0x7f, 0x41, 0x41, 0x00],
        ']' => [0x00, 0x41, 0x41, 0x7f, 0x00],
        '_' => [0x40, 0x40, 0x40, 0x40, 0x40],
        'a' => [0x20, 0x54, 0x54, 0x54, 0x78],
        'b' => [0x7f, 0x48, 0x44, 0x44, 0x38],
        'c' => [0x38, 0x44, 0x44, 0x44, 0x20],
        'd' => [0x38, 0x44, 0x44, 0x48, 0x7f],
        'e' => [0x38, 0x54, 0x54, 0x54, 0x18],
        'f' => [0x08, 0x7e, 0x09, 0x01, 0x02],
        'g' => [0x0c, 0x52, 0x52, 0x52, 0x3e],
        'h' => [0x7f, 0x08, 0x04, 0x04, 0x78],
        'i' => [0x00, 0x44, 0x7d, 0x40, 0x00],
        'j' => [0x20, 0x40, 0x44, 0x3d, 0x00],
        'k' => [0x7f, 0x10, 0x28, 0x44, 0x00],
        'l' => [0x00, 0x41, 0x7f, 0x40, 0x00],
        'm' => [0x7c, 0x04, 0x18, 0x04, 0x78],
        'n' => [0x7c, 0x08, 0x04, 0x04, 0x78],
        'o' => [0x38, 0x44, 0x44, 0x44, 0x38],
        'p' => [0x7c, 0x14, 0x14, 0x14, 0x08],
        'q' => [0x08, 0x14, 0x14, 0x18, 0x7c],
        'r' => [0x7c, 0x08, 0x04, 0x04, 0x08],
        's' => [0x48, 0x54, 0x54, 0x54, 0x20],
        't' => [0x04, 0x3f, 0x44, 0x40, 0x20],
        'u' => [0x3c, 0x40, 0x40, 0x20, 0x7c],
        'v' => [0x1c, 0x20, 0x40, 0x20, 0x1c],
        'w' => [0x3c, 0x40, 0x30, 0x40, 0x3c],
        'x' => [0x44, 0x28, 0x10, 0x28, 0x44],
        'y' => [0x0c, 0x50, 0x50, 0x50, 0x3c],
        'z' => [0x44, 0x64, 0x54, 0x4c, 0x44],
        '|' => [0x00, 0x00, 0x7f, 0x00, 0x00],
        _ => [0x7f, 0x41, 0x41, 0x41, 0x7f],
    }
}
