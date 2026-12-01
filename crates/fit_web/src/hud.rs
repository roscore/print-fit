//! Pure text / HTML builders for the real-setup UI: verdict card, reason, fix, 추천 line, printed
//! sizes, presets, A-vs-current comparison and 3D labels (host-testable, no DOM access).

use fit_core::setup::{compare, presets, Culprit, Fix, Joint, Prediction, Setup, Use, Verdict};

use crate::i18n::{tr, trf, Lang};
use crate::render::{esc, mm};
use crate::view3d::Anchor;

pub fn verdict_word(lang: Lang, v: Verdict) -> &'static str {
    tr(lang, &format!("v_{}", v.id()))
}

pub fn use_name(lang: Lang, u: Use) -> &'static str {
    tr(lang, &format!("use_{}", u.id()))
}

/// Does the last Hangul syllable have a final consonant (받침)?
fn batchim(word: &str) -> bool {
    word.chars()
        .rev()
        .find(|c| !c.is_whitespace())
        .map(|c| {
            let u = c as u32;
            if (0xAC00..=0xD7A3).contains(&u) {
                !(u - 0xAC00).is_multiple_of(28)
            } else {
                // Latin letters / digits: treat as no batchim except common consonant endings.
                matches!(
                    c,
                    '0' | '1' | '3' | '6' | '7' | '8' | 'l' | 'm' | 'n' | 'L' | 'M' | 'N'
                )
            }
        })
        .unwrap_or(false)
}

/// Word + subject particle (이/가) or object particle (을/를) in Korean; the bare word in English.
fn with_particle(lang: Lang, word: &str, object: bool) -> String {
    if lang == Lang::En {
        return format!("the {word}");
    }
    let p = match (object, batchim(word)) {
        (true, true) => "을",
        (true, false) => "를",
        (false, true) => "이",
        (false, false) => "가",
    };
    format!("{word}{p}")
}

/// Names of the hole-side and pin-side parts for a joint.
pub fn part_names(lang: Lang, j: Joint) -> (&'static str, &'static str) {
    let (h, p) = match j {
        Joint::RoundPin => ("n_hole", "n_pin"),
        Joint::SquareTab => ("n_slot", "n_tab"),
        Joint::SteelShaft => ("n_hole", "n_steel"),
        Joint::Bearing => ("n_bearing", "n_shaft"),
        Joint::M3Insert => ("n_hole", "n_insert"),
    };
    (tr(lang, h), tr(lang, p))
}

/// Subline under the verdict word: the pressure note (빡빡함) and whether it suits the use.
pub fn verdict_sub(lang: Lang, s: &Setup, p: &Prediction) -> String {
    let u = use_name(lang, s.use_).to_string();
    let key = match p.use_direction {
        0 => "use_ok",
        d if d < 0 => "use_too_tight",
        _ => "use_too_loose",
    };
    trf(lang, key, &[("use", u)])
}

/// The one plain-language reason (no symbols beyond numbers and mm).
pub fn reason(lang: Lang, s: &Setup, p: &Prediction) -> String {
    let (hole, pin) = part_names(lang, s.joint);
    let c = p.clearance;
    let v = |k: &str, x: f64| (k.to_string(), mm(x.abs()));
    let names = vec![
        ("hole_i".to_string(), with_particle(lang, hole, false)),
        ("pin_i".to_string(), with_particle(lang, pin, false)),
        ("hole".to_string(), hole.to_string()),
        ("pin".to_string(), pin.to_string()),
        ("use".to_string(), use_name(lang, s.use_).to_string()),
    ];
    let (key, mut vars): (&str, Vec<(String, String)>) = match (p.use_direction, p.culprit) {
        (0, _) => match s.use_ {
            Use::Press if c < 0.0 => ("r_ok_press", vec![v("i", c)]),
            Use::Press => ("r_ok_press0", vec![]),
            Use::Snug => ("r_ok_snug", vec![v("c", c)]),
            Use::Slide => ("r_ok_slide", vec![v("c", c)]),
            Use::Rotate => ("r_ok_rotate", vec![v("c", c)]),
        },
        (d, culprit) if d > 0 => {
            if p.verdict == Verdict::Loose {
                if culprit == Some(Culprit::Pin) {
                    ("r_loose_pin", vec![v("c", c)])
                } else {
                    ("r_loose_hole", vec![v("c", c)])
                }
            } else {
                ("r_too_free", vec![v("c", c)])
            }
        }
        (_, Some(Culprit::ElephantFoot)) => ("r_ef", vec![v("loss", p.ef_loss)]),
        (_, Some(Culprit::Droop)) => ("r_droop", vec![v("loss", p.droop_loss), v("c", c)]),
        (_, Some(Culprit::Pin)) if p.pin_loss > 1e-6 => {
            if c < 0.0 {
                ("r_pin_over", vec![v("loss", p.pin_loss), v("i", c)])
            } else {
                ("r_pin_little", vec![v("loss", p.pin_loss), v("c", c)])
            }
        }
        (_, Some(Culprit::Hole)) if p.hole_loss > 1e-6 => {
            if c < 0.0 {
                ("r_hole_over", vec![v("loss", p.hole_loss), v("i", c)])
            } else {
                ("r_hole_little", vec![v("loss", p.hole_loss), v("c", c)])
            }
        }
        _ => {
            if c < 0.0 {
                ("r_design_over", vec![v("i", c)])
            } else {
                ("r_design_little", vec![v("c", c)])
            }
        }
    };
    vars.extend(names);
    let vars: Vec<(&str, String)> = vars.iter().map(|(k, v)| (k.as_str(), v.clone())).collect();
    let out = trf(lang, key, &vars);
    let mut c = out.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => out,
    }
}

/// The one actionable fix with exact numbers.
pub fn fix_text(lang: Lang, s: &Setup, p: &Prediction) -> String {
    let (hole, pin) = part_names(lang, s.joint);
    match p.fix {
        Fix::None => tr(lang, "fix_none").to_string(),
        Fix::Unreachable => tr(lang, "fix_unreachable").to_string(),
        Fix::ElephantFootComp { mm: v } => trf(lang, "fix_ef", &[("mm", format!("{v:.1}"))]),
        Fix::Hole { from, to } | Fix::Pin { from, to } => {
            let (word, key) = match (p.fix, to > from) {
                (Fix::Hole { .. }, true) => (hole, "fix_up"),
                (Fix::Hole { .. }, false) => (hole, "fix_down"),
                (_, true) => (pin, "fix_up"),
                (_, false) => (pin, "fix_down"),
            };
            trf(
                lang,
                key,
                &[
                    ("part", with_particle(lang, word, true)),
                    ("from", mm(from)),
                    ("to", mm(to)),
                ],
            )
        }
    }
}

/// "추천 간극" line from compute_fit.
pub fn rec_line(lang: Lang, s: &Setup, p: &Prediction) -> String {
    let Some(r) = p.recommended else {
        return String::new();
    };
    let (hole, pin) = part_names(lang, s.joint);
    let mut parts = Vec::new();
    if r.hole_printed {
        parts.push(format!("{hole} {} mm", mm(r.hole_cad)));
    }
    if r.pin_printed {
        parts.push(format!("{pin} {} mm", mm(r.pin_cad)));
    }
    trf(
        lang,
        "rec_line",
        &[
            ("use", use_name(lang, s.use_).to_string()),
            ("c", mm(r.clearance)),
            ("sizes", parts.join(" · ")),
        ],
    )
}

pub fn sizes_line(lang: Lang, s: &Setup, p: &Prediction) -> String {
    let (hole, pin) = part_names(lang, s.joint);
    trf(
        lang,
        "sizes_line",
        &[
            ("hole", hole.to_string()),
            ("pin", pin.to_string()),
            ("h", mm(p.hole_min)),
            ("p", mm(p.pin)),
            ("c", crate::render::mm_signed(p.clearance)),
        ],
    )
}

/// CAD → printed table for the 부품 tab.
pub fn printed_table(lang: Lang, s: &Setup, p: &Prediction, profile_name: &str) -> String {
    let (hole, pin) = part_names(lang, s.joint);
    let bought = format!(
        "<span class=\"muted small\">{}</span>",
        esc(tr(lang, "r_bought"))
    );
    let row = |name: &str, cad: f64, printed: f64, is_printed: bool| {
        format!(
            "<tr><th>{}</th><td class=\"num\">{} mm</td><td class=\"num big\">{}</td></tr>",
            esc(name),
            mm(cad),
            if is_printed {
                format!("{} mm", mm(printed))
            } else {
                bought.clone()
            }
        )
    };
    let mut h = format!(
        "<table class=\"sizes\"><tr><th></th><th class=\"num\">{}</th><th class=\"num\">{}</th></tr>",
        esc(tr(lang, "tbl_cad")),
        esc(tr(lang, "tbl_printed"))
    );
    h += &row(hole, s.hole_size(), p.hole_body, s.joint.hole_printed());
    h += &row(pin, s.pin_size(), p.pin, s.joint.pin_printed());
    if p.ef_loss > 0.0 {
        h += &format!(
            "<tr class=\"loss\"><th>{}</th><td></td><td class=\"num\">−{} mm</td></tr>",
            esc(tr(lang, "tbl_ef")),
            mm(p.ef_loss)
        );
    }
    if p.droop_loss > 0.0 {
        h += &format!(
            "<tr class=\"loss\"><th>{}</th><td></td><td class=\"num\">−{} mm</td></tr>",
            esc(tr(lang, "tbl_droop")),
            mm(p.droop_loss)
        );
    }
    h += &format!(
        "<tr><th>{}</th><td></td><td class=\"num big\">{} mm</td></tr></table>",
        esc(tr(lang, "tbl_clear")),
        crate::render::mm_signed(p.clearance)
    );
    h += &format!(
        "<p class=\"muted small\">{}</p>",
        esc(&trf(
            lang,
            "tbl_profile",
            &[
                ("name", profile_name.to_string()),
                ("layer", format!("{:.2}", p.layer_mm)),
            ]
        ))
    );
    h
}

/// Preset buttons; the one equal to the current setup is marked active.
pub fn presets_html(lang: Lang, current: &Setup) -> String {
    let mut h = String::new();
    for p in presets() {
        let active = p.setup == *current;
        let name = if lang == Lang::Ko { p.name } else { p.name_en };
        h += &format!(
            "<button type=\"button\" class=\"preset v-{}{}\" data-preset=\"{}\" aria-pressed=\"{}\">{}</button>",
            p.expected.id(),
            if active { " active" } else { "" },
            p.id,
            active,
            esc(name)
        );
    }
    h
}

/// A vs current comparison table (changed cells tinted).
pub fn compare_html(lang: Lang, a: &Setup, pa: &Prediction, b: &Setup, pb: &Prediction) -> String {
    let c = compare(a, pa, b, pb);
    let cls = |changed: bool| if changed { " chg" } else { "" };
    let mut h = format!(
        "<table class=\"cmp\"><tr><th></th><th class=\"num\">A</th><th class=\"num\">{}</th><th class=\"num\">{}</th></tr>",
        esc(tr(lang, "cmp_now")),
        esc(tr(lang, "cmp_delta"))
    );
    h += &format!(
        "<tr><th>{}</th><td class=\"num v-{}\">{}</td><td class=\"num v-{}{}\">{}</td><td></td></tr>",
        esc(tr(lang, "cmp_verdict")),
        c.verdict_a.id(),
        esc(verdict_word(lang, c.verdict_a)),
        c.verdict_b.id(),
        cls(c.verdict_changed),
        esc(verdict_word(lang, c.verdict_b))
    );
    for row in &c.rows {
        h += &format!(
            "<tr><th>{}</th><td class=\"num\">{} mm</td><td class=\"num{}\">{} mm</td><td class=\"num{}\">{}</td></tr>",
            esc(tr(lang, &format!("cmp_{}", row.key))),
            mm(row.a),
            cls(row.changed),
            mm(row.b),
            cls(row.changed),
            if row.changed {
                format!("{} mm", crate::render::mm_signed(row.delta))
            } else {
                "—".into()
            }
        );
    }
    h += "</table>";
    if !c.setup_changes.is_empty() {
        let names: Vec<&str> = c
            .setup_changes
            .iter()
            .map(|k| tr(lang, &format!("fld_{k}")))
            .collect();
        h += &format!(
            "<p class=\"small\">{}</p>",
            esc(&trf(lang, "cmp_changes", &[("list", names.join(", "))]))
        );
    }
    h
}

/// Labels anchored to the 3D parts: CAD size → printed size.
pub fn labels(lang: Lang, s: &Setup, p: &Prediction, ghost: bool) -> Vec<(Anchor, String)> {
    let (hole, pin) = part_names(lang, s.joint);
    let lbl = |name: &str, cad: f64, printed: f64, is_printed: bool| {
        if is_printed {
            format!(
                "<b>{}</b> CAD {} → {} {} mm",
                esc(name),
                mm(cad),
                esc(tr(lang, "lbl_printed")),
                mm(printed)
            )
        } else {
            format!(
                "<b>{}</b> {} mm <span>{}</span>",
                esc(name),
                mm(cad),
                esc(tr(lang, "lbl_bought"))
            )
        }
    };
    let mut v = vec![
        (
            Anchor::Block,
            lbl(hole, s.hole_size(), p.hole_body, s.joint.hole_printed()),
        ),
        (
            Anchor::Peg,
            lbl(pin, s.pin_size(), p.pin, s.joint.pin_printed()),
        ),
    ];
    let gap_key = if p.clearance < 0.0 {
        "lbl_overlap"
    } else {
        "lbl_gap"
    };
    v.push((
        Anchor::Gap,
        esc(&trf(
            lang,
            gap_key,
            &[("g", mm(((p.hole_body - p.pin) / 2.0).abs()))],
        )),
    ));
    if p.ef_loss > 0.0 || p.droop_loss > 0.0 {
        let (key, val) = if p.ef_loss > 0.0 {
            ("lbl_ef", p.ef_loss / 2.0)
        } else {
            ("lbl_droop", p.droop_loss)
        };
        v.push((Anchor::Lip, esc(&trf(lang, key, &[("v", mm(val))]))));
    }
    if ghost {
        v.push((Anchor::Ghost, "A".into()));
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    use fit_core::Profile;

    fn pred(s: &Setup) -> Prediction {
        s.predict(&Profile::preset(s.process))
    }

    #[test]
    fn korean_particles() {
        assert_eq!(with_particle(Lang::Ko, "구멍", true), "구멍을");
        assert_eq!(with_particle(Lang::Ko, "핀", false), "핀이");
        assert_eq!(with_particle(Lang::Ko, "인서트", false), "인서트가");
        assert_eq!(with_particle(Lang::Ko, "슬롯", true), "슬롯을");
        assert_eq!(with_particle(Lang::Ko, "축", true), "축을");
    }

    #[test]
    fn fix_and_reason_texts() {
        let ps = presets();
        let same = ps[1].setup;
        let p = pred(&same);
        assert_eq!(verdict_word(Lang::Ko, p.verdict), "안 들어감");
        assert_eq!(
            fix_text(Lang::Ko, &same, &p),
            "구멍을 5.00 → 5.40 mm로 키우세요"
        );
        let r = reason(Lang::Ko, &same, &p);
        assert!(r.contains("0.15") && r.contains("구멍"), "{r}");
        let ef = ps[4].setup;
        let p = pred(&ef);
        assert_eq!(
            fix_text(Lang::Ko, &ef, &p),
            "첫 레이어 코끼리발 보정 0.2 mm 켜기"
        );
        assert!(reason(Lang::Ko, &ef, &p).contains("코끼리발"));
        // No placeholder or unknown key leaks, in both languages, for every preset.
        for preset in &ps {
            let p = pred(&preset.setup);
            for lang in [Lang::Ko, Lang::En] {
                for t in [
                    reason(lang, &preset.setup, &p),
                    fix_text(lang, &preset.setup, &p),
                    rec_line(lang, &preset.setup, &p),
                    verdict_sub(lang, &preset.setup, &p),
                    sizes_line(lang, &preset.setup, &p),
                    printed_table(lang, &preset.setup, &p, "x"),
                ] {
                    assert!(!t.contains('{') && !t.contains("??"), "{t}");
                }
                let r = reason(lang, &preset.setup, &p);
                assert!(
                    !r.contains(['→', '±', '≈', '<', '>', '%']),
                    "plain reason: {r}"
                );
            }
        }
        let html = presets_html(Lang::Ko, &ps[0].setup);
        assert!(html.contains("5 mm 핀 · PLA FDM 0.4 · 간극 0.2 (쏙 끼워짐)"));
        assert_eq!(html.matches(" active").count(), 1);
    }

    #[test]
    fn compare_table_tints_changed_cells() {
        let ps = presets();
        let (a, b) = (ps[0].setup, ps[1].setup);
        let h = compare_html(Lang::Ko, &a, &pred(&a), &b, &pred(&b));
        assert!(h.contains("chg"));
        assert!(h.contains("쏙 끼워짐") && h.contains("안 들어감"));
        let same = compare_html(Lang::Ko, &a, &pred(&a), &a, &pred(&a));
        assert!(!same.contains("chg"));
    }
}
