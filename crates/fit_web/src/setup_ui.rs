//! Wiring of the real-setup UI: verdict HUD, 부품 palette, presets, undo/redo, compare,
//! 3D / 2D scene events, the bottom sheet and the `window.__print_fit_probe` test hook.

use std::cell::RefCell;
use std::rc::Rc;

use fit_core::setup::{
    presets, Fix, Joint, Material, Orientation, Prediction, Setup, Use, Verdict,
};
use fit_core::Process;
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use web_sys::{
    Element, Event, HtmlCanvasElement, HtmlElement, KeyboardEvent, PointerEvent, WheelEvent,
};

use crate::hud;
use crate::i18n::tr;
use crate::view2d::View2d;
use crate::view3d::{Target, View3d, ViewPreset};
use crate::{doc, el, html_el, input, on, on_id, render, set_html, window, with_app, App};

/// How a setup change is rendered.
#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// Re-render text and scene; keep the animation state.
    Refresh,
    /// Re-render and replay the insert animation.
    Replay,
    /// Chip swap: ghost/snap transition plus replay.
    Swap,
    /// Live (drag / typing): no animation.
    Live,
}

const HISTORY_MAX: usize = 100;

fn now() -> f64 {
    window().performance().map(|p| p.now()).unwrap_or(0.0)
}

fn media(q: &str) -> bool {
    window()
        .match_media(q)
        .ok()
        .flatten()
        .is_some_and(|m| m.matches())
}

fn prediction(app: &App) -> Prediction {
    let base = app.setup.base_profile(app.set.active_profile());
    app.setup.predict(&base)
}

fn predict_for(app: &App, s: &Setup) -> Prediction {
    s.predict(&s.base_profile(app.set.active_profile()))
}

fn set_text(id: &str, t: &str) {
    el(id).set_text_content(Some(t));
}

fn toggle_class(e: &Element, cls: &str, on: bool) {
    let _ = e.class_list().toggle_with_force(cls, on);
}

fn group_value(s: &Setup, group: &str) -> &'static str {
    match group {
        "process" => s.process.id(),
        "material" => s.material.id(),
        "joint" => s.joint.id(),
        "orientation" => s.orientation.id(),
        "use" => s.use_.id(),
        "ef" => {
            if s.ef_comp {
                "on"
            } else {
                "off"
            }
        }
        _ => "",
    }
}

fn set_input_if_idle(id: &str, v: f64, disabled: bool) {
    let i = input(id);
    let focused = doc().active_element().is_some_and(|a| a.id() == id);
    if !focused {
        i.set_value(&render::mm(v));
    }
    i.set_disabled(disabled);
}

/// Render everything that depends on the setup.
pub fn render_setup(app: &mut App, mode: Mode) {
    let lang = app.lang;
    let s = app.setup;
    let p = prediction(app);
    // Verdict card.
    let card = el("verdict-card");
    card.set_class_name(&format!("card-hud v-{}", p.verdict.id()));
    set_text("verdict", hud::verdict_word(lang, p.verdict));
    html_el("verdict-force").set_hidden(p.verdict != Verdict::Tight);
    set_text("verdict-use", &hud::verdict_sub(lang, &s, &p));
    set_text("reason", &hud::reason(lang, &s, &p));
    set_text("fix-text", &hud::fix_text(lang, &s, &p));
    html_el("fix-apply").set_hidden(matches!(p.fix, Fix::None | Fix::Unreachable));
    set_text("rec-text", &hud::rec_line(lang, &s, &p));
    let rec = s.with_recommended(&s.base_profile(app.set.active_profile()));
    html_el("rec-apply").set_hidden(rec == s || p.matches_use);
    set_text("sizes-line", &hud::sizes_line(lang, &s, &p));
    // Palette chips.
    if let Ok(groups) = doc().query_selector_all(".chips[data-group]") {
        for i in 0..groups.length() {
            let Some(g) = groups.item(i).and_then(|n| n.dyn_into::<Element>().ok()) else {
                continue;
            };
            let want = group_value(&s, &g.get_attribute("data-group").unwrap_or_default());
            if let Ok(chips) = g.query_selector_all(".chip") {
                for j in 0..chips.length() {
                    if let Some(c) = chips.item(j).and_then(|n| n.dyn_into::<Element>().ok()) {
                        let on = c.get_attribute("data-value").as_deref() == Some(want);
                        toggle_class(&c, "on", on);
                        let _ = c.set_attribute("aria-pressed", if on { "true" } else { "false" });
                    }
                }
            }
        }
    }
    // Orientation only matters for printed holes.
    if let Ok(Some(g)) = doc().query_selector(".chips[data-group=orientation]") {
        toggle_class(&g, "disabled", !s.joint.hole_printed());
    }
    set_input_if_idle("s-nominal", s.nominal_mm, false);
    set_input_if_idle("s-hole", s.hole_size(), !s.joint.hole_printed());
    set_input_if_idle("s-pin", s.pin_size(), !s.joint.pin_printed());
    let (hole_name, pin_name) = hud::part_names(lang, s.joint);
    set_text("s-hole-label", &format!("CAD {hole_name} (mm)"));
    set_text("s-pin-label", &format!("CAD {pin_name} (mm)"));
    let base = s.base_profile(app.set.active_profile());
    set_html(
        "s-table",
        &format!(
            "{}<p class=\"small\">{}</p>",
            hud::printed_table(lang, &s, &p, &base.name),
            render::esc(&hud::rec_line(lang, &s, &p))
        ),
    );
    set_html("presets", &hud::presets_html(lang, &s));
    // Compare.
    match app.pinned {
        Some(a) => {
            let pa = predict_for(app, &a);
            set_html("compare-out", &hud::compare_html(lang, &a, &pa, &s, &p));
        }
        None => set_html(
            "compare-out",
            &format!(
                "<p class=\"muted\">{}</p>",
                render::esc(tr(lang, "cmp_empty"))
            ),
        ),
    }
    el("unpin-a")
        .dyn_into::<web_sys::HtmlButtonElement>()
        .expect("button")
        .set_disabled(app.pinned.is_none());
    el("undo")
        .dyn_into::<web_sys::HtmlButtonElement>()
        .expect("button")
        .set_disabled(app.hist_i == 0);
    el("redo")
        .dyn_into::<web_sys::HtmlButtonElement>()
        .expect("button")
        .set_disabled(app.hist_i + 1 >= app.history.len());
    // Scene.
    let pinned = app.pinned.map(|a| (a, predict_for(app, &a)));
    let t = now();
    if let Some(v) = app.view3d.as_mut() {
        let replay = matches!(mode, Mode::Replay | Mode::Swap);
        v.set_scene(
            &s,
            &p,
            pinned.as_ref().map(|(a, pa)| (a, pa)),
            replay,
            mode == Mode::Swap,
            t,
        );
        v.set_labels(hud::labels(lang, &s, &p, pinned.is_some()));
    }
    if let Some(v) = app.view2d.as_mut() {
        v.set_scene(&s, &p, hud::verdict_word(lang, p.verdict));
    }
}

/// Make `s` the current setup, recording one undo step.
fn commit(app: &mut App, s: Setup, mode: Mode) {
    if !s.is_valid() {
        return;
    }
    if s != app.setup {
        app.history.truncate(app.hist_i + 1);
        app.history.push(s);
        if app.history.len() > HISTORY_MAX {
            app.history.remove(0);
        }
        app.hist_i = app.history.len() - 1;
        app.setup = s;
    }
    render_setup(app, mode);
}

fn undo(app: &mut App, back: bool) {
    let i = if back {
        app.hist_i.checked_sub(1)
    } else {
        (app.hist_i + 1 < app.history.len()).then_some(app.hist_i + 1)
    };
    if let Some(i) = i {
        app.hist_i = i;
        app.setup = app.history[i];
        render_setup(app, Mode::Replay);
    }
}

fn apply_size(s: &mut Setup, target: Target, v: f64) {
    match target {
        Target::Pin if s.joint.pin_printed() => s.pin_cad_mm = v,
        Target::Hole if s.joint.hole_printed() => s.hole_cad_mm = v,
        _ => s.nominal_mm = v,
    }
}

fn chip_clicked(app: &mut App, group: &str, value: &str) {
    let mut s = app.setup;
    let base = s.base_profile(app.set.active_profile());
    match group {
        "process" => {
            if let Some(p) = Process::from_id(value) {
                s.set_process(p);
            }
        }
        "material" => {
            if let Some(m) = Material::from_id(value) {
                s.set_material(m);
            }
        }
        "joint" => {
            if let Some(j) = Joint::from_id(value) {
                s.set_joint(j, &base);
            }
        }
        "orientation" => {
            if let Some(o) = Orientation::from_id(value) {
                s.orientation = o;
            }
        }
        "use" => {
            if let Some(u) = Use::from_id(value) {
                s.use_ = u;
            }
        }
        "ef" => s.ef_comp = !s.ef_comp,
        _ => return,
    }
    commit(app, s, Mode::Swap);
}

fn read_num(id: &str) -> Option<f64> {
    crate::num(id).filter(|v| (0.3..=200.0).contains(v))
}

fn sizes_from_inputs(app: &App) -> Setup {
    let mut s = app.setup;
    if let Some(v) = read_num("s-nominal") {
        s.nominal_mm = v;
    }
    if s.joint.hole_printed() {
        if let Some(v) = read_num("s-hole") {
            s.hole_cad_mm = v;
        }
    }
    if s.joint.pin_printed() {
        if let Some(v) = read_num("s-pin") {
            s.pin_cad_mm = v;
        }
    }
    s
}

fn closest(e: &Event, sel: &str) -> Option<Element> {
    e.target()?
        .dyn_into::<Element>()
        .ok()?
        .closest(sel)
        .ok()
        .flatten()
}

/// Create the 3D view (or the 2D fallback).
pub fn init_views() {
    let canvas: HtmlCanvasElement = el("scene").dyn_into().expect("canvas");
    let labels = html_el("labels");
    let dark = media("(prefers-color-scheme: dark)");
    let reduced = media("(prefers-reduced-motion: reduce)");
    let v3 = View3d::new(canvas.clone(), labels, dark).map(|mut v| {
        v.reduced_motion = reduced;
        v
    });
    with_app(|app| {
        if v3.is_none() {
            canvas.set_hidden(true);
            html_el("scene2d").set_hidden(false);
            html_el("gl-msg").set_hidden(false);
            // The 2D section has no camera or animation: hide those tools.
            if let Ok(Some(t)) = doc().query_selector(".hud-tools") {
                let _ = t.set_attribute("hidden", "");
            }
            app.view2d = Some(View2d::new(html_el("scene2d")));
        }
        app.view3d = v3;
    });
}

/// requestAnimationFrame loop driving the 3D view.
pub fn start_loop() {
    type Frame = Closure<dyn FnMut(f64)>;
    let f: Rc<RefCell<Option<Frame>>> = Rc::new(RefCell::new(None));
    let g = f.clone();
    *g.borrow_mut() = Some(Closure::new(move |t: f64| {
        with_app(|app| {
            if let Some(v) = app.view3d.as_mut() {
                v.frame(t);
            }
        });
        if let Some(cb) = f.borrow().as_ref() {
            let _ = window().request_animation_frame(cb.as_ref().unchecked_ref());
        }
    }));
    let first = g.borrow();
    if let Some(cb) = first.as_ref() {
        let _ = window().request_animation_frame(cb.as_ref().unchecked_ref());
    }
}

fn pointer(e: &Event) -> Option<PointerEvent> {
    e.clone().dyn_into::<PointerEvent>().ok()
}

fn on_size_change(target: Target, v: f64) {
    with_app(|app| {
        if app.drag_origin.is_none() {
            app.drag_origin = Some(app.setup);
        }
        let mut s = app.setup;
        apply_size(&mut s, target, v);
        if s != app.setup && s.is_valid() {
            app.setup = s;
            render_setup(app, Mode::Live);
        }
    });
}

fn on_drag_end() {
    with_app(|app| {
        if let Some(origin) = app.drag_origin.take() {
            let s = app.setup;
            app.setup = origin;
            commit(app, s, Mode::Replay);
        }
    });
}

/// JS object `{from:[x,y], to:[x,y]}` whose `toString()` is its JSON.
fn probe_object(from: [f32; 2], to: [f32; 2]) -> JsValue {
    let obj = js_sys::Object::new();
    let arr = |p: [f32; 2]| {
        let a = js_sys::Array::new();
        a.push(&JsValue::from_f64(f64::from(p[0])));
        a.push(&JsValue::from_f64(f64::from(p[1])));
        a
    };
    let _ = js_sys::Reflect::set(&obj, &"from".into(), &arr(from));
    let _ = js_sys::Reflect::set(&obj, &"to".into(), &arr(to));
    let json = format!(
        "{{\"from\":[{:.2},{:.2}],\"to\":[{:.2},{:.2}]}}",
        from[0], from[1], to[0], to[1]
    );
    let to_string = Closure::<dyn Fn() -> JsValue>::new(move || JsValue::from_str(&json));
    let desc = js_sys::Object::new();
    let _ = js_sys::Reflect::set(&desc, &"value".into(), to_string.as_ref());
    let _ = js_sys::Reflect::set(&desc, &"enumerable".into(), &JsValue::FALSE);
    let _ = js_sys::Object::define_property(&obj, &"toString".into(), &desc);
    to_string.forget();
    obj.into()
}

fn install_probe() {
    let probe = Closure::<dyn Fn(JsValue) -> JsValue>::new(|name: JsValue| {
        let Some(name) = name.as_string() else {
            return JsValue::NULL;
        };
        with_app(|app| {
            let r = if let Some(v) = app.view3d.as_mut() {
                v.probe(&name)
            } else {
                app.view2d.as_ref().and_then(|v| v.probe(&name))
            };
            r.map(|(a, b)| probe_object(a, b))
        })
        .flatten()
        .unwrap_or(JsValue::NULL)
    });
    let _ = js_sys::Reflect::set(&window(), &"__print_fit_probe".into(), probe.as_ref());
    probe.forget();
}

fn set_view_buttons(active: &str) {
    if let Ok(bs) = doc().query_selector_all(".view-btn") {
        for i in 0..bs.length() {
            if let Some(b) = bs.item(i).and_then(|n| n.dyn_into::<Element>().ok()) {
                toggle_class(
                    &b,
                    "active",
                    b.get_attribute("data-view").as_deref() == Some(active),
                );
            }
        }
    }
}

pub fn wire() {
    install_probe();

    // Presets.
    on_id("presets", "click", |e| {
        let Some(b) = closest(&e, "[data-preset]") else {
            return;
        };
        let id = b.get_attribute("data-preset").unwrap_or_default();
        with_app(|app| {
            if let Some(p) = presets().into_iter().find(|p| p.id == id) {
                commit(app, p.setup, Mode::Swap);
            }
        });
    });
    // Palette chips.
    if let Ok(groups) = doc().query_selector_all(".chips[data-group]") {
        for i in 0..groups.length() {
            let Some(g) = groups.item(i).and_then(|n| n.dyn_into::<Element>().ok()) else {
                continue;
            };
            let group = g.get_attribute("data-group").unwrap_or_default();
            on(&g, "click", move |e| {
                let Some(c) = closest(&e, ".chip") else {
                    return;
                };
                let value = c.get_attribute("data-value").unwrap_or_default();
                with_app(|app| chip_clicked(app, &group, &value));
            });
        }
    }
    // Size inputs: live while typing, one undo step on change.
    for id in ["s-nominal", "s-hole", "s-pin"] {
        on_id(id, "input", |_| {
            with_app(|app| {
                let s = sizes_from_inputs(app);
                if s != app.setup && s.is_valid() {
                    if app.drag_origin.is_none() {
                        app.drag_origin = Some(app.setup);
                    }
                    app.setup = s;
                    render_setup(app, Mode::Live);
                }
            });
        });
        on_id(id, "change", |_| on_drag_end());
    }
    on_id("fix-apply", "click", |_| {
        with_app(|app| {
            let p = prediction(app);
            let s = p.fix.apply(&app.setup);
            commit(app, s, Mode::Replay);
        });
    });
    on_id("rec-apply", "click", |_| {
        with_app(|app| {
            let s = app
                .setup
                .with_recommended(&app.setup.base_profile(app.set.active_profile()));
            commit(app, s, Mode::Replay);
        });
    });
    on_id("undo", "click", |_| {
        with_app(|app| undo(app, true));
    });
    on_id("redo", "click", |_| {
        with_app(|app| undo(app, false));
    });
    on(&window(), "keydown", |e| {
        let Ok(k) = e.clone().dyn_into::<KeyboardEvent>() else {
            return;
        };
        if !(k.ctrl_key() || k.meta_key()) {
            return;
        }
        let tag = doc()
            .active_element()
            .map(|a| a.tag_name().to_ascii_lowercase())
            .unwrap_or_default();
        if tag == "input" || tag == "textarea" || tag == "select" {
            return;
        }
        let key = k.key().to_ascii_lowercase();
        let back = match key.as_str() {
            "z" => !k.shift_key(),
            "y" => false,
            _ => return,
        };
        e.prevent_default();
        with_app(|app| undo(app, back));
    });
    on_id("pin-a", "click", |_| {
        with_app(|app| {
            app.pinned = Some(app.setup);
            render_setup(app, Mode::Refresh);
        });
    });
    on_id("unpin-a", "click", |_| {
        with_app(|app| {
            app.pinned = None;
            render_setup(app, Mode::Refresh);
        });
    });

    // Scene tools.
    on_id("play", "click", |_| {
        with_app(|app| {
            if let Some(v) = app.view3d.as_mut() {
                v.play();
            }
        });
    });
    if let Ok(bs) = doc().query_selector_all(".view-btn") {
        for i in 0..bs.length() {
            let Some(b) = bs.item(i).and_then(|n| n.dyn_into::<Element>().ok()) else {
                continue;
            };
            let id = b.get_attribute("data-view").unwrap_or_default();
            on(&b, "click", move |_| {
                set_view_buttons(&id);
                with_app(|app| {
                    if let (Some(v), Some(p)) = (app.view3d.as_mut(), ViewPreset::from_id(&id)) {
                        v.set_view(p);
                    }
                });
            });
        }
    }
    on_id("magnify", "change", |_| {
        let on = input("magnify").checked();
        if on {
            set_view_buttons("section");
        }
        with_app(|app| {
            if let Some(v) = app.view3d.as_mut() {
                v.set_magnify(on);
                v.set_view(if on {
                    ViewPreset::Section
                } else {
                    ViewPreset::Persp
                });
            }
            if !on {
                set_view_buttons("persp");
            }
            render_setup(app, Mode::Refresh);
        });
    });

    // 3D canvas gestures.
    let canvas = el("scene");
    on(&canvas, "pointerdown", |e| {
        let Some(p) = pointer(&e) else { return };
        let c = el("scene");
        let _ = c.set_pointer_capture(p.pointer_id());
        let pan = p.shift_key() || p.ctrl_key() || p.meta_key();
        with_app(|app| {
            if let Some(v) = app.view3d.as_mut() {
                v.pointer_down(
                    p.pointer_id(),
                    p.client_x() as f32,
                    p.client_y() as f32,
                    p.button(),
                    pan,
                );
            }
        });
        e.prevent_default();
    });
    on(&canvas, "pointermove", |e| {
        let Some(p) = pointer(&e) else { return };
        let act = with_app(|app| {
            app.view3d.as_mut().and_then(|v| {
                v.pointer_move(p.pointer_id(), p.client_x() as f32, p.client_y() as f32)
            })
        })
        .flatten();
        if let Some((t, v)) = act {
            on_size_change(t, v);
        }
    });
    for ev in ["pointerup", "pointercancel"] {
        on(&canvas, ev, |e| {
            let Some(p) = pointer(&e) else { return };
            let done = with_app(|app| {
                app.view3d
                    .as_mut()
                    .and_then(|v| v.pointer_up(p.pointer_id()))
            })
            .flatten();
            if done.is_some() {
                on_drag_end();
            }
        });
    }
    on(&canvas, "pointerleave", |_| {
        with_app(|app| {
            if let Some(v) = app.view3d.as_mut() {
                v.leave();
            }
        });
    });
    on(&canvas, "wheel", |e| {
        if let Ok(w) = e.clone().dyn_into::<WheelEvent>() {
            e.prevent_default();
            let dy = w.delta_y() as f32 * if w.delta_mode() == 1 { 16.0 } else { 1.0 };
            with_app(|app| {
                if let Some(v) = app.view3d.as_mut() {
                    v.wheel(dy);
                }
            });
        }
    });
    on(&canvas, "dblclick", |_| {
        set_view_buttons("persp");
        input("magnify").set_checked(false);
        with_app(|app| {
            if let Some(v) = app.view3d.as_mut() {
                if v.magnify {
                    v.set_magnify(false);
                }
                v.set_view(ViewPreset::Persp);
            }
        });
    });
    on(&canvas, "contextmenu", |e| e.prevent_default());

    // 2D fallback gestures.
    let s2 = el("scene2d");
    on(&s2, "pointerdown", |e| {
        let Some(p) = pointer(&e) else { return };
        let grabbed = with_app(|app| {
            app.view2d
                .as_mut()
                .is_some_and(|v| v.pointer_down(p.client_x() as f32, p.client_y() as f32))
        })
        .unwrap_or(false);
        if grabbed {
            let _ = el("scene2d").set_pointer_capture(p.pointer_id());
            e.prevent_default();
        }
    });
    on(&s2, "pointermove", |e| {
        let Some(p) = pointer(&e) else { return };
        let act = with_app(|app| {
            app.view2d
                .as_mut()
                .and_then(|v| v.pointer_move(p.client_x() as f32, p.client_y() as f32))
        })
        .flatten();
        if let Some((t, v)) = act {
            on_size_change(t, v);
        }
    });
    for ev in ["pointerup", "pointercancel"] {
        on(&s2, ev, |_| {
            let done = with_app(|app| app.view2d.as_mut().and_then(|v| v.pointer_up())).flatten();
            if done.is_some() {
                on_drag_end();
            }
        });
    }

    // Bottom sheet (mobile): drag the grip to resize.
    let grip = el("sheet-grip");
    let dragging = Rc::new(RefCell::new(false));
    let d1 = dragging.clone();
    on(&grip, "pointerdown", move |e| {
        if let Some(p) = pointer(&e) {
            let _ = el("sheet-grip").set_pointer_capture(p.pointer_id());
            *d1.borrow_mut() = true;
            e.prevent_default();
        }
    });
    let d2 = dragging.clone();
    on(&grip, "pointermove", move |e| {
        if !*d2.borrow() {
            return;
        }
        let Some(p) = pointer(&e) else { return };
        let app_el: HtmlElement = html_el("app");
        let r = app_el.get_bounding_client_rect();
        let h = (r.bottom() - f64::from(p.client_y())).clamp(110.0, r.height() * 0.88);
        let _ = app_el
            .style()
            .set_property("--sheet-h", &format!("{h:.0}px"));
    });
    for ev in ["pointerup", "pointercancel"] {
        let d3 = dragging.clone();
        on(&grip, ev, move |_| *d3.borrow_mut() = false);
    }
}
