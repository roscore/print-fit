//! 2D fallback when WebGL2 is unavailable: the joint's cross-section as SVG (gap exaggerated),
//! with the same size handles and probe hook as the 3D view.
use crate::render::{esc, mm};
use crate::view3d::geom::{self, Handle, Quad};
use crate::view3d::Target;
use fit_core::setup::{Prediction, Setup};
use web_sys::HtmlElement;

const W: f32 = 420.0;
const H: f32 = 300.0;

pub struct View2d {
    el: HtmlElement,
    /// Handles in SVG units (pin, hole).
    handles: [Option<Handle>; 2],
    sizes: (f64, f64),
    drag: Option<(Target, f64, [f32; 2], [f32; 2])>,
}

/// SVG for a setup (pure; also used by tests). Returns the markup and the handles in SVG units.
pub fn svg(s: &Setup, p: &Prediction, caption: &str) -> (String, [Option<Handle>; 2]) {
    let l = geom::layout(s, p);
    let k = geom::magnify_factor(&l);
    let sec = geom::section(&l, l.insert, k);
    let span_v = l.depth.max(sec.tip) + (l.peg_len - sec.tip).max(0.0) + 2.0;
    let span_u = l.w + 2.0;
    let sc = ((W - 40.0) / if l.horizontal { span_v } else { span_u })
        .min((H - 60.0) / if l.horizontal { span_u } else { span_v });
    let peg_out = (l.peg_len - sec.tip).max(0.0);
    let map = |q: [f32; 2]| -> [f32; 2] {
        if l.horizontal {
            let x_mouth = 20.0 + (l.depth + 1.0) * sc;
            [x_mouth - q[1] * sc, H / 2.0 - 10.0 - q[0] * sc]
        } else {
            [W / 2.0 + q[0] * sc, 25.0 + (peg_out + 1.0) * sc + q[1] * sc]
        }
    };
    let poly = |q: &Quad, cls: &str| {
        let pts: Vec<String> = q
            .iter()
            .map(|c| {
                let m = map(*c);
                format!("{:.1},{:.1}", m[0], m[1])
            })
            .collect();
        format!("<polygon class=\"{cls}\" points=\"{}\"/>", pts.join(" "))
    };
    let mut out = format!("<svg viewBox=\"0 0 {W} {H}\" xmlns=\"http://www.w3.org/2000/svg\" role=\"img\" class=\"sec2d v-{}\">", p.verdict.id());
    for q in &sec.block {
        out += &poly(q, "svg-part");
    }
    for q in &sec.peg {
        out += &poly(q, "svg-shaft");
    }
    for q in &sec.overlap {
        out += &poly(q, "svg-overlap");
    }
    let pin_pt = map([sec.r_peg, sec.tip - l.peg_len]);
    let hole_pt = map([sec.r_top, 0.0]);
    let dir = if l.horizontal {
        [0.0, -1.0]
    } else {
        [1.0, 0.0]
    };
    let handles = [
        Some(Handle {
            pt: pin_pt,
            dir,
            world: [0.0; 3],
        }),
        Some(Handle {
            pt: hole_pt,
            dir,
            world: [0.0; 3],
        }),
    ];
    for (i, h) in handles.iter().flatten().enumerate() {
        out += &format!(
            "<circle class=\"h2d h2d-{}\" cx=\"{:.1}\" cy=\"{:.1}\" r=\"7\"/>",
            if i == 0 { "pin" } else { "hole" },
            h.pt[0],
            h.pt[1]
        );
    }
    let gap = (p.hole_body - p.pin) / 2.0;
    out += &format!(
        "<text class=\"svg-text\" x=\"{}\" y=\"{}\" text-anchor=\"middle\">{} · {} {} mm · ×{:.0}</text>",
        W / 2.0,
        H - 12.0,
        esc(caption),
        if gap < 0.0 { "−" } else { "" },
        mm(gap.abs()),
        k
    );
    out += "</svg>";
    (out, handles)
}

impl View2d {
    pub fn new(el: HtmlElement) -> View2d {
        View2d {
            el,
            handles: [None, None],
            sizes: (5.0, 5.0),
            drag: None,
        }
    }

    pub fn set_scene(&mut self, s: &Setup, p: &Prediction, caption: &str) {
        let (markup, handles) = svg(s, p, caption);
        self.el.set_inner_html(&markup);
        self.handles = handles;
        self.sizes = (s.pin_size(), s.hole_size());
    }

    /// SVG unit → client px scale and offset.
    fn mapping(&self) -> Option<(f32, [f32; 2])> {
        let svg = self.el.first_element_child()?;
        let r = svg.get_bounding_client_rect();
        let k = (r.width() as f32 / W).min(r.height() as f32 / H);
        // preserveAspectRatio xMidYMid meet.
        let ox = r.left() as f32 + (r.width() as f32 - W * k) / 2.0;
        let oy = r.top() as f32 + (r.height() as f32 - H * k) / 2.0;
        Some((k, [ox, oy]))
    }

    fn client_handles(&self) -> [Option<Handle>; 2] {
        let Some((k, o)) = self.mapping() else {
            return [None, None];
        };
        self.handles.map(|h| {
            h.map(|h| Handle {
                pt: [o[0] + h.pt[0] * k, o[1] + h.pt[1] * k],
                ..h
            })
        })
    }

    pub fn probe(&self, name: &str) -> Option<([f32; 2], [f32; 2])> {
        let i = match name {
            "pin-size" => 0,
            "hole-size" => 1,
            _ => return None,
        };
        let h = self.client_handles()[i]?;
        Some((h.pt, geom::drag_target(&h, 0.3)))
    }

    pub fn pointer_down(&mut self, x: f32, y: f32) -> bool {
        let hs = self.client_handles();
        if let Some(i) = geom::pick([x, y], &hs, 18.0) {
            let h = hs[i].unwrap_or(Handle {
                pt: [x, y],
                dir: [1.0, 0.0],
                world: [0.0; 3],
            });
            let (t, start) = if i == 0 {
                (Target::Pin, self.sizes.0)
            } else {
                (Target::Hole, self.sizes.1)
            };
            self.drag = Some((t, start, h.dir, [x, y]));
            return true;
        }
        false
    }

    pub fn pointer_move(&mut self, x: f32, y: f32) -> Option<(Target, f64)> {
        let (t, start, dir, from) = self.drag?;
        Some((t, geom::drag_size(start, dir, from, [x, y])))
    }

    pub fn pointer_up(&mut self) -> Option<Target> {
        self.drag.take().map(|d| d.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use fit_core::setup::presets;
    use fit_core::Profile;

    #[test]
    fn svg_for_every_preset_with_handles() {
        for p in presets() {
            let pr = p.setup.predict(&Profile::preset(p.setup.process));
            let (s, h) = svg(&p.setup, &pr, "x");
            assert!(s.starts_with("<svg") && s.ends_with("</svg>"));
            assert!(h.iter().all(|h| h.is_some()));
            for hd in h.iter().flatten() {
                assert!(
                    hd.pt[0] > 0.0 && hd.pt[0] < W && hd.pt[1] > 0.0 && hd.pt[1] < H,
                    "{} {:?}",
                    p.name,
                    hd.pt
                );
            }
        }
    }
}
