//! Real-setup model: "I modelled this hole and this pin. Printed on MY printer with MY material,
//! will it go in?"
//!
//! A [`Setup`] is the whole real-world situation: process (printer), material, joint type, print
//! orientation of the hole, CAD sizes and the intended use. [`Setup::predict`] turns it into
//! printed sizes, an effective clearance, a verdict, the part to blame and one concrete fix.
//!
//! # Printed sizes
//!
//! The existing [`Profile`] compensation is used unchanged, with the material's generic deltas
//! added on top (see [`Material::delta`]):
//!
//! ```text
//! k          = 1 − (profile shrink % + material shrink %) / 100
//! hole_body  = hole_cad · k − (profile hole shrink + material hole delta)
//! pin        = pin_cad  · k + (profile pin growth  + material pin delta)
//! ```
//!
//! A bought part (steel shaft, bearing bore, brass insert) keeps its real size (`nominal_mm`).
//!
//! Two local effects shrink a printed hole further:
//! * **elephant foot** — a vertical *through* hole opens onto the bed, so its first layers squash
//!   inward by the profile's elephant foot on each side (`2 · ef` diametral) unless the slicer's
//!   elephant-foot compensation is on;
//! * **droop** — a horizontal hole's ceiling sags by the profile's droop, reducing its vertical size.
//!
//! The effective diametral clearance is the literal minimum over the named sections of the joint:
//! `c = min(body, mouth, ceiling) − pin`.
//!
//! # Verdict thresholds
//!
//! Derived from [`fit_clearance`] of the chosen process, using the mid-points between the table's
//! classes (P = press range, S/L/O/F = snug/slide/loose/free-spin nominal):
//!
//! | verdict      | clearance `c`                     | FDM 0.4         | FDM 0.6          | resin            |
//! |--------------|-----------------------------------|-----------------|------------------|------------------|
//! | 안 들어감    | `c < P.min`                       | < −0.05         | < −0.05          | < −0.03          |
//! | 빡빡함       | `P.min ≤ c < (S+L)/2`             | −0.05 … 0.15    | −0.05 … 0.20     | −0.03 … 0.075    |
//! | 쏙 끼워짐    | `(S+L)/2 ≤ c ≤ F + (F−O)/2`       | 0.15 … 0.45     | 0.20 … 0.575     | 0.075 … 0.225    |
//! | 헐거움       | `c > F + (F−O)/2`                 | > 0.45          | > 0.575          | > 0.225          |
//!
//! Intended-use bands partition the same range: 압입/고정 `[P.min, (P.max+S)/2)`,
//! 빡빡함 `[(P.max+S)/2, (S+L)/2)`, 슬라이드 `[(S+L)/2, (L+O)/2)`, 회전 `[(L+O)/2, F+(F−O)/2]`.
//!
//! Every number here is a generic starting point; print a test coupon for your own printer.

use crate::fit::{
    compute_fit, fit_clearance, printed_hole, printed_pin, Datum, FeatureKind, FitClass, FitInput,
};
use crate::profile::{Process, Profile};

/// Tolerance for threshold comparisons (mm).
const EPS: f64 = 1e-6;

/// Layer height used for the scene's layer lines and the elephant-foot height.
pub fn layer_height(process: Process) -> f64 {
    match process {
        Process::Fdm04 => 0.2,
        Process::Fdm06 => 0.3,
        Process::ResinMsla => 0.05,
    }
}

/// Height of the squashed first layers (elephant foot), mm.
pub fn elephant_foot_height(process: Process) -> f64 {
    (2.0 * layer_height(process)).max(0.3)
}

/// Generic material behaviour on top of the printer profile.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Material {
    Pla,
    Petg,
    AbsAsa,
    Tpu,
    StdResin,
}

/// Material deltas added to the profile. Approximate community values, not measurements.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MaterialDelta {
    /// Extra uniform shrink, percent.
    pub shrink_pct: f64,
    /// Extra diametral hole shrink, mm.
    pub hole_shrink_mm: f64,
    /// Extra diametral pin growth, mm.
    pub pin_grow_mm: f64,
}

impl Material {
    pub const ALL: [Material; 5] = [
        Material::Pla,
        Material::Petg,
        Material::AbsAsa,
        Material::Tpu,
        Material::StdResin,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Material::Pla => "pla",
            Material::Petg => "petg",
            Material::AbsAsa => "abs",
            Material::Tpu => "tpu",
            Material::StdResin => "resin",
        }
    }

    pub fn from_id(id: &str) -> Option<Material> {
        Material::ALL.into_iter().find(|m| m.id() == id)
    }

    pub fn is_resin(self) -> bool {
        self == Material::StdResin
    }

    /// Approximate generic deltas (PLA is the baseline the process presets assume):
    ///
    /// | material  | shrink % | hole shrink mm | pin growth mm |
    /// |-----------|----------|----------------|---------------|
    /// | PLA       | 0.0      | 0.00           | 0.00          |
    /// | PETG      | 0.2      | 0.05           | 0.03          |
    /// | ABS/ASA   | 0.7      | 0.02           | 0.00          |
    /// | TPU       | 0.2      | 0.10           | 0.05          |
    /// | 표준 레진 | 0.3      | 0.02           | 0.02          |
    pub fn delta(self) -> MaterialDelta {
        let (shrink_pct, hole_shrink_mm, pin_grow_mm) = match self {
            Material::Pla => (0.0, 0.0, 0.0),
            Material::Petg => (0.2, 0.05, 0.03),
            Material::AbsAsa => (0.7, 0.02, 0.0),
            Material::Tpu => (0.2, 0.10, 0.05),
            Material::StdResin => (0.3, 0.02, 0.02),
        };
        MaterialDelta {
            shrink_pct,
            hole_shrink_mm,
            pin_grow_mm,
        }
    }

    /// A material that makes sense for the process (resin for MSLA, PLA for FDM).
    pub fn default_for(process: Process) -> Material {
        if process.is_resin() {
            Material::StdResin
        } else {
            Material::Pla
        }
    }
}

/// What is being joined.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Joint {
    /// 둥근 핀 + 구멍: both printed.
    RoundPin,
    /// 사각 탭 + 슬롯: both printed.
    SquareTab,
    /// 기성품 쇠축 + 출력 구멍: steel shaft at its real size, printed hole.
    SteelShaft,
    /// 기성품 베어링 + 출력 축: bearing bore at its real size, printed shaft.
    Bearing,
    /// M3 열압입 인서트 구멍: blind printed hole for a brass heat-set insert. The insert's smooth
    /// pilot (nominal, typically 4.0 mm for M3) should sit snugly before it is melted in.
    M3Insert,
}

impl Joint {
    pub const ALL: [Joint; 5] = [
        Joint::RoundPin,
        Joint::SquareTab,
        Joint::SteelShaft,
        Joint::Bearing,
        Joint::M3Insert,
    ];

    pub fn id(self) -> &'static str {
        match self {
            Joint::RoundPin => "round",
            Joint::SquareTab => "square",
            Joint::SteelShaft => "steel",
            Joint::Bearing => "bearing",
            Joint::M3Insert => "insert",
        }
    }

    pub fn from_id(id: &str) -> Option<Joint> {
        Joint::ALL.into_iter().find(|j| j.id() == id)
    }

    pub fn feature(self) -> FeatureKind {
        if self == Joint::SquareTab {
            FeatureKind::SquareSlot
        } else {
            FeatureKind::RoundHole
        }
    }

    pub fn hole_printed(self) -> bool {
        self != Joint::Bearing
    }

    pub fn pin_printed(self) -> bool {
        !matches!(self, Joint::SteelShaft | Joint::M3Insert)
    }

    pub fn datum(self) -> Datum {
        match (self.hole_printed(), self.pin_printed()) {
            (true, true) => Datum::Split,
            (true, false) => Datum::ShaftFixed,
            _ => Datum::HoleFixed,
        }
    }

    /// Through holes open onto the bed (elephant foot); the insert hole is blind from the top.
    pub fn through_hole(self) -> bool {
        self != Joint::M3Insert
    }

    /// Typical nominal size for this joint (mm).
    pub fn default_nominal(self) -> f64 {
        match self {
            Joint::Bearing => 8.0,
            Joint::M3Insert => 4.0,
            _ => 5.0,
        }
    }

    /// Typical intended use for this joint.
    pub fn default_use(self) -> Use {
        match self {
            Joint::Bearing => Use::Snug,
            Joint::M3Insert => Use::Press,
            Joint::SteelShaft => Use::Rotate,
            _ => Use::Slide,
        }
    }
}

/// Hole axis relative to the bed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Orientation {
    /// 세로: axis perpendicular to the bed.
    Vertical,
    /// 가로: axis parallel to the bed (the ceiling droops).
    Horizontal,
}

impl Orientation {
    pub const ALL: [Orientation; 2] = [Orientation::Vertical, Orientation::Horizontal];

    pub fn id(self) -> &'static str {
        match self {
            Orientation::Vertical => "vertical",
            Orientation::Horizontal => "horizontal",
        }
    }

    pub fn from_id(id: &str) -> Option<Orientation> {
        Orientation::ALL.into_iter().find(|o| o.id() == id)
    }
}

/// Intended use of the joint.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Use {
    /// 압입/고정
    Press,
    /// 빡빡함
    Snug,
    /// 슬라이드
    Slide,
    /// 회전
    Rotate,
}

impl Use {
    pub const ALL: [Use; 4] = [Use::Press, Use::Snug, Use::Slide, Use::Rotate];

    pub fn id(self) -> &'static str {
        match self {
            Use::Press => "press",
            Use::Snug => "snug",
            Use::Slide => "slide",
            Use::Rotate => "rotate",
        }
    }

    pub fn from_id(id: &str) -> Option<Use> {
        Use::ALL.into_iter().find(|u| u.id() == id)
    }

    /// Fit class of the existing table used for the target clearance.
    pub fn class(self) -> FitClass {
        match self {
            Use::Press => FitClass::Press,
            Use::Snug => FitClass::Snug,
            Use::Slide => FitClass::Slide,
            Use::Rotate => FitClass::FreeSpin,
        }
    }
}

/// The big answer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Verdict {
    /// 쏙 끼워짐
    Fits,
    /// 빡빡함 (힘주면 들어감)
    Tight,
    /// 안 들어감
    Stuck,
    /// 헐거움
    Loose,
}

impl Verdict {
    pub fn id(self) -> &'static str {
        match self {
            Verdict::Fits => "fits",
            Verdict::Tight => "tight",
            Verdict::Stuck => "stuck",
            Verdict::Loose => "loose",
        }
    }

    /// Exact Korean verdict word.
    pub fn ko(self) -> &'static str {
        match self {
            Verdict::Fits => "쏙 끼워짐",
            Verdict::Tight => "빡빡함",
            Verdict::Stuck => "안 들어감",
            Verdict::Loose => "헐거움",
        }
    }
}

/// What eats the clearance most (or, for a loose joint, what is too big/small).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Culprit {
    Hole,
    Pin,
    ElephantFoot,
    Droop,
}

impl Culprit {
    pub fn id(self) -> &'static str {
        match self {
            Culprit::Hole => "hole",
            Culprit::Pin => "pin",
            Culprit::ElephantFoot => "ef",
            Culprit::Droop => "droop",
        }
    }
}

/// Clearance thresholds for one process (see the module docs).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Bands {
    /// Below this: 안 들어감. Also the low end of the press band.
    pub press_lo: f64,
    pub snug_lo: f64,
    /// Below this (and ≥ `press_lo`): 빡빡함. Also the low end of the slide band.
    pub slide_lo: f64,
    pub rotate_lo: f64,
    /// Above this: 헐거움.
    pub loose_above: f64,
}

impl Bands {
    pub fn for_process(process: Process) -> Bands {
        let n = |c| fit_clearance(process, c).nominal();
        let press = fit_clearance(process, FitClass::Press);
        let (s, l, o, f) = (
            n(FitClass::Snug),
            n(FitClass::Slide),
            n(FitClass::Loose),
            n(FitClass::FreeSpin),
        );
        Bands {
            press_lo: press.min,
            snug_lo: (press.max + s) / 2.0,
            slide_lo: (s + l) / 2.0,
            rotate_lo: (l + o) / 2.0,
            loose_above: f + (f - o) / 2.0,
        }
    }

    pub fn verdict(&self, c: f64) -> Verdict {
        if c < self.press_lo - EPS {
            Verdict::Stuck
        } else if c < self.slide_lo - EPS {
            Verdict::Tight
        } else if c <= self.loose_above + EPS {
            Verdict::Fits
        } else {
            Verdict::Loose
        }
    }

    /// `[lo, hi)` clearance band of an intended use.
    pub fn use_band(&self, u: Use) -> (f64, f64) {
        match u {
            Use::Press => (self.press_lo, self.snug_lo),
            Use::Snug => (self.snug_lo, self.slide_lo),
            Use::Slide => (self.slide_lo, self.rotate_lo),
            Use::Rotate => (self.rotate_lo, self.loose_above + 2.0 * EPS),
        }
    }
}

/// One concrete action.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Fix {
    /// Already right for the intended use.
    None,
    /// Turn on the slicer's first-layer elephant-foot compensation (value in mm).
    ElephantFootComp { mm: f64 },
    /// Change the CAD hole/slot size.
    Hole { from: f64, to: f64 },
    /// Change the CAD pin/tab size.
    Pin { from: f64, to: f64 },
    /// No single change of one printed size gets there.
    Unreachable,
}

impl Fix {
    pub fn apply(&self, s: &Setup) -> Setup {
        let mut s = *s;
        match *self {
            Fix::ElephantFootComp { .. } => s.ef_comp = true,
            Fix::Hole { to, .. } => s.hole_cad_mm = to,
            Fix::Pin { to, .. } => s.pin_cad_mm = to,
            Fix::None | Fix::Unreachable => {}
        }
        s
    }
}

/// CAD sizes recommended for the intended use (from [`compute_fit`] on the effective profile,
/// plus an allowance for elephant foot / droop).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Recommendation {
    pub hole_cad: f64,
    pub pin_cad: f64,
    /// Target printed diametral clearance.
    pub clearance: f64,
    pub hole_printed: bool,
    pub pin_printed: bool,
}

/// The real setup.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Setup {
    pub process: Process,
    pub material: Material,
    pub joint: Joint,
    pub orientation: Orientation,
    pub use_: Use,
    /// Design size; for a bought part (steel shaft, bearing bore, insert pilot) its real size.
    pub nominal_mm: f64,
    /// CAD hole/slot size (ignored when the hole is a bought part).
    pub hole_cad_mm: f64,
    /// CAD pin/tab size (ignored when the pin is a bought part).
    pub pin_cad_mm: f64,
    /// Slicer first-layer elephant-foot compensation is on.
    pub ef_comp: bool,
}

impl Default for Setup {
    fn default() -> Self {
        presets()[0].setup
    }
}

/// Result of [`Setup::predict`]. Sizes in mm (diametral).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Prediction {
    /// Printed hole away from the bed / ceiling.
    pub hole_body: f64,
    /// Hole size where the effects bite most (= body − elephant foot − droop).
    pub hole_min: f64,
    pub pin: f64,
    /// Effective diametral clearance `hole_min − pin`.
    pub clearance: f64,
    /// Diametral losses relative to the CAD sizes (0 for bought parts).
    pub hole_loss: f64,
    pub pin_loss: f64,
    pub ef_loss: f64,
    pub droop_loss: f64,
    /// Scale factor of the effective profile.
    pub scale: f64,
    pub verdict: Verdict,
    pub matches_use: bool,
    /// −1 too tight for the use, 0 right, +1 too loose.
    pub use_direction: i8,
    pub culprit: Option<Culprit>,
    pub fix: Fix,
    pub recommended: Option<Recommendation>,
    pub layer_mm: f64,
    pub ef_height_mm: f64,
    /// Elephant foot per side of the profile (shown even when compensated).
    pub ef_mm: f64,
    pub droop_mm: f64,
}

fn round2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

impl Setup {
    /// Profile used for this setup: the user's active profile when it is for the same process,
    /// otherwise the process preset.
    pub fn base_profile(&self, active: &Profile) -> Profile {
        if active.process == self.process {
            active.clone()
        } else {
            Profile::preset(self.process)
        }
    }

    /// Base profile plus the material deltas.
    pub fn effective_profile(&self, base: &Profile) -> Profile {
        let d = self.material.delta();
        Profile {
            material_shrink_pct: base.material_shrink_pct + d.shrink_pct,
            hole_shrink_mm: base.hole_shrink_mm + d.hole_shrink_mm,
            pin_grow_mm: base.pin_grow_mm + d.pin_grow_mm,
            ..base.clone()
        }
    }

    /// Hole size actually used: CAD for a printed hole, real size for a bought one.
    pub fn hole_size(&self) -> f64 {
        if self.joint.hole_printed() {
            self.hole_cad_mm
        } else {
            self.nominal_mm
        }
    }

    pub fn pin_size(&self) -> f64 {
        if self.joint.pin_printed() {
            self.pin_cad_mm
        } else {
            self.nominal_mm
        }
    }

    pub fn is_valid(&self) -> bool {
        let ok = |v: f64| v.is_finite() && (0.3..=200.0).contains(&v);
        ok(self.nominal_mm) && ok(self.hole_size()) && ok(self.pin_size())
    }

    /// Set the process and keep the material sensible for it.
    pub fn set_process(&mut self, p: Process) {
        self.process = p;
        if p.is_resin() != self.material.is_resin() {
            self.material = Material::default_for(p);
        }
    }

    /// Set the material and switch process family if needed.
    pub fn set_material(&mut self, m: Material) {
        self.material = m;
        if m.is_resin() != self.process.is_resin() {
            self.process = if m.is_resin() {
                Process::ResinMsla
            } else {
                Process::Fdm04
            };
        }
    }

    /// Change joint type; nominal and use jump to the joint's typical values when they change family.
    pub fn set_joint(&mut self, j: Joint, base: &Profile) {
        if j == self.joint {
            return;
        }
        let bought_changed = (j.hole_printed(), j.pin_printed())
            != (self.joint.hole_printed(), self.joint.pin_printed())
            || matches!(j, Joint::Bearing | Joint::M3Insert);
        self.joint = j;
        if bought_changed {
            self.nominal_mm = j.default_nominal();
            self.use_ = j.default_use();
            *self = self.with_recommended(base);
        }
    }

    fn ef_applies(&self) -> bool {
        self.joint.hole_printed()
            && self.joint.through_hole()
            && self.orientation == Orientation::Vertical
            && !self.ef_comp
    }

    fn droop_applies(&self) -> bool {
        self.joint.hole_printed() && self.orientation == Orientation::Horizontal
    }

    /// Setup with the recommended CAD sizes for its intended use (rounded to 0.01 mm).
    pub fn with_recommended(&self, base: &Profile) -> Setup {
        let mut s = *self;
        if let Some(r) = self.recommend(&self.effective_profile(base)) {
            if r.hole_printed {
                s.hole_cad_mm = round2(r.hole_cad);
            }
            if r.pin_printed {
                s.pin_cad_mm = round2(r.pin_cad);
            }
        }
        s
    }

    fn recommend(&self, eff: &Profile) -> Option<Recommendation> {
        let r = compute_fit(
            eff,
            &FitInput {
                nominal_mm: self.nominal_mm,
                feature: self.joint.feature(),
                class: self.use_.class(),
                datum: self.joint.datum(),
                polygon_segments: None,
            },
        )
        .ok()?;
        let mut allowance = 0.0;
        if self.ef_applies() {
            allowance += 2.0 * eff.elephant_foot_mm;
        }
        if self.droop_applies() {
            allowance += eff.droop_mm;
        }
        let hole_cad = if r.hole_printed {
            r.cad_hole + allowance / eff.scale()
        } else {
            r.cad_hole
        };
        Some(Recommendation {
            hole_cad,
            pin_cad: r.cad_shaft,
            clearance: r.diametral_clearance,
            hole_printed: r.hole_printed,
            pin_printed: r.shaft_printed,
        })
    }

    /// Printed sizes, clearance, verdict and culprit (no fix search).
    fn predict_core(&self, base: &Profile) -> Prediction {
        let eff = self.effective_profile(base);
        let k = eff.scale();
        let hp = self.joint.hole_printed();
        let pp = self.joint.pin_printed();
        let hole_body = if hp {
            printed_hole(&eff, self.hole_cad_mm)
        } else {
            self.nominal_mm
        };
        let pin = if pp {
            printed_pin(&eff, self.pin_cad_mm)
        } else {
            self.nominal_mm
        };
        let ef_loss = if self.ef_applies() {
            2.0 * eff.elephant_foot_mm
        } else {
            0.0
        };
        let droop_loss = if self.droop_applies() {
            eff.droop_mm
        } else {
            0.0
        };
        // Named sections of the hole; the effective clearance is the literal minimum.
        let sections = [hole_body, hole_body - ef_loss, hole_body - droop_loss];
        let hole_min = sections.into_iter().fold(f64::INFINITY, f64::min);
        let clearance = hole_min - pin;
        let bands = Bands::for_process(self.process);
        let verdict = bands.verdict(clearance);
        let (lo, hi) = bands.use_band(self.use_);
        let use_direction = if clearance < lo - EPS {
            -1
        } else if clearance >= hi - EPS {
            1
        } else {
            0
        };
        let hole_loss = if hp {
            self.hole_cad_mm - hole_body
        } else {
            0.0
        };
        let pin_loss = if pp { pin - self.pin_cad_mm } else { 0.0 };
        let culprit = match use_direction {
            0 => None,
            1 => Some(if hp { Culprit::Hole } else { Culprit::Pin }),
            _ => {
                // Local print effects first, so they win ties against the general offsets.
                let cands = [
                    (Culprit::ElephantFoot, ef_loss),
                    (Culprit::Droop, droop_loss),
                    (Culprit::Hole, hole_loss),
                    (Culprit::Pin, pin_loss),
                ];
                let (who, loss) =
                    cands
                        .into_iter()
                        .fold((Culprit::Hole, f64::NEG_INFINITY), |best, c| {
                            if c.1 > best.1 + EPS {
                                c
                            } else {
                                best
                            }
                        });
                if loss > EPS {
                    Some(who)
                } else {
                    // Nothing shrank: the CAD sizes themselves leave no room.
                    Some(if hp { Culprit::Hole } else { Culprit::Pin })
                }
            }
        };
        Prediction {
            hole_body,
            hole_min,
            pin,
            clearance,
            hole_loss,
            pin_loss,
            ef_loss,
            droop_loss,
            scale: k,
            verdict,
            matches_use: use_direction == 0,
            use_direction,
            culprit,
            fix: Fix::None,
            recommended: self.recommend(&eff),
            layer_mm: layer_height(self.process),
            ef_height_mm: elephant_foot_height(self.process),
            ef_mm: eff.elephant_foot_mm,
            droop_mm: eff.droop_mm,
        }
    }

    /// Full prediction including one verified fix.
    pub fn predict(&self, base: &Profile) -> Prediction {
        let mut p = self.predict_core(base);
        p.fix = self.find_fix(base, &p);
        p
    }

    fn find_fix(&self, base: &Profile, p: &Prediction) -> Fix {
        if p.matches_use {
            return Fix::None;
        }
        let passes = |f: Fix| {
            let s = f.apply(self);
            s.is_valid() && s.predict_core(base).matches_use
        };
        if p.culprit == Some(Culprit::ElephantFoot) && !self.ef_comp {
            let f = Fix::ElephantFootComp { mm: p.ef_mm };
            if passes(f) {
                return f;
            }
        }
        let target = fit_clearance(self.process, self.use_.class()).nominal();
        let delta = (target - p.clearance) / p.scale;
        let hole = self.joint.hole_printed().then(|| Fix::Hole {
            from: self.hole_cad_mm,
            to: round2(self.hole_cad_mm + delta),
        });
        let pin = self.joint.pin_printed().then(|| Fix::Pin {
            from: self.pin_cad_mm,
            to: round2(self.pin_cad_mm - delta),
        });
        let order = if p.culprit == Some(Culprit::Pin) {
            [pin, hole]
        } else {
            [hole, pin]
        };
        order
            .into_iter()
            .flatten()
            .find(|f| passes(*f))
            .unwrap_or(Fix::Unreachable)
    }

    /// Ids of the fields that differ between two setups.
    pub fn diff(&self, other: &Setup) -> Vec<&'static str> {
        let mut v = Vec::new();
        let ne = |a: f64, b: f64| (a - b).abs() > 1e-9;
        if self.process != other.process {
            v.push("process");
        }
        if self.material != other.material {
            v.push("material");
        }
        if self.joint != other.joint {
            v.push("joint");
        }
        if self.orientation != other.orientation {
            v.push("orientation");
        }
        if self.use_ != other.use_ {
            v.push("use");
        }
        if ne(self.nominal_mm, other.nominal_mm) {
            v.push("nominal");
        }
        if ne(self.hole_size(), other.hole_size()) {
            v.push("hole");
        }
        if ne(self.pin_size(), other.pin_size()) {
            v.push("pin");
        }
        if self.ef_comp != other.ef_comp {
            v.push("ef_comp");
        }
        v
    }
}

/// One A-vs-current comparison cell.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CompareRow {
    pub key: &'static str,
    pub a: f64,
    pub b: f64,
    pub delta: f64,
    pub changed: bool,
}

/// Pinned setup A vs the current one.
#[derive(Debug, Clone, PartialEq)]
pub struct Comparison {
    pub verdict_a: Verdict,
    pub verdict_b: Verdict,
    pub verdict_changed: bool,
    /// printed hole, printed pin, clearance.
    pub rows: [CompareRow; 3],
    pub setup_changes: Vec<&'static str>,
}

/// Compare pinned A with the current setup B.
pub fn compare(a: &Setup, pa: &Prediction, b: &Setup, pb: &Prediction) -> Comparison {
    let row = |key, x: f64, y: f64| CompareRow {
        key,
        a: x,
        b: y,
        delta: y - x,
        changed: (y - x).abs() > 0.005,
    };
    Comparison {
        verdict_a: pa.verdict,
        verdict_b: pb.verdict,
        verdict_changed: pa.verdict != pb.verdict,
        rows: [
            row("hole", pa.hole_min, pb.hole_min),
            row("pin", pa.pin, pb.pin),
            row("clearance", pa.clearance, pb.clearance),
        ],
        setup_changes: a.diff(b),
    }
}

/// A named example with its expected verdict in the name.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Preset {
    pub id: &'static str,
    /// Exact Korean name (the expected verdict is in parentheses).
    pub name: &'static str,
    pub name_en: &'static str,
    pub setup: Setup,
    pub expected: Verdict,
}

fn base_setup(process: Process, material: Material, joint: Joint) -> Setup {
    Setup {
        process,
        material,
        joint,
        orientation: Orientation::Vertical,
        use_: joint.default_use(),
        nominal_mm: joint.default_nominal(),
        hole_cad_mm: joint.default_nominal(),
        pin_cad_mm: joint.default_nominal(),
        ef_comp: true,
    }
}

/// Built-in presets. Sizes for the "간극" presets come from [`compute_fit`] on the effective
/// process preset profile, so the name, the 추천 line and the verdict agree.
pub fn presets() -> Vec<Preset> {
    let fdm = Profile::preset(Process::Fdm04);
    let resin = Profile::preset(Process::ResinMsla);
    let pin_ok = base_setup(Process::Fdm04, Material::Pla, Joint::RoundPin).with_recommended(&fdm);
    let same = Setup {
        hole_cad_mm: 5.0,
        pin_cad_mm: 5.0,
        ..pin_ok
    };
    let bearing = base_setup(Process::Fdm04, Material::Petg, Joint::Bearing).with_recommended(&fdm);
    let insert = Setup {
        hole_cad_mm: 4.6,
        ..base_setup(Process::ResinMsla, Material::StdResin, Joint::M3Insert)
            .with_recommended(&resin)
    };
    let no_ef = Setup {
        ef_comp: false,
        ..pin_ok
    };
    let sideways = Setup {
        orientation: Orientation::Horizontal,
        ..pin_ok
    };
    vec![
        Preset {
            id: "pin-ok",
            name: "5 mm 핀 · PLA FDM 0.4 · 간극 0.2 (쏙 끼워짐)",
            name_en: "5 mm pin · PLA FDM 0.4 · 0.2 gap (slides in)",
            setup: pin_ok,
            expected: Verdict::Fits,
        },
        Preset {
            id: "pin-same",
            name: "5 mm 핀 · 같은 치수 그대로 모델링 (안 들어감)",
            name_en: "5 mm pin · modelled at the same size (won't go in)",
            setup: same,
            expected: Verdict::Stuck,
        },
        Preset {
            id: "bearing",
            name: "608 베어링 축 · PETG · 간극 0.1 (빡빡함)",
            name_en: "608 bearing shaft · PETG · 0.1 gap (tight)",
            setup: bearing,
            expected: Verdict::Tight,
        },
        Preset {
            id: "insert",
            name: "M3 인서트 구멍 · 레진 · 너무 큼 (헐거움)",
            name_en: "M3 insert hole · resin · too big (loose)",
            setup: insert,
            expected: Verdict::Loose,
        },
        Preset {
            id: "pin-ef",
            name: "5 mm 핀 · 코끼리발 보정 끔 (안 들어감)",
            name_en: "5 mm pin · elephant-foot compensation off (won't go in)",
            setup: no_ef,
            expected: Verdict::Stuck,
        },
        Preset {
            id: "pin-sideways",
            name: "5 mm 핀 · 구멍을 가로로 출력 (빡빡함)",
            name_en: "5 mm pin · hole printed sideways (tight)",
            setup: sideways,
            expected: Verdict::Tight,
        },
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn prof(s: &Setup) -> Profile {
        Profile::preset(s.process)
    }

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    /// Verdict word in the parentheses of a preset name.
    fn word_in_name(name: &str) -> &str {
        let open = name.rfind('(').unwrap();
        name[open + 1..].trim_end_matches(')')
    }

    #[test]
    fn every_preset_verdict_matches_its_name() {
        let ps = presets();
        assert!(ps.len() >= 4);
        for p in &ps {
            let pred = p.setup.predict(&prof(&p.setup));
            assert_eq!(
                pred.verdict, p.expected,
                "{}: c = {}",
                p.name, pred.clearance
            );
            assert_eq!(word_in_name(p.name), p.expected.ko(), "{}", p.name);
        }
        let names: Vec<&str> = ps.iter().map(|p| p.name).collect();
        for required in [
            "5 mm 핀 · PLA FDM 0.4 · 간극 0.2 (쏙 끼워짐)",
            "5 mm 핀 · 같은 치수 그대로 모델링 (안 들어감)",
            "608 베어링 축 · PETG · 간극 0.1 (빡빡함)",
            "M3 인서트 구멍 · 레진 · 너무 큼 (헐거움)",
        ] {
            assert!(names.contains(&required), "{required}");
        }
    }

    #[test]
    fn preset_pin_ok_is_point_two_and_matches_slide() {
        let s = presets()[0].setup;
        let p = s.predict(&prof(&s));
        assert!((p.clearance - 0.2).abs() < 0.011, "{}", p.clearance);
        assert!(p.matches_use);
        assert_eq!(p.fix, Fix::None);
        assert_eq!(p.culprit, None);
    }

    #[test]
    fn same_size_is_stuck_because_of_the_hole() {
        let s = presets()[1].setup;
        let p = s.predict(&prof(&s));
        assert!(close(p.hole_body, 4.85) && close(p.pin, 5.05));
        assert!(close(p.clearance, -0.2));
        assert_eq!(p.culprit, Some(Culprit::Hole));
        match p.fix {
            Fix::Hole { from, to } => {
                assert!(close(from, 5.0));
                assert!(close(to, 5.4), "{to}");
            }
            f => panic!("{f:?}"),
        }
    }

    #[test]
    fn elephant_foot_is_the_culprit_and_compensation_fixes_it() {
        let mut s = presets()[0].setup;
        s.ef_comp = false;
        let p = s.predict(&prof(&s));
        assert!(close(p.ef_loss, 0.4));
        assert!(close(p.hole_min, p.hole_body - 0.4));
        assert_eq!(p.verdict, Verdict::Stuck);
        assert_eq!(p.culprit, Some(Culprit::ElephantFoot));
        assert_eq!(p.fix, Fix::ElephantFootComp { mm: 0.2 });
        assert_eq!(p.fix.apply(&s).predict(&prof(&s)).verdict, Verdict::Fits);
        // Horizontal holes and blind insert holes do not touch the bed.
        s.orientation = Orientation::Horizontal;
        assert_eq!(s.predict(&prof(&s)).ef_loss, 0.0);
        let mut ins = presets()[3].setup;
        ins.ef_comp = false;
        assert_eq!(ins.predict(&prof(&ins)).ef_loss, 0.0);
    }

    #[test]
    fn horizontal_hole_droops() {
        let v = presets()[0].setup;
        let h = Setup {
            orientation: Orientation::Horizontal,
            ..v
        };
        let pv = v.predict(&prof(&v));
        let ph = h.predict(&prof(&h));
        assert!(close(ph.droop_loss, 0.15));
        assert!(close(pv.clearance - ph.clearance, 0.15));
        assert!(close(ph.hole_body, pv.hole_body));
        assert_eq!(ph.verdict, Verdict::Tight);
        assert_eq!(ph.culprit, Some(Culprit::Droop));
        // A bought bearing bore never droops.
        let b = Setup {
            orientation: Orientation::Horizontal,
            ..presets()[2].setup
        };
        assert_eq!(b.predict(&prof(&b)).droop_loss, 0.0);
    }

    #[test]
    fn material_delta_changes_printed_sizes() {
        let pla = Setup {
            hole_cad_mm: 10.0,
            pin_cad_mm: 10.0,
            ..presets()[0].setup
        };
        let petg = Setup {
            material: Material::Petg,
            ..pla
        };
        let base = prof(&pla);
        let a = pla.predict(&base);
        let b = petg.predict(&base);
        // PETG: 0.2 % shrink, +0.05 hole shrink, +0.03 pin growth.
        assert!(close(a.hole_body - b.hole_body, 10.0 * 0.002 + 0.05));
        assert!(close(b.pin - a.pin, -10.0 * 0.002 + 0.03));
        assert!(b.clearance < a.clearance);
        let eff = petg.effective_profile(&base);
        assert!(close(eff.hole_shrink_mm, base.hole_shrink_mm + 0.05));
        // Process / material families stay consistent.
        let mut s = pla;
        s.set_material(Material::StdResin);
        assert_eq!(s.process, Process::ResinMsla);
        s.set_process(Process::Fdm06);
        assert_eq!(s.material, Material::Pla);
        for m in Material::ALL {
            assert_eq!(Material::from_id(m.id()), Some(m));
        }
    }

    #[test]
    fn active_profile_used_only_for_its_process() {
        let s = presets()[0].setup;
        let mut mine = Profile::preset(Process::Fdm04);
        mine.hole_shrink_mm = 0.3;
        assert_eq!(s.base_profile(&mine).hole_shrink_mm, 0.3);
        let r = Setup {
            process: Process::ResinMsla,
            ..s
        };
        assert_eq!(r.base_profile(&mine), Profile::preset(Process::ResinMsla));
    }

    #[test]
    fn bands_come_from_the_fit_table() {
        let b = Bands::for_process(Process::Fdm04);
        assert!(close(b.press_lo, -0.05));
        assert!(close(b.snug_lo, 0.05));
        assert!(close(b.slide_lo, 0.15));
        assert!(close(b.rotate_lo, 0.25));
        assert!(close(b.loose_above, 0.45));
        assert_eq!(b.verdict(-0.06), Verdict::Stuck);
        assert_eq!(b.verdict(-0.05), Verdict::Tight);
        assert_eq!(b.verdict(0.0), Verdict::Tight);
        assert_eq!(b.verdict(0.2), Verdict::Fits);
        assert_eq!(b.verdict(0.45), Verdict::Fits);
        assert_eq!(b.verdict(0.46), Verdict::Loose);
        for p in Process::ALL {
            let b = Bands::for_process(p);
            assert!(b.press_lo < b.snug_lo && b.snug_lo < b.slide_lo);
            assert!(b.slide_lo < b.rotate_lo && b.rotate_lo < b.loose_above);
            // Each use's own table nominal sits inside its band.
            for u in Use::ALL {
                let (lo, hi) = b.use_band(u);
                let c = fit_clearance(p, u.class()).nominal();
                assert!(lo <= c && c < hi, "{p:?} {u:?}");
            }
        }
    }

    #[test]
    fn fix_makes_the_verdict_pass_for_every_use_process_and_joint() {
        let mut checked = 0;
        for process in Process::ALL {
            for joint in Joint::ALL {
                for u in Use::ALL {
                    for orientation in Orientation::ALL {
                        for (hole, pin) in [(5.0, 5.0), (6.2, 4.6), (5.1, 5.3), (5.6, 5.0)] {
                            let s = Setup {
                                process,
                                material: Material::default_for(process),
                                joint,
                                orientation,
                                use_: u,
                                nominal_mm: 5.0,
                                hole_cad_mm: hole,
                                pin_cad_mm: pin,
                                ef_comp: hole > 5.5,
                            };
                            let base = prof(&s);
                            let p = s.predict(&base);
                            if p.matches_use {
                                assert_eq!(p.fix, Fix::None);
                                continue;
                            }
                            assert_ne!(p.fix, Fix::Unreachable, "{s:?}");
                            let fixed = p.fix.apply(&s).predict(&base);
                            assert!(
                                fixed.matches_use,
                                "{s:?} {:?} -> {}",
                                p.fix, fixed.clearance
                            );
                            checked += 1;
                        }
                    }
                }
            }
        }
        assert!(checked > 100, "{checked}");
    }

    #[test]
    fn recommendation_matches_the_use() {
        for p in presets() {
            let base = prof(&p.setup);
            let r = p.setup.with_recommended(&base);
            let pred = r.predict(&base);
            assert!(pred.matches_use, "{} -> {}", p.name, pred.clearance);
            assert!(pred.recommended.is_some());
        }
    }

    #[test]
    fn compare_marks_changed_cells() {
        let ps = presets();
        let (a, b) = (ps[0].setup, ps[1].setup);
        let (pa, pb) = (a.predict(&prof(&a)), b.predict(&prof(&b)));
        let c = compare(&a, &pa, &b, &pb);
        assert!(c.verdict_changed);
        assert_eq!(c.verdict_a, Verdict::Fits);
        assert_eq!(c.verdict_b, Verdict::Stuck);
        assert!(c.rows[0].changed && c.rows[2].changed);
        assert!(close(c.rows[2].delta, pb.clearance - pa.clearance));
        assert_eq!(c.setup_changes, vec!["hole", "pin"]);
        let same = compare(&a, &pa, &a, &pa);
        assert!(!same.verdict_changed);
        assert!(same.rows.iter().all(|r| !r.changed));
        assert!(same.setup_changes.is_empty());
    }

    #[test]
    fn joint_switch_uses_typical_values() {
        let mut s = presets()[0].setup;
        let base = prof(&s);
        s.set_joint(Joint::Bearing, &base);
        assert_eq!(s.nominal_mm, 8.0);
        assert_eq!(s.use_, Use::Snug);
        assert!(s.predict(&base).matches_use);
        s.set_joint(Joint::RoundPin, &base);
        assert!(s.predict(&base).matches_use);
        for j in Joint::ALL {
            assert_eq!(Joint::from_id(j.id()), Some(j));
        }
    }
}
