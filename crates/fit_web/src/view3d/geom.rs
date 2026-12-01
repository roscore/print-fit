//! Pure scene geometry for the print-bed view (no DOM / WebGL calls, host-testable):
//! layer-ridged printed parts with elephant foot and droop, the insert animation poses,
//! handle picking / drag math and the magnified cross-section.
//!
//! Units are millimetres. The bed top is the plane y = 0; parts are built where they were printed.
use crate::gl::Geo;
use crate::math::{self, M4, V};
use fit_core::setup::{Culprit, Joint, Orientation, Prediction, Setup, Verdict};
use std::f32::consts::{PI, TAU};

pub const UP: V = [0.0, 1.0, 0.0];
/// Upper bound for rows along a ridged axis (keeps resin's 0.05 mm layers bounded).
pub const MAX_ROWS: usize = 480;
/// Drag sensitivity: diameter change per screen pixel moved outward.
pub const MM_PER_PX: f64 = 0.01;
/// Drag / size quantum (mm).
pub const STEP_MM: f64 = 0.05;

/// How a printed surface deviates from the CAD shape.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Deform {
    /// Layer height (0 = smooth, e.g. bought metal parts).
    pub layer: f32,
    /// Ridge amplitude (peak to peak).
    pub amp: f32,
    /// Elephant-foot squash per side on the first layers (0 = compensated).
    pub ef: f32,
    /// Height of the squashed first layers.
    pub ef_h: f32,
    /// Ceiling sag of a horizontal hole.
    pub droop: f32,
}

impl Deform {
    pub const SMOOTH: Deform = Deform {
        layer: 0.0,
        amp: 0.0,
        ef: 0.0,
        ef_h: 0.3,
        droop: 0.0,
    };

    /// Displace a CAD surface point `p` (world, as printed) with unit normal `n` pointing out of the
    /// material. Vertical walls get layer ridges and elephant foot; hole ceilings droop.
    pub fn displace(&self, p: V, n: V, hole: bool) -> V {
        let h = (1.0 - n[1] * n[1]).max(0.0).sqrt();
        let mut d = 0.0;
        if self.layer > 0.0 && self.amp > 0.0 {
            let f = (p[1] / self.layer).rem_euclid(1.0);
            d += self.amp * h * ((PI * f).sin() - 0.5);
        }
        if self.ef > 0.0 && p[1] < self.ef_h {
            let t = 1.0 - p[1].max(0.0) / self.ef_h;
            d += self.ef * h * t * t;
        }
        let mut q = math::add(p, math::scale(n, d));
        if hole && self.droop > 0.0 && n[1] < 0.0 {
            q[1] -= self.droop * n[1] * n[1];
        }
        q
    }

    pub fn ridged(&self) -> bool {
        self.layer > 0.0 && self.amp > 0.0
    }
}

/// Samples along a vertical extent `[y0, y1]`: quarter layers when ridged (bounded by
/// [`MAX_ROWS`]), plus extra rows inside the elephant-foot zone.
pub fn rows(y0: f32, y1: f32, d: &Deform) -> Vec<f32> {
    let mut v = vec![y0];
    let span = (y1 - y0).max(0.0);
    if d.ridged() && span / (d.layer / 4.0) <= MAX_ROWS as f32 {
        let q = d.layer / 4.0;
        let mut k = (y0 / q).floor() as i64 + 1;
        while (k as f32) * q < y1 - 1e-4 {
            v.push(k as f32 * q);
            k += 1;
        }
    } else {
        if d.ef > 0.0 && y0 < d.ef_h {
            let top = d.ef_h.min(y1);
            for i in 1..6 {
                v.push(y0 + (top - y0) * i as f32 / 6.0);
            }
        }
        let n = (span / 4.0).ceil().max(1.0) as usize;
        let start = *v.last().unwrap_or(&y0);
        for i in 1..n {
            let y = y0 + span * i as f32 / n as f32;
            if y > start + 1e-4 {
                v.push(y);
            }
        }
    }
    v.push(y1);
    v
}

/// Point and outward 2D normal of a round (diameter `size`) or square (width `size`) profile.
pub fn profile(square: bool, size: f32, th: f32) -> ([f32; 2], [f32; 2]) {
    let (s, c) = th.sin_cos();
    let half = size / 2.0;
    if square {
        let m = c.abs().max(s.abs());
        let n = if c.abs() >= s.abs() - 1e-6 {
            [c.signum(), 0.0]
        } else {
            [0.0, s.signum()]
        };
        ([half * c / m, half * s / m], n)
    } else {
        ([half * c, half * s], [c, s])
    }
}

/// Orthonormal frame of a feature: points are `o + axis·t + e1·x + e2·z`.
#[derive(Clone, Copy, Debug)]
pub struct Frame {
    pub o: V,
    pub axis: V,
    pub e1: V,
    pub e2: V,
}

impl Frame {
    pub fn vertical(o: V) -> Frame {
        Frame {
            o,
            axis: UP,
            e1: [1.0, 0.0, 0.0],
            e2: [0.0, 0.0, 1.0],
        }
    }
    /// Axis along +x; e1 is up so a square profile stands on its flat.
    pub fn along_x(o: V) -> Frame {
        Frame {
            o,
            axis: [1.0, 0.0, 0.0],
            e1: UP,
            e2: [0.0, 0.0, 1.0],
        }
    }
    pub fn at(&self, t: f32, p: [f32; 2]) -> V {
        math::add(
            self.o,
            math::add(
                math::scale(self.axis, t),
                math::add(math::scale(self.e1, p[0]), math::scale(self.e2, p[1])),
            ),
        )
    }
    pub fn dir(&self, n: [f32; 2]) -> V {
        math::norm(math::add(
            math::scale(self.e1, n[0]),
            math::scale(self.e2, n[1]),
        ))
    }
}

/// Emit a quad grid (`grid[row][col]`, columns wrap when `wrap`) as non-indexed triangles.
/// Normals are flat across each row band (so layer ridges read as lines) and smooth around,
/// except at sharp corners. `hint[row][col]` orients the normals (out of the material).
pub fn surface(g: &mut Geo, grid: &[Vec<V>], hint: &[Vec<V>], wrap: bool) {
    let rows = grid.len();
    if rows < 2 {
        return;
    }
    let cols = grid[0].len();
    let quads = if wrap { cols } else { cols.saturating_sub(1) };
    let at = |r: usize, j: isize| -> Option<V> {
        if wrap {
            Some(grid[r][j.rem_euclid(cols as isize) as usize])
        } else if j >= 0 && (j as usize) < cols {
            Some(grid[r][j as usize])
        } else {
            None
        }
    };
    // Tangent around at (r, j) for the quad on its `right` (true) or left side.
    let tangent = |r: usize, j: usize, right: bool| -> V {
        let p = grid[r][j];
        let a = at(r, j as isize - 1).map(|q| math::sub(p, q));
        let b = at(r, j as isize + 1).map(|q| math::sub(q, p));
        match (a, b) {
            (Some(a), Some(b)) => {
                let cos = math::dot(math::norm(a), math::norm(b));
                if cos > 0.85 {
                    math::add(a, b)
                } else if right {
                    b
                } else {
                    a
                }
            }
            (Some(a), None) => a,
            (None, Some(b)) => b,
            _ => [1.0, 0.0, 0.0],
        }
    };
    for r in 0..rows - 1 {
        for j in 0..quads {
            let j1 = (j + 1) % cols;
            let corners = [
                (r, j, true),
                (r, j1, false),
                (r + 1, j1, false),
                (r + 1, j, true),
            ];
            let verts = corners.map(|(rr, jj, right)| {
                let tv0 = math::sub(grid[r + 1][jj], grid[r][jj]);
                let tv = if math::dot(tv0, tv0) < 1e-12 {
                    math::sub(grid[r + 1][j1], grid[r][j])
                } else {
                    tv0
                };
                let mut n = math::norm(math::cross(tangent(rr, jj, right), tv));
                if math::dot(n, hint[rr][jj]) < 0.0 {
                    n = math::scale(n, -1.0);
                }
                (grid[rr][jj], n)
            });
            for k in [0, 1, 2, 0, 2, 3] {
                g.pos.extend(verts[k].0);
                g.nrm.extend(verts[k].1);
            }
        }
    }
}

/// Flat fan from `center` to a closed ring.
pub fn fan(g: &mut Geo, center: V, ring: &[V], n: V) {
    for j in 0..ring.len() {
        for p in [center, ring[j], ring[(j + 1) % ring.len()]] {
            g.pos.extend(p);
            g.nrm.extend(n);
        }
    }
}

/// Number of samples around a profile: `base`, or enough to resolve layers on a horizontal axis.
pub fn around(base: usize, size: f32, axis_vertical: bool, d: &Deform) -> usize {
    let need = if !axis_vertical && d.ridged() {
        (2.0 * size / d.layer * 4.0).ceil() as usize
    } else {
        0
    };
    need.max(base).min(MAX_ROWS).div_ceil(8) * 8
}

/// A layer-ridged tube (pin outer surface or hole wall). Returns the first and last displaced
/// rings (for caps). `ts` are axial positions; on a vertical axis they are world heights.
#[allow(clippy::too_many_arguments)]
pub fn tube(
    g: &mut Geo,
    f: &Frame,
    square: bool,
    size: f32,
    ts: &[f32],
    n: usize,
    hole: bool,
    d: &Deform,
) -> (Vec<V>, Vec<V>) {
    let mut grid = Vec::with_capacity(ts.len());
    let mut hint = Vec::with_capacity(ts.len());
    for &t in ts {
        let (mut row, mut hrow) = (Vec::with_capacity(n), Vec::with_capacity(n));
        for j in 0..n {
            let (p, n2) = profile(square, size, j as f32 / n as f32 * TAU);
            let out = f.dir(n2);
            let nm = if hole { math::scale(out, -1.0) } else { out };
            row.push(d.displace(f.at(t, p), nm, hole));
            hrow.push(nm);
        }
        grid.push(row);
        hint.push(hrow);
    }
    surface(g, &grid, &hint, true);
    (grid[0].clone(), grid[grid.len() - 1].clone())
}

/// The spec'd layer-ridge cylinder: a printed round pin standing on the bed, with caps.
pub fn ridged_cylinder(d_mm: f32, len: f32, segments: usize, def: &Deform) -> Geo {
    let mut g = Geo::default();
    let f = Frame::vertical([0.0; 3]);
    let ts = rows(0.0, len, def);
    let (r0, r1) = tube(&mut g, &f, false, d_mm, &ts, segments, false, def);
    fan(&mut g, [0.0; 3], &r0, [0.0, -1.0, 0.0]);
    fan(&mut g, [0.0, len, 0.0], &r1, UP);
    g
}

/// Annular end face between two matched rings, lying in a plane with normal `n`. Interior
/// points pick up layer ridges when the face is vertical.
pub fn annulus(g: &mut Geo, inner: &[V], outer: &[V], n: V, d: &Deform, subdiv: usize) {
    let sub = if d.ridged() && n[1].abs() < 0.5 {
        subdiv.max(1)
    } else {
        1
    };
    let mut grid = Vec::new();
    let mut hint = Vec::new();
    for i in 0..=sub {
        let rho = i as f32 / sub as f32;
        let w = (4.0 * rho).min(4.0 * (1.0 - rho)).min(1.0);
        let row: Vec<V> = inner
            .iter()
            .zip(outer)
            .map(|(a, b)| {
                let p = math::add(*a, math::scale(math::sub(*b, *a), rho));
                let q = d.displace(p, n, false);
                math::add(p, math::scale(math::sub(q, p), w))
            })
            .collect();
        hint.push(vec![n; row.len()]);
        grid.push(row);
    }
    surface(g, &grid, &hint, true);
}

/// What the receiving part is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BlockKind {
    Printed,
    Bearing,
}

/// What the inserted part is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PegKind {
    Printed,
    Steel,
    Brass,
}

/// Everything the scene needs, derived from a setup + prediction (pure).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Layout {
    pub square: bool,
    pub horizontal: bool,
    pub block: BlockKind,
    pub peg: PegKind,
    /// Printed (body) hole and pin sizes.
    pub hole_d: f32,
    pub pin_d: f32,
    /// Block cross size (bearing OD) and axial length; hole axial length (shorter if blind).
    pub w: f32,
    pub depth: f32,
    pub hole_depth: f32,
    pub peg_len: f32,
    /// Block centre x.
    pub bx: f32,
    /// Peg base centre at rest (standing on the bed).
    pub peg_rest: V,
    /// Mouth centre and axis pointing into the hole.
    pub mouth: V,
    pub axis_in: V,
    pub block_def: Deform,
    pub peg_def: Deform,
    pub verdict: Verdict,
    pub culprit: Option<Culprit>,
    /// Effective diametral clearance.
    pub clearance: f32,
    /// Body radial gap (hole body − pin) / 2.
    pub gap_r: f32,
    /// Final tip depth past the mouth.
    pub insert: f32,
    pub layer: f32,
    pub ef: f32,
    pub ef_h: f32,
    pub droop: f32,
}

/// Final tip depth past the mouth for a verdict: full depth when it fits or is loose, near the
/// bottom when tight, at the mouth when stuck (or just above the squashed first layers when the
/// elephant foot is to blame).
pub fn insert_depth(
    v: Verdict,
    culprit: Option<Culprit>,
    hole_depth: f32,
    peg_len: f32,
    ef_h: f32,
) -> f32 {
    let full = hole_depth.min(peg_len);
    let above_ef = (full - ef_h).max(0.0);
    match v {
        Verdict::Fits | Verdict::Loose => full,
        Verdict::Tight if culprit == Some(Culprit::ElephantFoot) => above_ef,
        Verdict::Tight => 0.8 * full,
        Verdict::Stuck if culprit == Some(Culprit::ElephantFoot) => above_ef,
        Verdict::Stuck => 0.0,
    }
}

/// Ridge amplitude relative to the layer height (slightly exaggerated so lines read on screen).
const RIDGE: f32 = 0.22;

pub fn layout(s: &Setup, p: &Prediction) -> Layout {
    let square = s.joint.feature() == fit_core::fit::FeatureKind::SquareSlot;
    let horizontal = s.orientation == Orientation::Horizontal && s.joint.hole_printed();
    let hole_d = p.hole_body as f32;
    let pin_d = p.pin as f32;
    let layer = p.layer_mm as f32;
    let ef_h = p.ef_height_mm as f32;
    let ef_on = !s.ef_comp;
    let block = if s.joint.hole_printed() {
        BlockKind::Printed
    } else {
        BlockKind::Bearing
    };
    let peg = match s.joint {
        Joint::SteelShaft => PegKind::Steel,
        Joint::M3Insert => PegKind::Brass,
        _ => PegKind::Printed,
    };
    let big = hole_d.max(pin_d);
    let (w, depth, hole_depth) = match block {
        BlockKind::Bearing => (big * 2.75, (big * 0.875).max(3.0), (big * 0.875).max(3.0)),
        BlockKind::Printed if s.joint == Joint::M3Insert => {
            let w = (big * 2.4).max(big + 6.0);
            (w, 8.0, 6.0)
        }
        BlockKind::Printed => {
            let w = (big * 2.4).max(big + 7.0);
            // Layer-aligned depth so the top rings sit on a layer boundary.
            let dep = ((big * 1.6).max(8.0) / layer).round() * layer;
            (w, dep, dep)
        }
    };
    let peg_len = match peg {
        PegKind::Brass => 5.7,
        _ => ((depth + 5.0) / layer).round() * layer,
    };
    let block_def = Deform {
        layer,
        amp: RIDGE * layer,
        ef: if ef_on && block == BlockKind::Printed {
            p.ef_mm as f32
        } else {
            0.0
        },
        ef_h,
        droop: if horizontal { p.droop_mm as f32 } else { 0.0 },
    };
    let block_def = if block == BlockKind::Bearing {
        Deform::SMOOTH
    } else {
        block_def
    };
    let peg_def = match peg {
        PegKind::Printed => Deform {
            droop: 0.0,
            ef: if ef_on { p.ef_mm as f32 } else { 0.0 },
            ..block_def_with_layer(layer, ef_h)
        },
        PegKind::Steel => Deform::SMOOTH,
        PegKind::Brass => Deform {
            layer: 0.45,
            amp: 0.12,
            ef: 0.0,
            ef_h,
            droop: 0.0,
        },
    };
    let (bx, mouth, axis_in, peg_rest) = if horizontal {
        let mouth_x = -3.0;
        let bx = mouth_x - depth / 2.0;
        let mouth = [mouth_x, w / 2.0, 0.0];
        (
            bx,
            mouth,
            [-1.0, 0.0, 0.0],
            [mouth_x + 6.0 + big, 0.0, w / 2.0 + 4.0],
        )
    } else {
        let bx = -(w / 2.0) - 3.0;
        (
            bx,
            [bx, depth, 0.0],
            [0.0, -1.0, 0.0],
            [5.0 + big, 0.0, 0.0],
        )
    };
    let insert = insert_depth(
        p.verdict,
        p.culprit,
        hole_depth,
        peg_len,
        if block_def.ef > 0.0 { ef_h } else { 0.0 },
    );
    Layout {
        square,
        horizontal,
        block,
        peg,
        hole_d,
        pin_d,
        w,
        depth,
        hole_depth,
        peg_len,
        bx,
        peg_rest,
        mouth,
        axis_in,
        block_def,
        peg_def,
        verdict: p.verdict,
        culprit: p.culprit,
        clearance: p.clearance as f32,
        gap_r: (hole_d - pin_d) / 2.0,
        insert,
        layer,
        ef: p.ef_mm as f32,
        ef_h,
        droop: p.droop_mm as f32,
    }
}

fn block_def_with_layer(layer: f32, ef_h: f32) -> Deform {
    Deform {
        layer,
        amp: RIDGE * layer,
        ef: 0.0,
        ef_h,
        droop: 0.0,
    }
}

/// Exaggeration for the magnified section: ×20, reduced only if that would close the hole.
pub fn magnify_factor(l: &Layout) -> f32 {
    let r = l.hole_d / 2.0;
    let worst = l
        .gap_r
        .abs()
        .max(l.block_def.ef)
        .max(l.block_def.droop)
        .max(1e-4);
    20.0f32.min(0.85 * r / worst).max(1.0)
}

/// Block mesh (printed block with its hole, or a bearing), in world coordinates.
/// `k` multiplies the elephant foot and droop (magnified view).
pub fn block_geo(l: &Layout, k: f32) -> Geo {
    let mut g = Geo::default();
    let d = Deform {
        ef: l.block_def.ef * k,
        droop: l.block_def.droop * k,
        ..l.block_def
    };
    let outer_square = l.block == BlockKind::Printed;
    let base = if l.square { 8 } else { 48 };
    let n = around(base, l.hole_d.max(l.w), !l.horizontal, &d);
    let (f, ts_outer, ts_hole, t_floor) = if l.horizontal {
        let f = Frame::along_x([l.bx - l.depth / 2.0, l.w / 2.0, 0.0]);
        (
            f,
            vec![0.0, l.depth / 2.0, l.depth],
            vec![0.0, l.depth / 2.0, l.depth],
            0.0,
        )
    } else {
        let f = Frame::vertical([l.bx, 0.0, 0.0]);
        let floor = l.depth - l.hole_depth;
        (f, rows(0.0, l.depth, &d), rows(floor, l.depth, &d), floor)
    };
    let (o0, o1) = tube(&mut g, &f, outer_square, l.w, &ts_outer, n, false, &d);
    let (h0, h1) = tube(&mut g, &f, l.square, l.hole_d, &ts_hole, n, true, &d);
    let end = math::scale(f.axis, -1.0);
    // Far end (mouth side is t = depth for vertical, t = depth for horizontal too).
    annulus(&mut g, &h1, &o1, f.axis, &d, 6);
    if t_floor > 0.0 {
        let floor_c = f.at(t_floor, [0.0, 0.0]);
        fan(&mut g, floor_c, &h0, f.axis);
        fan(&mut g, f.o, &o0, end);
    } else {
        annulus(&mut g, &h0, &o0, end, &d, 6);
    }
    if l.block == BlockKind::Bearing {
        // Dark rubber seal between the inner and outer race (per-vertex colour).
        g.col = vec![1.0; g.pos.len()];
        let n0 = g.pos.len();
        let ring = |r: f32| -> Vec<V> {
            (0..n)
                .map(|j| {
                    f.at(
                        l.depth + 0.03,
                        profile(false, 2.0 * r, j as f32 / n as f32 * TAU).0,
                    )
                })
                .collect()
        };
        let (r0, r1) = (l.hole_d / 2.0 + l.w * 0.08, l.w / 2.0 - l.w * 0.07);
        annulus(&mut g, &ring(r0), &ring(r1), UP, &Deform::SMOOTH, 1);
        g.col.extend(std::iter::repeat_n(0.09, g.pos.len() - n0));
    }
    g
}

/// Peg mesh in its local frame: base centre at the origin, axis +y, as printed standing up.
pub fn peg_geo(l: &Layout) -> Geo {
    if !l.square {
        return ridged_cylinder(l.pin_d, l.peg_len, 48, &l.peg_def);
    }
    let mut g = Geo::default();
    let d = l.peg_def;
    let n = if l.square { 8 } else { 48 };
    let f = Frame::vertical([0.0; 3]);
    let ts = rows(0.0, l.peg_len, &d);
    let (r0, r1) = tube(&mut g, &f, l.square, l.pin_d, &ts, n, false, &d);
    fan(&mut g, [0.0; 3], &r0, [0.0, -1.0, 0.0]);
    fan(&mut g, [0.0, l.peg_len, 0.0], &r1, UP);
    g
}

/// Rotation matrix columns for a rotation of `angle` about unit `axis` (Rodrigues).
pub fn rot(axis: V, angle: f32) -> [V; 3] {
    let (s, c) = angle.sin_cos();
    let [x, y, z] = axis;
    let t = 1.0 - c;
    [
        [t * x * x + c, t * x * y + s * z, t * x * z - s * y],
        [t * x * y - s * z, t * y * y + c, t * y * z + s * x],
        [t * x * z + s * y, t * y * z - s * x, t * z * z + c],
    ]
}

fn mat_v(r: &[V; 3], v: V) -> V {
    math::add(
        math::scale(r[0], v[0]),
        math::add(math::scale(r[1], v[1]), math::scale(r[2], v[2])),
    )
}

fn mat_mul(a: &[V; 3], b: &[V; 3]) -> [V; 3] {
    [mat_v(a, b[0]), mat_v(a, b[1]), mat_v(a, b[2])]
}

/// Animation length (s) of the insert, including the settle / wobble.
pub const ANIM_END: f32 = 4.0;

fn smooth(t: f32) -> f32 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Peg pose at animation time `t` (≥ [`ANIM_END`] = final): rotation columns, centre, and the
/// current tip depth past the mouth.
pub fn peg_pose(l: &Layout, t: f32) -> ([V; 3], V, f32) {
    let half = l.peg_len / 2.0;
    let a = l.axis_in;
    let cr = math::dot(UP, a);
    let (q, full_angle) = if cr < -0.999 {
        ([0.0, 0.0, 1.0], PI)
    } else {
        (math::norm(math::cross(UP, a)), cr.clamp(-1.0, 1.0).acos())
    };
    let rest_c = math::add(l.peg_rest, [0.0, half, 0.0]);
    let center_for =
        |s: f32| math::sub(math::add(l.mouth, math::scale(a, s)), math::scale(a, half));
    let approach = center_for(-3.0);
    let lift = (approach[1] - rest_c[1]).max(0.0) + 4.0;
    let raised = math::add(rest_c, [0.0, lift, 0.0]);
    let lerp = |p: V, r: V, k: f32| math::add(p, math::scale(math::sub(r, p), k));
    let (angle, center, s) = if t < 0.6 {
        let k = smooth(t / 0.6);
        (full_angle * k, lerp(rest_c, raised, k), f32::NAN)
    } else if t < 1.2 {
        let k = smooth((t - 0.6) / 0.6);
        (full_angle, lerp(raised, approach, k), f32::NAN)
    } else {
        let k = ((t - 1.2) / 1.2).clamp(0.0, 1.0);
        let e = match l.verdict {
            Verdict::Tight => 1.0 - (1.0 - k).powi(4),
            Verdict::Loose => k * k,
            _ => smooth(k),
        };
        let mut s = -3.0 + (l.insert + 3.0) * e;
        if l.verdict == Verdict::Stuck && t > 2.4 {
            // Bump against the obstruction, then rest.
            let b = (t - 2.4).min(0.8);
            s -= 0.4 * (b * 12.0).sin().abs() * (1.0 - b / 0.8);
        }
        (full_angle, center_for(s), s)
    };
    let mut r = rot(q, angle);
    let mut c = center;
    if l.verdict == Verdict::Loose && t > 2.4 && !s.is_nan() {
        let tw = (t - 2.4).min(ANIM_END - 2.4);
        let phi = wobble_amplitude(l) * (-tw / 1.2).exp() * (TAU * 1.6 * tw).sin();
        // Tilt in the view plane (about z) for both hole orientations.
        let w = rot([0.0, 0.0, 1.0], phi);
        r = mat_mul(&w, &r);
        c = math::add(l.mouth, mat_v(&w, math::sub(c, l.mouth)));
    }
    if t >= ANIM_END && l.verdict == Verdict::Loose {
        // Final pose leans by the free play.
        let w = rot([0.0, 0.0, 1.0], wobble_amplitude(l) * 0.35);
        r = mat_mul(&w, &rot(q, full_angle));
        c = math::add(l.mouth, mat_v(&w, math::sub(center_for(l.insert), l.mouth)));
    }
    (r, c, if s.is_nan() { -99.0 } else { s })
}

/// Tilt (rad) of a loose peg: proportional to the clearance over the engaged length,
/// exaggerated ×4 so it reads, capped at 0.3 rad.
pub fn wobble_amplitude(l: &Layout) -> f32 {
    let engaged = l.insert.max(1.0);
    (4.0 * l.clearance.max(0.0) / engaged).min(0.3)
}

/// Model matrix of the peg mesh for a pose, with a radial scale (magnified view).
pub fn peg_model(l: &Layout, r: &[V; 3], c: V, radial: f32) -> M4 {
    let t = math::sub(c, math::scale(r[1], l.peg_len / 2.0));
    math::basis(r[0], r[1], r[2], [radial, 1.0, radial], t)
}

/// World centre of the peg's exposed end (the one away from the hole) for a pose.
pub fn exposed_end(l: &Layout, r: &[V; 3], c: V) -> V {
    let half = math::scale(r[1], l.peg_len / 2.0);
    let ends = [math::sub(c, half), math::add(c, half)];
    let away = math::scale(l.axis_in, -1.0);
    let score = |p: V| math::dot(p, away) + 1e-3 * p[1];
    if score(ends[0]) >= score(ends[1]) {
        ends[0]
    } else {
        ends[1]
    }
}

/// Project a world point to canvas CSS pixels (y down). `None` when behind the camera.
pub fn project(vp: &M4, p: V, w: f32, h: f32) -> Option<[f32; 2]> {
    let r = |i: usize| vp[i] * p[0] + vp[4 + i] * p[1] + vp[8 + i] * p[2] + vp[12 + i];
    let cw = r(3);
    if cw <= 1e-6 {
        return None;
    }
    Some([(r(0) / cw * 0.5 + 0.5) * w, (0.5 - r(1) / cw * 0.5) * h])
}

/// A draggable size handle on a ring, in canvas CSS pixels.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Handle {
    pub pt: [f32; 2],
    /// Unit screen direction in which dragging grows the size.
    pub dir: [f32; 2],
    pub world: V,
}

/// Handle on the ring (centre, axis, radius): the right-most point on screen, dragged outward.
pub fn ring_handle(vp: &M4, center: V, axis: V, r: f32, w: f32, h: f32) -> Option<Handle> {
    let a = math::norm(axis);
    let helper = if a[1].abs() < 0.9 {
        UP
    } else {
        [1.0, 0.0, 0.0]
    };
    let e1 = math::norm(math::cross(a, helper));
    let e2 = math::cross(a, e1);
    let c = project(vp, center, w, h)?;
    let mut best: Option<Handle> = None;
    for i in 0..48 {
        let th = i as f32 / 48.0 * TAU;
        let world = math::add(
            center,
            math::add(math::scale(e1, r * th.cos()), math::scale(e2, r * th.sin())),
        );
        let Some(pt) = project(vp, world, w, h) else {
            continue;
        };
        if best.is_none_or(|b| pt[0] > b.pt[0]) {
            let d = [pt[0] - c[0], pt[1] - c[1]];
            let len = (d[0] * d[0] + d[1] * d[1]).sqrt();
            let dir = if len > 0.5 {
                [d[0] / len, d[1] / len]
            } else {
                [1.0, 0.0]
            };
            best = Some(Handle { pt, dir, world });
        }
    }
    best
}

/// Index of the handle nearest to `m` within `tol` px.
pub fn pick(m: [f32; 2], handles: &[Option<Handle>], tol: f32) -> Option<usize> {
    let mut best = None;
    let mut bd = tol * tol;
    for (i, h) in handles.iter().enumerate() {
        if let Some(h) = h {
            let d = (h.pt[0] - m[0]).powi(2) + (h.pt[1] - m[1]).powi(2);
            if d <= bd {
                bd = d;
                best = Some(i);
            }
        }
    }
    best
}

/// Round to the 0.05 mm drag step.
pub fn quantize(v: f64) -> f64 {
    (v / STEP_MM).round() * STEP_MM
}

/// New size after dragging a handle from `from` to `to` (outward along `dir` grows), in
/// [`STEP_MM`] steps, never below 0.5 mm.
pub fn drag_size(start: f64, dir: [f32; 2], from: [f32; 2], to: [f32; 2]) -> f64 {
    let along = (to[0] - from[0]) * dir[0] + (to[1] - from[1]) * dir[1];
    let v = quantize(start + f64::from(along) * MM_PER_PX);
    (v * 100.0).round() / 100.0
}

/// End point of a drag that grows the size by `grow` mm (used by the probe hook).
pub fn drag_target(h: &Handle, grow: f64) -> [f32; 2] {
    let px = (grow / MM_PER_PX) as f32 + 1.0;
    [h.pt[0] + h.dir[0] * px, h.pt[1] + h.dir[1] * px]
}

/// One 2D quad of the section: corners (u across the axis, v from the mouth inward).
pub type Quad = [[f32; 2]; 4];

/// Labelled cross-section through the joint axis with everything scaled by `k` around the hole.
#[derive(Clone, Debug, Default)]
pub struct Section {
    pub block: Vec<Quad>,
    pub peg: Vec<Quad>,
    /// Interference (peg inside hole wall), drawn red.
    pub overlap: Vec<Quad>,
    /// Half-size of the hole at the mouth on the +u side and -u side.
    pub r_top: f32,
    pub r_bottom: f32,
    pub r_peg: f32,
    pub tip: f32,
    /// Narrowest half size near the bed end (elephant foot).
    pub r_ef: f32,
}

/// Half-size of the hole at axial position `v` (from the mouth) on side `top` (+u), exaggerated by `k`.
fn hole_half(l: &Layout, v: f32, top: bool, k: f32) -> f32 {
    let mut r = l.hole_d / 2.0;
    if l.block_def.droop > 0.0 && top {
        r -= l.block_def.droop * k;
    }
    if l.block_def.ef > 0.0 && !l.horizontal {
        let y = l.depth - v;
        if y < l.ef_h {
            let t = 1.0 - y / l.ef_h;
            r -= l.block_def.ef * k * t * t;
        }
    }
    r.max(0.05)
}

/// Section through the joint for tip depth `tip` and exaggeration `k` (1 = true scale).
pub fn section(l: &Layout, tip: f32, k: f32) -> Section {
    let r_peg = (l.hole_d / 2.0 - k * l.gap_r).max(0.05);
    let half_w = l.w / 2.0;
    let mut vs: Vec<f32> = vec![0.0];
    if l.block_def.ef > 0.0 && !l.horizontal {
        for i in (0..=8).rev() {
            vs.push(l.depth - l.ef_h * i as f32 / 8.0);
        }
    } else {
        vs.push(l.hole_depth);
    }
    vs.retain(|v| *v <= l.hole_depth + 1e-4);
    vs.dedup_by(|a, b| (*a - *b).abs() < 1e-5);
    let mut s = Section {
        r_peg,
        tip,
        ..Section::default()
    };
    let peg_lo = tip - l.peg_len;
    for w in vs.windows(2) {
        let (v0, v1) = (w[0], w[1]);
        for top in [true, false] {
            let sg = if top { 1.0 } else { -1.0 };
            let (a, b) = (hole_half(l, v0, top, k), hole_half(l, v1, top, k));
            s.block.push([
                [sg * a, v0],
                [sg * half_w, v0],
                [sg * half_w, v1],
                [sg * b, v1],
            ]);
            // Interference where the peg body is wider than the hole here.
            let (lo, hi) = (v0.max(peg_lo).max(0.0), v1.min(tip));
            if hi > lo && r_peg > a.min(b) + 1e-4 {
                let (ra, rb) = (hole_half(l, lo, top, k), hole_half(l, hi, top, k));
                if r_peg > ra.min(rb) {
                    s.overlap.push([
                        [sg * ra.min(r_peg), lo],
                        [sg * r_peg, lo],
                        [sg * r_peg, hi],
                        [sg * rb.min(r_peg), hi],
                    ]);
                }
            }
        }
    }
    if l.hole_depth < l.depth {
        s.block.push([
            [-half_w, l.hole_depth],
            [half_w, l.hole_depth],
            [half_w, l.depth],
            [-half_w, l.depth],
        ]);
    }
    s.peg.push([
        [-r_peg, peg_lo],
        [r_peg, peg_lo],
        [r_peg, tip],
        [-r_peg, tip],
    ]);
    s.r_top = hole_half(l, 0.0, true, k);
    s.r_bottom = hole_half(l, 0.0, false, k);
    s.r_ef = hole_half(l, l.hole_depth, false, k);
    s
}

/// In-plane axis across the hole for the section (top side for horizontal holes is +y).
pub fn section_u(l: &Layout) -> V {
    if l.horizontal {
        UP
    } else {
        [1.0, 0.0, 0.0]
    }
}

/// Map a section point to world coordinates.
pub fn section_world(l: &Layout, p: [f32; 2], lift: f32) -> V {
    let u = section_u(l);
    let toward = [0.0, 0.0, 1.0];
    math::add(
        l.mouth,
        math::add(
            math::scale(l.axis_in, p[1]),
            math::add(math::scale(u, p[0]), math::scale(toward, lift)),
        ),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use fit_core::setup::presets;
    use fit_core::Profile;

    fn lay(i: usize) -> Layout {
        let s = presets()[i].setup;
        layout(&s, &s.predict(&Profile::preset(s.process)))
    }

    fn radius_at(g: &Geo, y: f32) -> (f32, f32) {
        let mut lo = f32::MAX;
        let mut hi = 0.0f32;
        for p in g.pos.chunks(3) {
            if (p[1] - y).abs() < 1e-4 {
                let r = (p[0] * p[0] + p[2] * p[2]).sqrt();
                lo = lo.min(r);
                hi = hi.max(r);
            }
        }
        (lo, hi)
    }

    #[test]
    fn ridged_cylinder_has_layer_lines_flare_and_bounded_size() {
        let d = Deform {
            layer: 0.2,
            amp: 0.05,
            ef: 0.2,
            ef_h: 0.4,
            droop: 0.0,
        };
        let g = ridged_cylinder(5.0, 10.0, 48, &d);
        assert!(g.idx.is_empty() && g.pos.len() == g.nrm.len());
        // Layer boundary (groove) vs mid-layer (bulge) well above the elephant foot.
        let groove = radius_at(&g, 5.0).1;
        let bulge = radius_at(&g, 5.1).1;
        assert!((bulge - groove - 0.05).abs() < 1e-3, "{groove} {bulge}");
        // Elephant foot flares the first layer out by ~ef.
        let foot = radius_at(&g, 0.0).1;
        assert!((foot - (2.5 - 0.025 + 0.2)).abs() < 1e-3, "{foot}");
        for n in g.nrm.chunks(3) {
            assert!((n[0] * n[0] + n[1] * n[1] + n[2] * n[2] - 1.0).abs() < 1e-3);
        }
        // Resin's 0.05 mm layers stay bounded (rows capped, ridges dropped).
        let resin = Deform {
            layer: 0.05,
            amp: 0.011,
            ef: 0.1,
            ef_h: 0.3,
            droop: 0.0,
        };
        let r = rows(0.0, 40.0, &resin);
        assert!(r.len() <= MAX_ROWS + 2, "{}", r.len());
        assert!(rows(0.0, 10.0, &d).len() > 150);
        let big = ridged_cylinder(5.0, 40.0, 48, &resin);
        assert!(big.pos.len() / 3 < 200_000);
    }

    #[test]
    fn horizontal_hole_ceiling_droops() {
        let d = Deform {
            layer: 0.2,
            amp: 0.0,
            ef: 0.0,
            ef_h: 0.4,
            droop: 0.15,
        };
        let mut g = Geo::default();
        let f = Frame::along_x([0.0, 5.0, 0.0]);
        let (r0, _) = tube(&mut g, &f, false, 5.0, &[0.0, 4.0], 64, true, &d);
        let top = r0.iter().map(|p| p[1]).fold(f32::MIN, f32::max);
        let bottom = r0.iter().map(|p| p[1]).fold(f32::MAX, f32::min);
        assert!((top - (7.5 - 0.15)).abs() < 1e-4, "{top}");
        assert!((bottom - 2.5).abs() < 1e-4, "{bottom}");
        // Hole walls point into the hole: normals face the axis.
        let mid = [g.pos[0], g.pos[1], g.pos[2]];
        let n = [g.nrm[0], g.nrm[1], g.nrm[2]];
        assert!(math::dot(n, math::sub([mid[0], 5.0, 0.0], mid)) > 0.0);
    }

    #[test]
    fn insert_depth_follows_the_verdict() {
        let (d, l, e) = (10.0, 15.0, 0.4);
        assert_eq!(insert_depth(Verdict::Fits, None, d, l, e), 10.0);
        assert_eq!(
            insert_depth(Verdict::Loose, Some(Culprit::Hole), d, l, e),
            10.0
        );
        assert_eq!(
            insert_depth(Verdict::Stuck, Some(Culprit::Hole), d, l, e),
            0.0
        );
        assert!(
            (insert_depth(Verdict::Stuck, Some(Culprit::ElephantFoot), d, l, e) - 9.6).abs() < 1e-6
        );
        let t = insert_depth(Verdict::Tight, Some(Culprit::Pin), d, l, e);
        assert!(t > 5.0 && t < 10.0);
        // A short insert stops flush with its own length.
        assert_eq!(insert_depth(Verdict::Fits, None, 6.0, 5.7, e), 5.7);
        // Layouts of the presets.
        assert_eq!(lay(0).insert, lay(0).depth);
        assert_eq!(lay(1).insert, 0.0);
        let ef = lay(4);
        assert!((ef.insert - (ef.depth - ef.ef_h)).abs() < 1e-5);
    }

    #[test]
    fn animation_ends_at_the_insert_depth() {
        for i in 0..presets().len() {
            let l = lay(i);
            let (r, c, s) = peg_pose(&l, ANIM_END + 1.0);
            assert!((s - l.insert).abs() < 1e-4, "{i}");
            // Tip sits at mouth + axis · insert (the loose one leans about the mouth).
            let tip = math::add(c, math::scale(r[1], l.peg_len / 2.0));
            let want = math::add(l.mouth, math::scale(l.axis_in, l.insert));
            if l.verdict != Verdict::Loose {
                let d = math::sub(tip, want);
                assert!(math::dot(d, d) < 1e-6, "{i}: {tip:?} vs {want:?}");
            }
            // Rest pose stands on the bed.
            let (r0, c0, _) = peg_pose(&l, 0.0);
            let base = math::sub(c0, math::scale(r0[1], l.peg_len / 2.0));
            assert!(base[1].abs() < 1e-5);
        }
        let loose = lay(3);
        assert!(wobble_amplitude(&loose) > 0.05);
        assert!(wobble_amplitude(&lay(0)) < wobble_amplitude(&loose));
    }

    #[test]
    fn picking_and_drag_math() {
        let vp = math::mul(
            &math::perspective(0.8, 1.5, 1.0, 500.0),
            &math::look_at([30.0, 40.0, 60.0], [0.0, 5.0, 0.0], UP),
        );
        let (w, h) = (900.0, 600.0);
        let hd = ring_handle(&vp, [0.0, 10.0, 0.0], UP, 2.5, w, h).unwrap();
        let c = project(&vp, [0.0, 10.0, 0.0], w, h).unwrap();
        // The handle is right of the centre and dragging outward points away from it.
        assert!(hd.pt[0] > c[0]);
        assert!((hd.dir[0] * hd.dir[0] + hd.dir[1] * hd.dir[1] - 1.0).abs() < 1e-4);
        let to = drag_target(&hd, 0.3);
        assert!((drag_size(5.0, hd.dir, hd.pt, to) - 5.3).abs() < 1e-9);
        assert!(
            (drag_size(
                5.0,
                hd.dir,
                hd.pt,
                [hd.pt[0] - hd.dir[0] * 10.0, hd.pt[1] - hd.dir[1] * 10.0]
            ) - 4.9)
                .abs()
                < 1e-9
        );
        // 0.05 mm steps.
        assert!((drag_size(5.0, [1.0, 0.0], [0.0, 0.0], [3.0, 0.0]) - 5.05).abs() < 1e-9);
        let other = Some(Handle {
            pt: [hd.pt[0] + 40.0, hd.pt[1]],
            ..hd
        });
        assert_eq!(
            pick([hd.pt[0] + 3.0, hd.pt[1]], &[Some(hd), other], 12.0),
            Some(0)
        );
        assert_eq!(
            pick([hd.pt[0] + 38.0, hd.pt[1]], &[Some(hd), other], 12.0),
            Some(1)
        );
        assert_eq!(pick([0.0, 0.0], &[Some(hd), None], 12.0), None);
        assert!(
            project(&vp, [30.0, 40.0, 70.0], w, h).is_none(),
            "behind the camera"
        );
    }

    #[test]
    fn section_shows_gap_lip_and_interference() {
        let ok = lay(0);
        let k = magnify_factor(&ok);
        assert_eq!(k, 20.0);
        let s = section(&ok, ok.insert, k);
        // Gap exaggerated ×20.
        assert!(((s.r_top - s.r_peg) - 20.0 * ok.gap_r).abs() < 1e-4);
        assert!(s.overlap.is_empty());
        let stuck = lay(1);
        let s = section(&stuck, 2.0, 1.0);
        assert!(!s.overlap.is_empty(), "pin wider than hole");
        let ef = lay(4);
        let s = section(&ef, ef.insert, 1.0);
        assert!(
            (s.r_top - s.r_ef - 0.2).abs() < 1e-4,
            "lip of one elephant foot per side"
        );
        let side = lay(5);
        let s = section(&side, side.insert, 1.0);
        assert!(
            (s.r_bottom - s.r_top - 0.15).abs() < 1e-4,
            "droop on the ceiling only"
        );
        // Meshes build for every preset.
        for i in 0..presets().len() {
            let l = lay(i);
            assert!(!block_geo(&l, 1.0).pos.is_empty());
            assert!(!peg_geo(&l).pos.is_empty());
        }
    }
}
