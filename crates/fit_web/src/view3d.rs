//! App-specific WebGL2 scene: a low-poly 3D printer bed with the two printed parts generated
//! from the current numbers, the 끼워보기 insert animation, orbit/pan/zoom, size handles,
//! cross-section and HTML labels. Pure geometry lives in [`geom`].
pub mod geom;

use crate::gl::{self, Geo, Mesh, Paint, Renderer};
use crate::math::{self, Orbit, OrbitCam, M4, V};
use fit_core::setup::{Culprit, Material, Prediction, Setup, Verdict};
use geom::{BlockKind, Handle, Layout, PegKind};
use web_sys::{HtmlCanvasElement, HtmlElement, WebGl2RenderingContext as GL};

/// Which size a handle changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    Pin,
    Hole,
}

/// Camera presets.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ViewPreset {
    Persp,
    Top,
    Side,
    Section,
}

impl ViewPreset {
    pub fn from_id(id: &str) -> Option<ViewPreset> {
        Some(match id {
            "persp" => ViewPreset::Persp,
            "top" => ViewPreset::Top,
            "side" => ViewPreset::Side,
            "section" => ViewPreset::Section,
            _ => return None,
        })
    }
}

/// HTML label anchors.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Anchor {
    Block,
    Peg,
    Ghost,
    Gap,
    Lip,
}

struct Parts {
    layout: Layout,
    block: Mesh,
    peg: Mesh,
    /// Magnification the block mesh was built with.
    k: f32,
}

enum Gesture {
    None,
    Orbit,
    Pan,
    Drag {
        target: Target,
        start: f64,
        dir: [f32; 2],
        from: [f32; 2],
    },
}

pub struct View3d {
    r: Renderer,
    canvas: HtmlCanvasElement,
    labels: HtmlElement,
    printer: Vec<(Mesh, M4, Paint)>,
    ring: Mesh,
    sphere: Mesh,
    parts: Option<Parts>,
    /// Old parts fading out after a chip swap.
    swap_old: Option<(Parts, f64)>,
    swap_t0: f64,
    ghost: Option<Parts>,
    cam: OrbitCam,
    pub anim_t: f32,
    playing: bool,
    pub reduced_motion: bool,
    pub cut: bool,
    pub magnify: bool,
    material: Material,
    sizes: (f64, f64),
    pointers: Vec<(i32, [f32; 2])>,
    gesture: Gesture,
    pinch: f32,
    hover_handle: Option<usize>,
    hover_part: Option<Anchor>,
    /// Label HTML per anchor (set by the app; positioned here every frame).
    label_html: Vec<(Anchor, String)>,
    label_els: Vec<(Anchor, HtmlElement)>,
    last: f64,
    size_css: (f32, f32),
    dirty: bool,
}

const MOVE_EPS: f32 = 1e-4;

fn mat_color(m: Material) -> [f32; 4] {
    match m {
        Material::Pla => [0.22, 0.52, 0.93, 1.0],
        Material::Petg => [0.12, 0.70, 0.58, 1.0],
        Material::AbsAsa => [0.86, 0.86, 0.82, 1.0],
        Material::Tpu => [0.24, 0.25, 0.28, 1.0],
        Material::StdResin => [0.55, 0.62, 0.72, 1.0],
    }
}

fn verdict_color(v: Verdict) -> [f32; 3] {
    match v {
        Verdict::Fits => [0.2, 0.9, 0.45],
        Verdict::Tight => [1.0, 0.68, 0.1],
        Verdict::Stuck => [1.0, 0.22, 0.2],
        Verdict::Loose => [0.35, 0.62, 1.0],
    }
}

fn boxm(c: V, s: V) -> M4 {
    math::basis([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], s, c)
}

/// Frame whose y axis is `axis` (for rings / discs).
fn axis_model(center: V, axis: V, scale: f32) -> M4 {
    let a = math::norm(axis);
    let helper = if a[1].abs() < 0.9 {
        [0.0, 1.0, 0.0]
    } else {
        [1.0, 0.0, 0.0]
    };
    let e1 = math::norm(math::cross(helper, a));
    let e2 = math::cross(e1, a);
    math::basis(e1, a, e2, [scale; 3], center)
}

impl View3d {
    pub fn new(canvas: HtmlCanvasElement, labels: HtmlElement, dark: bool) -> Option<View3d> {
        let mut r = Renderer::new(&canvas)?;
        r.theme = if dark { gl::DARK } else { gl::LIGHT };
        r.cell = 50.0;
        r.fog = [400.0, 2200.0];
        r.ground_y = -46.0;
        r.light = math::norm([0.5, 0.95, 0.35]);
        let ring = r.mesh(&gl::ring(1.0, 1.18, 64))?;
        let sphere = r.mesh(&gl::sphere(16))?;
        let mut printer = Vec::new();
        let dark_metal = Paint::lit([0.20, 0.21, 0.24, 1.0]);
        let alu = Paint::lit([0.62, 0.64, 0.68, 1.0]);
        let mut add = |r: &Renderer, g: &Geo, m: M4, p: Paint| -> Option<()> {
            printer.push((r.mesh(g)?, m, p));
            Some(())
        };
        let cube = gl::cube();
        // Textured PEI sheet with a 10 mm grid, on an aluminium carrier.
        let pei = Paint {
            pattern: 10.0,
            ..Paint::lit([0.56, 0.45, 0.27, 1.0])
        };
        add(&r, &cube, boxm([0.0, -0.55, 0.0], [235.0, 1.0, 235.0]), pei)?;
        add(&r, &cube, boxm([0.0, -2.8, 0.0], [242.0, 3.5, 242.0]), alu)?;
        add(
            &r,
            &cube,
            boxm([0.0, -12.0, 0.0], [60.0, 14.0, 420.0]),
            dark_metal,
        )?;
        add(
            &r,
            &cube,
            boxm([0.0, -38.0, 0.0], [340.0, 16.0, 440.0]),
            dark_metal,
        )?;
        // Gantry in the background: posts, top beam, X beam, carriage, hotend and nozzle.
        for x in [-165.0, 165.0] {
            add(
                &r,
                &cube,
                boxm([x, 95.0, -95.0], [20.0, 266.0, 22.0]),
                dark_metal,
            )?;
        }
        add(
            &r,
            &cube,
            boxm([0.0, 236.0, -95.0], [352.0, 20.0, 22.0]),
            dark_metal,
        )?;
        add(
            &r,
            &cube,
            boxm([0.0, 62.0, -88.0], [330.0, 14.0, 14.0]),
            alu,
        )?;
        add(
            &r,
            &cube,
            boxm([48.0, 62.0, -74.0], [44.0, 46.0, 18.0]),
            Paint::lit([0.12, 0.12, 0.13, 1.0]),
        )?;
        add(
            &r,
            &cube,
            boxm([48.0, 34.0, -70.0], [18.0, 12.0, 20.0]),
            Paint::lit([0.72, 0.73, 0.76, 1.0]),
        )?;
        let mut nozzle = Geo::default();
        let f = geom::Frame::vertical([0.0; 3]);
        let ring_at = |y: f32, d: f32| -> Vec<V> {
            (0..24)
                .map(|j| {
                    f.at(
                        y,
                        geom::profile(false, d, j as f32 / 24.0 * std::f32::consts::TAU).0,
                    )
                })
                .collect()
        };
        let (a, b) = (ring_at(0.0, 1.2), ring_at(5.0, 7.0));
        let grid = vec![a.clone(), b.clone()];
        let hint: Vec<Vec<V>> = grid
            .iter()
            .map(|row| row.iter().map(|p| math::norm([p[0], 0.4, p[2]])).collect())
            .collect();
        geom::surface(&mut nozzle, &grid, &hint, true);
        geom::fan(&mut nozzle, [0.0; 3], &a, [0.0, -1.0, 0.0]);
        add(
            &r,
            &nozzle,
            math::translate([48.0, 22.0, -70.0]),
            Paint::lit([0.85, 0.66, 0.25, 1.0]),
        )?;
        Some(View3d {
            r,
            canvas,
            labels,
            printer,
            ring,
            sphere,
            parts: None,
            swap_old: None,
            swap_t0: -1e9,
            ghost: None,
            cam: OrbitCam::new(Orbit {
                target: [0.0, 5.0, 0.0],
                yaw: 0.6,
                pitch: 0.45,
                dist: 75.0,
            }),
            anim_t: geom::ANIM_END,
            playing: false,
            reduced_motion: false,
            cut: false,
            magnify: false,
            material: Material::Pla,
            sizes: (5.0, 5.0),
            pointers: Vec::new(),
            gesture: Gesture::None,
            pinch: 0.0,
            hover_handle: None,
            hover_part: None,
            label_html: Vec::new(),
            label_els: Vec::new(),
            last: 0.0,
            size_css: (1.0, 1.0),
            dirty: true,
        })
    }

    fn build(&self, l: Layout) -> Option<Parts> {
        let k = if self.magnify {
            geom::magnify_factor(&l)
        } else {
            1.0
        };
        let block = self.r.mesh(&geom::block_geo(&l, k))?;
        let peg = self.r.mesh(&geom::peg_geo(&l))?;
        Some(Parts {
            layout: l,
            block,
            peg,
            k,
        })
    }

    fn free_parts(&self, p: Option<Parts>) {
        if let Some(p) = p {
            self.r.free(p.block);
            self.r.free(p.peg);
        }
    }

    /// Rebuild the parts for a setup. `replay` restarts the insert animation, `swap` plays the
    /// chip ghost/snap transition, `ghost` is pinned setup A.
    pub fn set_scene(
        &mut self,
        s: &Setup,
        p: &Prediction,
        ghost: Option<(&Setup, &Prediction)>,
        replay: bool,
        swap: bool,
        now: f64,
    ) {
        let l = geom::layout(s, p);
        let first = self.parts.is_none();
        let same_shape = self
            .parts
            .as_ref()
            .is_some_and(|o| o.layout == l && !self.magnify_stale(o));
        if !same_shape {
            let new = self.build(l);
            let old = std::mem::replace(&mut self.parts, new);
            if swap {
                let prev = self.swap_old.take().map(|(p, _)| p);
                self.free_parts(prev);
                self.swap_old = old.map(|o| (o, now));
                self.swap_t0 = now;
            } else {
                self.free_parts(old);
            }
        }
        let g = self.ghost.take();
        self.free_parts(g);
        self.ghost = ghost.and_then(|(gs, gp)| self.build(geom::layout(gs, gp)));
        self.material = s.material;
        self.sizes = (s.pin_size(), s.hole_size());
        if first {
            self.frame_parts(true);
        }
        if replay {
            self.play();
        } else if !matches!(self.gesture, Gesture::Drag { .. }) && !self.playing {
            self.anim_t = geom::ANIM_END;
        }
        self.dirty = true;
    }

    fn magnify_stale(&self, p: &Parts) -> bool {
        let want = if self.magnify {
            geom::magnify_factor(&p.layout)
        } else {
            1.0
        };
        (want - p.k).abs() > 1e-4
    }

    pub fn set_labels(&mut self, labels: Vec<(Anchor, String)>) {
        if labels != self.label_html {
            self.label_html = labels;
            self.label_els.clear();
            self.labels.set_inner_html("");
            let doc = web_sys::window().and_then(|w| w.document());
            for (a, html) in &self.label_html {
                let Some(el) = doc.as_ref().and_then(|d| d.create_element("div").ok()) else {
                    continue;
                };
                let _ = el.set_attribute("class", &format!("lbl lbl-{}", anchor_id(*a)));
                el.set_inner_html(html);
                let _ = self.labels.append_child(&el);
                if let Ok(h) = wasm_bindgen::JsCast::dyn_into::<HtmlElement>(el) {
                    self.label_els.push((*a, h));
                }
            }
        }
        self.dirty = true;
    }

    pub fn play(&mut self) {
        self.anim_t = if self.reduced_motion {
            geom::ANIM_END
        } else {
            0.0
        };
        self.playing = !self.reduced_motion;
        self.dirty = true;
    }

    pub fn finish(&mut self) {
        self.anim_t = geom::ANIM_END;
        self.playing = false;
        self.dirty = true;
    }

    pub fn set_magnify(&mut self, on: bool) {
        self.magnify = on;
        if on {
            self.cut = true;
        }
        if let Some(p) = self.parts.take() {
            let l = p.layout;
            self.free_parts(Some(p));
            self.parts = self.build(l);
        }
        self.dirty = true;
    }

    fn scene_extent(&self) -> (V, f32) {
        match &self.parts {
            Some(p) => {
                let l = &p.layout;
                let x0 = l.bx - l.w.max(l.depth) / 2.0;
                let x1 = l.peg_rest[0] + l.pin_d;
                let target = [(x0 + x1) / 2.0, l.depth.max(l.w) * 0.45, 0.0];
                (target, (x1 - x0).max(l.peg_len + l.depth))
            }
            None => ([0.0, 5.0, 0.0], 30.0),
        }
    }

    fn frame_parts(&mut self, snap: bool) {
        self.set_view(ViewPreset::Persp);
        if snap {
            self.cam.cur = self.cam.goal;
        }
    }

    pub fn set_view(&mut self, v: ViewPreset) {
        let (target, ext) = self.scene_extent();
        let narrow = if self.size_css.0 < 600.0 { 0.8 } else { 1.0 };
        let dist = (ext * 3.2).max(80.0) * narrow;
        let (yaw, pitch) = match v {
            ViewPreset::Persp => (0.62, 0.36),
            ViewPreset::Top => (0.0, 1.5),
            ViewPreset::Side | ViewPreset::Section => (0.0, 0.06),
        };
        self.cut = v == ViewPreset::Section || self.magnify;
        let mut t = target;
        if v == ViewPreset::Section {
            if let Some(p) = &self.parts {
                t = [
                    p.layout.mouth[0]
                        - if p.layout.horizontal {
                            p.layout.depth / 2.0
                        } else {
                            0.0
                        },
                    p.layout.depth * 0.5,
                    0.0,
                ];
            }
        }
        let d = if v == ViewPreset::Section {
            dist * 0.6
        } else {
            dist
        };
        self.cam.set_goal(Orbit {
            target: t,
            yaw,
            pitch,
            dist: d,
        });
        self.dirty = true;
    }

    fn view_proj(&self, o: &Orbit, w: f32, h: f32) -> (M4, M4, V) {
        let eye = o.eye();
        let view = math::look_at(eye, o.target, [0.0, 1.0, 0.0]);
        let mut proj = math::perspective(0.75, w / h.max(1.0), 0.5, 4000.0);
        // Shift the image away from the verdict card: down on portrait, right on wide screens.
        let (sx, sy) = if h > w * 1.1 {
            (0.0, -0.18)
        } else {
            (0.12, -0.06)
        };
        for c in 0..4 {
            proj[c * 4] += sx * proj[c * 4 + 3];
            proj[c * 4 + 1] += sy * proj[c * 4 + 3];
        }
        (view, proj, eye)
    }

    fn vp_now(&self) -> M4 {
        let (w, h) = self.size_css;
        let (v, p, _) = self.view_proj(&self.cam.cur, w, h);
        math::mul(&p, &v)
    }

    /// Peg pose at the current animation time.
    fn pose(&self, l: &Layout, t: f32) -> ([V; 3], V, f32) {
        geom::peg_pose(l, t)
    }

    /// Handles (pin, hole) in canvas CSS px, for the final pose if `final_pose`.
    fn handles_at(&self, final_pose: bool) -> [Option<Handle>; 2] {
        let Some(p) = &self.parts else {
            return [None, None];
        };
        let l = &p.layout;
        let (w, h) = self.size_css;
        let vp = self.vp_now();
        let t = if final_pose {
            geom::ANIM_END
        } else {
            self.anim_t
        };
        let (r, c, _) = self.pose(l, t);
        let end = geom::exposed_end(l, &r, c);
        let rad = self.peg_radius_vis(p);
        let pin = geom::ring_handle(&vp, end, r[1], rad, w, h);
        let hole = geom::ring_handle(&vp, l.mouth, l.axis_in, l.hole_d / 2.0, w, h);
        [pin, hole]
    }

    fn peg_radius_vis(&self, p: &Parts) -> f32 {
        if self.magnify {
            (p.layout.hole_d / 2.0 - p.k * p.layout.gap_r).max(0.05)
        } else {
            p.layout.pin_d / 2.0
        }
    }

    /// Probe for automated tests: screen (client CSS px) start/end of a named gesture.
    pub fn probe(&mut self, name: &str) -> Option<([f32; 2], [f32; 2])> {
        let idx = match name {
            "pin-size" => 0,
            "hole-size" => 1,
            _ => return None,
        };
        self.finish();
        self.cam.cur = self.cam.goal;
        self.cam.vel = [0.0; 5];
        self.sync_size();
        let h = self.handles_at(true)[idx]?;
        let to = geom::drag_target(&h, 0.3);
        let rect = self.canvas.get_bounding_client_rect();
        let off = [rect.left() as f32, rect.top() as f32];
        Some((
            [h.pt[0] + off[0], h.pt[1] + off[1]],
            [to[0] + off[0], to[1] + off[1]],
        ))
    }

    fn sync_size(&mut self) {
        let w = self.canvas.client_width().max(1);
        let h = self.canvas.client_height().max(1);
        self.size_css = (w as f32, h as f32);
        let dpr = web_sys::window()
            .map(|w| w.device_pixel_ratio())
            .unwrap_or(1.0)
            .clamp(1.0, 2.0);
        let (pw, ph) = ((w as f64 * dpr) as u32, (h as f64 * dpr) as u32);
        if self.canvas.width() != pw || self.canvas.height() != ph {
            self.canvas.set_width(pw);
            self.canvas.set_height(ph);
            self.dirty = true;
        }
    }

    // ---------- input ----------

    fn local(&self, x: f32, y: f32) -> [f32; 2] {
        let rect = self.canvas.get_bounding_client_rect();
        [x - rect.left() as f32, y - rect.top() as f32]
    }

    /// Pointer pressed (client coords). Returns true when a size handle was grabbed.
    pub fn pointer_down(&mut self, id: i32, x: f32, y: f32, button: i16, pan_mod: bool) -> bool {
        let m = self.local(x, y);
        self.pointers.retain(|p| p.0 != id);
        self.pointers.push((id, m));
        self.cam.held = true;
        self.dirty = true;
        if self.pointers.len() == 2 {
            self.gesture = Gesture::Pan;
            self.pinch = dist2(self.pointers[0].1, self.pointers[1].1);
            return false;
        }
        if button == 0 && !pan_mod {
            let hs = self.handles_at(true);
            if let Some(i) = geom::pick(m, &hs, 16.0) {
                let h = hs[i].unwrap_or(Handle {
                    pt: m,
                    dir: [1.0, 0.0],
                    world: [0.0; 3],
                });
                self.finish();
                let (target, start) = if i == 0 {
                    (Target::Pin, self.sizes.0)
                } else {
                    (Target::Hole, self.sizes.1)
                };
                self.gesture = Gesture::Drag {
                    target,
                    start,
                    dir: h.dir,
                    from: m,
                };
                return true;
            }
        }
        self.gesture = if button == 2 || button == 1 || pan_mod {
            Gesture::Pan
        } else {
            Gesture::Orbit
        };
        false
    }

    /// Pointer moved. Returns a size change while dragging a handle.
    pub fn pointer_move(&mut self, id: i32, x: f32, y: f32) -> Option<(Target, f64)> {
        let m = self.local(x, y);
        let Some(i) = self.pointers.iter().position(|p| p.0 == id) else {
            self.hover(m);
            return None;
        };
        let prev = self.pointers[i].1;
        self.pointers[i].1 = m;
        let (dx, dy) = (m[0] - prev[0], m[1] - prev[1]);
        self.dirty = true;
        match self.gesture {
            Gesture::Drag {
                target,
                start,
                dir,
                from,
            } => {
                let v = geom::drag_size(start, dir, from, m);
                return Some((target, v));
            }
            Gesture::Orbit => self.cam.rotate(-dx * 0.008, dy * 0.008),
            Gesture::Pan if self.pointers.len() == 2 => {
                let d = dist2(self.pointers[0].1, self.pointers[1].1);
                if self.pinch > 1.0 && d > 1.0 {
                    self.cam.zoom(self.pinch / d);
                }
                self.pinch = d;
                self.pan(dx * 0.5, dy * 0.5);
            }
            Gesture::Pan => self.pan(dx, dy),
            Gesture::None => {}
        }
        None
    }

    fn pan(&mut self, dx: f32, dy: f32) {
        let o = self.cam.cur;
        let f = math::norm(math::sub(o.target, o.eye()));
        let right = math::norm(math::cross(f, [0.0, 1.0, 0.0]));
        let up = math::cross(right, f);
        let k = o.dist * 0.0016;
        self.cam.pan(math::add(
            math::scale(right, -dx * k),
            math::scale(up, dy * k),
        ));
    }

    /// Pointer released. Returns the handle that finished a drag.
    pub fn pointer_up(&mut self, id: i32) -> Option<Target> {
        self.pointers.retain(|p| p.0 != id);
        self.dirty = true;
        if !self.pointers.is_empty() {
            self.gesture = Gesture::Orbit;
            return None;
        }
        self.cam.held = false;
        let g = std::mem::replace(&mut self.gesture, Gesture::None);
        match g {
            Gesture::Drag { target, .. } => Some(target),
            _ => None,
        }
    }

    pub fn wheel(&mut self, dy: f32) {
        self.cam.zoom((dy * 0.0015).exp());
        self.dirty = true;
    }

    fn hover(&mut self, m: [f32; 2]) {
        let hs = self.handles_at(!self.playing);
        let hh = geom::pick(m, &hs, 16.0);
        let mut part = None;
        if hh.is_none() {
            if let Some(p) = &self.parts {
                let (w, h) = self.size_css;
                let inv = math::invert(&self.vp_now()).unwrap_or(math::IDENTITY);
                let (o, d) = math::ndc_ray(&inv, m[0] / w * 2.0 - 1.0, 1.0 - m[1] / h * 2.0);
                let l = &p.layout;
                let (r, c, _) = self.pose(l, self.anim_t);
                let peg_hit = math::ray_sphere(o, d, c, l.peg_len / 2.0 * 0.8);
                let block_c = [
                    l.bx,
                    if l.horizontal {
                        l.w / 2.0
                    } else {
                        l.depth / 2.0
                    },
                    0.0,
                ];
                let block_hit = math::ray_sphere(o, d, block_c, l.w * 0.6);
                let _ = r;
                part = match (peg_hit, block_hit) {
                    (Some(a), Some(b)) => Some(if a < b { Anchor::Peg } else { Anchor::Block }),
                    (Some(_), None) => Some(Anchor::Peg),
                    (None, Some(_)) => Some(Anchor::Block),
                    _ => None,
                };
            }
        }
        if hh != self.hover_handle || part != self.hover_part {
            self.hover_handle = hh;
            self.hover_part = part;
            let cursor = if hh.is_some() { "ew-resize" } else { "grab" };
            let _ = self.canvas.style().set_property("cursor", cursor);
            self.dirty = true;
        }
    }

    pub fn leave(&mut self) {
        self.hover_handle = None;
        self.hover_part = None;
        self.dirty = true;
    }

    // ---------- frame ----------

    /// Advance and draw one frame (`now` in ms).
    pub fn frame(&mut self, now: f64) {
        let dt = if self.last > 0.0 {
            ((now - self.last) / 1000.0).clamp(0.0, 0.1) as f32
        } else {
            1.0 / 60.0
        };
        self.last = now;
        self.sync_size();
        let moving = self.cam.step(if self.reduced_motion { 1.0 } else { dt });
        if self.playing {
            self.anim_t += dt;
            if self.anim_t >= geom::ANIM_END {
                self.anim_t = geom::ANIM_END;
                self.playing = false;
            }
        }
        let swapping = now - self.swap_t0 < 400.0;
        if !swapping {
            if let Some((p, _)) = self.swap_old.take() {
                self.free_parts(Some(p));
            }
        }
        if !(self.dirty || moving || self.playing || swapping) {
            return;
        }
        self.dirty = false;
        self.draw(now);
    }

    fn draw(&mut self, now: f64) {
        let (w, h) = self.size_css;
        let (view, proj, eye) = self.view_proj(&self.cam.cur, w, h);
        let vp = math::mul(&proj, &view);
        let r = &self.r;
        r.begin(
            &view,
            &proj,
            eye,
            [
                0,
                0,
                self.canvas.width() as i32,
                self.canvas.height() as i32,
            ],
        );
        for (m, model, p) in &self.printer {
            r.draw(m, model, *p);
        }
        let cut = if self.cut {
            [0.0, 0.0, -1.0, 0.0]
        } else {
            [0.0, 0.0, 0.0, 1.0]
        };
        let base = mat_color(self.material);
        let pop = {
            let k = ((now - self.swap_t0) / 300.0).clamp(0.0, 1.0) as f32;
            if k < 1.0 {
                0.9 + 0.1 * ease_out_back(k)
            } else {
                1.0
            }
        };
        let Some(parts) = &self.parts else { return };
        let l = parts.layout;
        let block_color = match l.block {
            BlockKind::Printed => base,
            BlockKind::Bearing => [0.72, 0.74, 0.78, 1.0],
        };
        let peg_color = match l.peg {
            PegKind::Printed => base,
            PegKind::Steel => [0.78, 0.8, 0.84, 1.0],
            PegKind::Brass => [0.86, 0.68, 0.28, 1.0],
        };
        let glow = |a: Anchor| {
            if self.hover_part == Some(a) {
                0.12
            } else {
                0.0
            }
        };
        let block_model = pop_model(pop, [l.bx, 0.0, 0.0]);
        r.draw(
            &parts.block,
            &block_model,
            Paint {
                cut,
                glow: glow(Anchor::Block),
                ..Paint::lit(block_color)
            },
        );
        let (rot, c, tip) = self.pose(&l, self.anim_t);
        let radial = self.peg_radius_vis(parts) / (l.pin_d / 2.0).max(1e-3);
        let peg_model = math::mul(
            &pop_model(pop, geom::exposed_end(&l, &rot, c)),
            &geom::peg_model(&l, &rot, c, radial),
        );
        r.draw(
            &parts.peg,
            &peg_model,
            Paint {
                cut,
                glow: glow(Anchor::Peg),
                ..Paint::lit(peg_color)
            },
        );
        r.shadow(&parts.block, &block_model);
        r.shadow(&parts.peg, &peg_model);
        // Section caps.
        if self.cut {
            let sec = geom::section(&l, if tip < -50.0 { -50.0 } else { tip }, parts.k);
            let mut caps = [Geo::default(), Geo::default(), Geo::default()];
            for (i, quads) in [&sec.block, &sec.peg, &sec.overlap].into_iter().enumerate() {
                for q in quads {
                    let lift = 0.01 + i as f32 * 0.01;
                    let pts = q.map(|p| geom::section_world(&l, p, lift));
                    for k in [0, 1, 2, 0, 2, 3] {
                        caps[i].pos.extend(pts[k]);
                        caps[i].nrm.extend([0.0, 0.0, 1.0]);
                    }
                }
            }
            let shade = |c: [f32; 4], k: f32| [c[0] * k, c[1] * k, c[2] * k, 1.0];
            let light = |c: [f32; 4]| {
                [
                    0.55 + 0.45 * c[0],
                    0.55 + 0.45 * c[1],
                    0.55 + 0.45 * c[2],
                    1.0,
                ]
            };
            let colors = [
                shade(block_color, 0.55),
                light(peg_color),
                [0.95, 0.15, 0.15, 1.0],
            ];
            for (g, col) in caps.iter().zip(colors) {
                if g.pos.is_empty() {
                    continue;
                }
                if let Some(m) = r.mesh(g) {
                    r.draw(&m, &math::IDENTITY, Paint::lit(col));
                    r.free(m);
                }
            }
        }
        // Translucent: pinned A ghost (at its own final pose) and chip-swap ghosts.
        if let Some(g) = &self.ghost {
            let gl_ = g.layout;
            let (gr, gc, _) = self.pose(&gl_, geom::ANIM_END);
            let gm = geom::peg_model(&gl_, &gr, gc, 1.0);
            let gm = math::mul(&math::translate([0.0, 0.0, -0.002]), &gm);
            r.draw(
                &g.peg,
                &gm,
                Paint {
                    cut,
                    ..Paint::lit([0.6, 0.62, 0.66, 0.38])
                },
            );
        }
        if let Some((old, t0)) = &self.swap_old {
            let k = (((now - t0) / 380.0) as f32).clamp(0.0, 1.0);
            let a = 0.45 * (1.0 - k);
            if a > 0.01 {
                let s = 1.0 + 0.12 * k;
                let ol = old.layout;
                let bm = pop_model(s, [ol.bx, 0.0, 0.0]);
                r.draw(&old.block, &bm, Paint::lit([0.8, 0.82, 0.86, a]));
                let (orot, oc, _) = self.pose(&ol, geom::ANIM_END);
                r.draw(
                    &old.peg,
                    &geom::peg_model(&ol, &orot, oc, 1.0),
                    Paint::lit([0.8, 0.82, 0.86, a]),
                );
            }
        }
        // Overlays: glow rings and handles (visible through parts).
        r.gl.disable(GL::DEPTH_TEST);
        if tip > -0.5 {
            let col = verdict_color(l.verdict);
            let pulse = 0.55 + 0.35 * ((now / 1000.0 * 5.0).sin() as f32).abs();
            let hole_r = l.hole_d / 2.0;
            let (center, rad) = match (l.verdict, l.culprit) {
                (Verdict::Stuck | Verdict::Tight, Some(Culprit::ElephantFoot)) => (
                    math::add(l.mouth, math::scale(l.axis_in, l.hole_depth - l.ef_h * 0.5)),
                    hole_r - l.ef,
                ),
                (Verdict::Tight, _) => (
                    math::add(l.mouth, math::scale(l.axis_in, tip.max(0.0))),
                    l.pin_d / 2.0,
                ),
                (Verdict::Stuck, Some(Culprit::Pin)) => (
                    math::add(l.mouth, math::scale(l.axis_in, -0.3)),
                    l.pin_d / 2.0,
                ),
                _ => (l.mouth, hole_r),
            };
            let m = axis_model(
                math::add(center, math::scale(l.axis_in, -0.05)),
                l.axis_in,
                rad.max(0.3) * 1.02,
            );
            r.draw(&self.ring, &m, Paint::flat([col[0], col[1], col[2], pulse]));
            let m2 = axis_model(center, l.axis_in, rad.max(0.3) * 1.25);
            r.draw(
                &self.ring,
                &m2,
                Paint::flat([col[0], col[1], col[2], pulse * 0.35]),
            );
        }
        if !self.playing && !self.cut {
            let hs = self.handles_at(true);
            for (i, h) in hs.iter().enumerate() {
                let Some(h) = h else { continue };
                let hot = self.hover_handle == Some(i)
                    || matches!(self.gesture, Gesture::Drag { target, .. } if (target == Target::Pin) == (i == 0));
                let col = if i == 0 {
                    [0.1, 0.92, 1.0, 1.0]
                } else {
                    [1.0, 0.55, 0.15, 1.0]
                };
                let size = if hot { 0.8 } else { 0.6 } * (self.cam.cur.dist / 95.0).max(0.4);
                r.draw(
                    &self.sphere,
                    &math::mul(&math::translate(h.world), &boxm([0.0; 3], [size; 3])),
                    Paint::lit(col),
                );
            }
        }
        r.gl.enable(GL::DEPTH_TEST);
        self.place_labels(&vp, &l, &rot, c, tip, parts.k);
    }

    fn place_labels(&self, vp: &M4, l: &Layout, rot: &[V; 3], c: V, tip: f32, k: f32) {
        let (w, h) = self.size_css;
        let sec = geom::section(l, tip.max(0.0), k);
        for (a, el) in &self.label_els {
            let world = match a {
                Anchor::Block => Some(if l.horizontal {
                    [l.bx - l.depth / 2.0, l.w + 1.0, 0.0]
                } else {
                    [l.bx - l.w / 2.0, l.depth * 0.35, l.w / 2.0]
                }),
                Anchor::Peg => Some(math::add(geom::exposed_end(l, rot, c), [0.0, 1.5, 0.0])),
                Anchor::Ghost => self.ghost.as_ref().map(|g| {
                    let (gr, gc, _) = geom::peg_pose(&g.layout, geom::ANIM_END);
                    math::add(geom::exposed_end(&g.layout, &gr, gc), [0.0, 3.5, 0.0])
                }),
                Anchor::Gap if self.cut => Some(geom::section_world(
                    l,
                    [(sec.r_top + sec.r_peg) / 2.0, 0.6],
                    0.05,
                )),
                Anchor::Lip if self.cut => Some(geom::section_world(
                    l,
                    [-sec.r_ef, l.hole_depth - 0.2],
                    0.05,
                )),
                _ => None,
            };
            let pt = world
                .and_then(|p| geom::project(vp, p, w, h))
                .filter(|p| p[0] > -50.0 && p[0] < w + 50.0 && p[1] > -50.0 && p[1] < h + 50.0);
            let style = el.style();
            match pt {
                Some(p) => {
                    let _ = style.set_property("display", "block");
                    let _ = style.set_property(
                        "transform",
                        &format!(
                            "translate({:.1}px,{:.1}px) translate(-50%,-100%)",
                            p[0], p[1]
                        ),
                    );
                }
                None => {
                    let _ = style.set_property("display", "none");
                }
            }
        }
    }
}

fn anchor_id(a: Anchor) -> &'static str {
    match a {
        Anchor::Block => "block",
        Anchor::Peg => "peg",
        Anchor::Ghost => "ghost",
        Anchor::Gap => "gap",
        Anchor::Lip => "lip",
    }
}

fn dist2(a: [f32; 2], b: [f32; 2]) -> f32 {
    ((a[0] - b[0]).powi(2) + (a[1] - b[1]).powi(2)).sqrt()
}

fn ease_out_back(k: f32) -> f32 {
    let c = 1.70158;
    1.0 + (c + 1.0) * (k - 1.0).powi(3) + c * (k - 1.0).powi(2)
}

/// Uniform scale `s` about `pivot` (chip snap / ghost grow).
fn pop_model(s: f32, pivot: V) -> M4 {
    if (s - 1.0).abs() < MOVE_EPS {
        return math::IDENTITY;
    }
    let t = math::sub(pivot, math::scale(pivot, s));
    math::basis([1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0], [s; 3], t)
}
