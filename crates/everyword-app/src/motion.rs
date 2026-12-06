//! Declarative 20-law motion specification for `everyword`.
//!
//! Mirrors the physics and timing tables of `EveryAI CreatorStudio` (`studio.css`, `physics.ts`)
//! and `Wubble` (`tokens.slint`) built directly onto `parallax::motion`:
//! 1. Ease-out for entrances (`EASE_OUT`: `cubic-bezier(0.22, 1.0, 0.36, 1.0)`)
//! 2. Dropdowns at 150–250ms (`DROPDOWN_OPEN_MS = 200`)
//! 3. Stagger list rows by 30ms (`ROW_STAGGER_MS = 30`)
//! 4. Scale to 0.97 on press (`PRESS_SCALE = 0.97`, `PRESS_IN_MS = 120`, `PRESS_OUT_MS = 200`)
//! 5. Stretch moving knobs 12% (`KNOB_STRETCH = 0.12`)
//! 6. Stagger as details settle (`DETAIL_SETTLE_STAGGER_MS = 30`)
//! 7. Arcs for object movement (`arc_bounds` via `MaterialRectArcTween`)
//! 8. Pulse to confirm success (`PULSE_MS = 650`)
//! 9. Ease-in-out for moves (`EASE_IN_OUT`: `cubic-bezier(0.65, 0.0, 0.35, 1.0)`)
//! 10. Start popovers at 0.95 (`POPOVER_START_SCALE = 0.95`)
//! 11. Enter from the trigger (`MenuOpen::FromAnchor { start_scale: 0.95 }` + glass `morph`)
//! 12. Exit to the trigger (`Presence` exit scale to `0.95`)
//! 13. No bounce on everyday UI (`SETTLE_SPRING` critically damped, `overshoot_clamping: true`)
//! 14. Don't tween while held (`1:1` direct tracking during drag/hold)
//! 15. Make exits 20% shorter (`exit_ms(enter)` = `enter * 4 / 5`)
//! 16. Overlap old & new states (`OVERLAP_IN_MS = 240`, `OVERLAP_OUT_MS = 192`)
//! 17. Masks for reveals & colour (`animate_size` clip + `BackdropMaterial::mask`)
//! 18. Crossfade icons + blur (`ICON_SWAP_MS = 200`)
//! 19. Rubber band past bounds (`rubber_band(delta, k)`)
//! 20. Reuse the same `layoutId` (`LayoutExt::layout` + shared rail indicator bounds)

use std::time::Duration;

use parallax::gpui::{Bounds, Pixels, Point, px};
use parallax::motion::curves::{Cubic, Curve as _};
use parallax::motion::{
    Animatable as _, BaseAnimationBuilder as _, Chain as _, Effects, LinearTransition,
    MaterialRectArcTween, Spring, Timing, Transition,
};

/// `CreatorStudio` & `Wubble` entrance curve: `cubic-bezier(0.22, 1.0, 0.36, 1.0)`.
pub const EASE_OUT: Cubic = Cubic::new(0.22, 1.0, 0.36, 1.0);
/// `CreatorStudio` & `Wubble` move curve: `cubic-bezier(0.65, 0.0, 0.35, 1.0)`.
pub const EASE_IN_OUT: Cubic = Cubic::new(0.65, 0.0, 0.35, 1.0);
/// `CreatorStudio` & `Wubble` exit curve: `cubic-bezier(0.55, 0.0, 1.0, 0.45)`.
pub const EASE_IN: Cubic = Cubic::new(0.55, 0.0, 1.0, 0.45);

/// Law #15: every exit duration is exactly 20% shorter (`0.8×`) than its entrance.
pub const fn exit_ms(enter_ms: u64) -> u64 {
    (enter_ms * 4) / 5
}

/// Law #2 & #15: dropdowns and popovers open in `200ms` (inside `150..=250ms`), exit in `160ms` (`-20%`).
pub const DROPDOWN_OPEN_MS: u64 = 200;
pub const DROPDOWN_CLOSE_MS: u64 = exit_ms(DROPDOWN_OPEN_MS);

/// Law #16 & #15: overlapping tab/view swaps (`240ms` in, `192ms` out).
pub const OVERLAP_IN_MS: u64 = 240;
pub const OVERLAP_OUT_MS: u64 = exit_ms(OVERLAP_IN_MS);

/// Floating drawer / staging sheet entrance (`280ms` ease-out) and exit (`224ms` ease-in, `-20%`).
pub const PANEL_IN_MS: u64 = 280;
pub const PANEL_OUT_MS: u64 = exit_ms(PANEL_IN_MS);

/// Law #9: spatial moves (sliding segmented thumb, paper re-center, disclosure height) at `240ms`.
pub const MOVE_MS: u64 = 240;

/// Law #3 & #6: list rows and settling details stagger by `30ms`.
pub const ROW_STAGGER_MS: u64 = 30;

/// Law #4: tactile press scale (`0.97` over `120ms` in, `200ms` ease-out release).
pub const PRESS_SCALE: f32 = 0.97;
pub const PRESS_IN_MS: u64 = 120;
pub const PRESS_OUT_MS: u64 = 200;

/// Law #5: moving switch knobs and rail indicators stretch by `12%` along travel.
pub const KNOB_STRETCH: f32 = 0.12;

/// Law #10: popovers, menus, and anchored sheets start and end at `0.95` scale.
pub const POPOVER_START_SCALE: f32 = 0.95;

/// Law #8 & #18: confirmation pulse (`650ms`) and icon crossfade (`200ms`).
pub const PULSE_MS: u64 = 650;
pub const ICON_SWAP_MS: u64 = 200;

/// Law #7: staged figure arc-flight duration onto the page (`300ms`).
pub const ARC_FLIGHT_MS: u64 = 300;

/// Law #19: rubber-band stiffness constants (`physics.ts`: `26` controls, `34` seams).
pub const RUBBER_CONTROL_K: f32 = 26.0;
pub const RUBBER_SEAM_K: f32 = 34.0;

pub fn entrance_transition(ms: u64) -> Transition {
    Timing::new(Duration::from_millis(ms), EASE_OUT).into()
}

pub fn exit_transition(enter_ms: u64) -> Transition {
    Timing::new(Duration::from_millis(exit_ms(enter_ms)), EASE_IN).into()
}

pub fn move_transition() -> Transition {
    Timing::new(Duration::from_millis(MOVE_MS), EASE_IN_OUT).into()
}

/// Law #13: critically damped settle spring (`ζ = 1.0`, `overshoot_clamping = true`) — zero bounce on everyday UI.
pub fn calm_settle_spring() -> Transition {
    Spring {
        overshoot_clamping: true,
        ..Spring::with_duration(Duration::from_millis(240), 1.0)
    }
    .into()
}

/// Law #20 & #9: shared-`layoutId` transition moving elements smoothly along `EASE_IN_OUT` with zero bounce.
pub fn shared_layout_transition() -> LinearTransition {
    LinearTransition::default()
        .duration(Duration::from_millis(MOVE_MS))
        .easing(EASE_IN_OUT)
}

/// Law #10, #11, #1: popover/sheet entrance chain (`0.95 → 1.0` scale + fade + gentle `6px` lift on `EASE_OUT`).
pub fn popover_enter_effects(origin_offset: Point<Pixels>) -> Effects {
    Effects::new()
        .fade_in()
        .duration(Duration::from_millis(DROPDOWN_OPEN_MS))
        .curve(EASE_OUT)
        .scale(Some(POPOVER_START_SCALE), Some(1.0))
        .move_(Some(origin_offset), Some(Point::new(px(0.), px(0.))))
}

/// Law #12 & #15: popover/sheet exit chain (`1.0 → 0.95` back toward trigger in `160ms` `-20%` on `EASE_IN`).
pub fn popover_exit_effects(origin_offset: Point<Pixels>) -> Effects {
    Effects::new()
        .fade_out()
        .duration(Duration::from_millis(DROPDOWN_CLOSE_MS))
        .curve(EASE_IN)
        .scale(Some(1.0), Some(POPOVER_START_SCALE))
        .move_(Some(Point::new(px(0.), px(0.))), Some(origin_offset))
}

/// Law #16 & #1: overlapping section/tab entrance (`240ms` ease-out rise + fade).
pub fn overlap_enter_effects() -> Effects {
    Effects::new()
        .fade_in()
        .duration(Duration::from_millis(OVERLAP_IN_MS))
        .curve(EASE_OUT)
        .move_y(Some(px(5.)), Some(px(0.)))
}

/// Law #16 & #15: overlapping section/tab exit (`192ms` `-20%` fade + upward drift).
pub fn overlap_exit_effects() -> Effects {
    Effects::new()
        .fade_out()
        .duration(Duration::from_millis(OVERLAP_OUT_MS))
        .curve(EASE_IN_OUT)
        .move_y(Some(px(0.)), Some(px(-5.)))
}

/// Law #3 & #6: staggered row/detail entrance (`30ms * index` delay, `200ms` ease-out).
pub fn staggered_row_effects(index: usize) -> Effects {
    let delay_ms = (index.min(12) as u64) * ROW_STAGGER_MS;
    Effects::new()
        .fade_in()
        .delay(Duration::from_millis(delay_ms))
        .duration(Duration::from_millis(DROPDOWN_OPEN_MS))
        .curve(EASE_OUT)
        .move_y(Some(px(6.)), Some(px(0.)))
}

/// Law #19: exact hyperbolic rubber-band curve from `physics.ts`:
/// `sign(d) * k * (1 - 1 / (|d| / k + 1))`.
/// Slope is `1.0` at `d = 0` (seamless handoff from `1:1` tracking) and asymptotically approaches `±k`.
pub fn rubber_band(delta: f32, k: f32) -> f32 {
    if k <= 0.0 || delta == 0.0 {
        return 0.0;
    }
    let abs_d = delta.abs();
    delta.signum() * k * (1.0 - 1.0 / (abs_d / k + 1.0))
}

/// Clamps `raw` to `[min, max]` with smooth rubber-band resistance past either bound while held (Law #14 & #19).
pub fn rubber_clamp(raw: f32, min: f32, max: f32, k: f32) -> f32 {
    if raw < min {
        min + rubber_band(raw - min, k)
    } else if raw > max {
        max + rubber_band(raw - max, k)
    } else {
        raw
    }
}

/// Law #5: computes the mid-flight horizontal stretch factor (`1.0` at endpoints, `1.12` at `t = 0.5`).
pub fn knob_stretch_at(progress: f32) -> f32 {
    let p = progress.clamp(0.0, 1.0);
    let bell = 4.0 * p * (1.0 - p);
    1.0 + KNOB_STRETCH * bell
}

/// Law #7: evaluates curved 2D object trajectory between `from` and `to` along `MaterialRectArcTween`.
pub fn arc_bounds(from: Bounds<Pixels>, to: Bounds<Pixels>, progress: f32) -> Bounds<Pixels> {
    let eased = EASE_OUT.transform(progress.clamp(0.0, 1.0));
    MaterialRectArcTween::new(from, to).evaluate(eased)
}

#[cfg(test)]
mod tests {
    use super::*;
    use parallax::gpui::{point, size};

    #[test]
    fn twenty_law_motion_invariants_table() {
        // Exits are strictly 20% shorter than entrances; dropdowns sit inside 150..=250ms.
        let timing_rows = [
            ("dropdown open/close", DROPDOWN_OPEN_MS, DROPDOWN_CLOSE_MS, true),
            ("overlap in/out", OVERLAP_IN_MS, OVERLAP_OUT_MS, false),
            ("panel in/out", PANEL_IN_MS, PANEL_OUT_MS, false),
        ];
        for (name, enter, exit, check_dropdown_window) in timing_rows {
            assert_eq!(exit * 5, enter * 4, "{name}: exit must be 20% shorter");
            if check_dropdown_window {
                assert!(
                    (150..=250).contains(&enter),
                    "{name}: dropdown duration {enter}ms must be within 150..=250ms"
                );
            }
        }

        assert_eq!(ROW_STAGGER_MS, 30);
        assert!((PRESS_SCALE - 0.97).abs() < 1e-6);
        assert!((POPOVER_START_SCALE - 0.95).abs() < 1e-6);
        assert!((knob_stretch_at(0.0) - 1.0).abs() < 1e-6);
        assert!((knob_stretch_at(0.5) - 1.12).abs() < 1e-6);
        assert!((knob_stretch_at(1.0) - 1.0).abs() < 1e-6);

        // Rubber-band invariants: zero at 0, odd symmetry, strictly bounded by k, monotonic.
        let rb_rows = [
            ("zero", 0.0, 34.0, 0.0),
            ("small drag", 10.0, 34.0, 34.0 * (1.0 - 1.0 / (10.0 / 34.0 + 1.0))),
            ("huge drag stays under k", 10_000.0, 34.0, 33.885),
        ];
        for (name, d, k, approx) in rb_rows {
            let pos = rubber_band(d, k);
            let neg = rubber_band(-d, k);
            assert!((pos + neg).abs() < 1e-5, "{name}: odd symmetry");
            assert!(pos.abs() < k, "{name}: bounded by asymptote k");
            assert!((pos - approx).abs() < 0.2, "{name}: got {pos}, expected ~{approx}");
        }

        // Arc movement deviates onto a curved path off the straight chord midpoint when dx & dy > 2px.
        let from = Bounds::new(point(px(900.), px(90.)), size(px(280.), px(160.)));
        let to = Bounds::new(point(px(320.), px(420.)), size(px(280.), px(160.)));
        let mid_arc = arc_bounds(from, to, 0.5);
        assert_eq!(arc_bounds(from, to, 0.0), from);
        assert_eq!(arc_bounds(from, to, 1.0), to);
        let linear_mid_y = (90.0 + 420.0) * 0.5;
        assert!(
            (mid_arc.origin.y.as_f32() - linear_mid_y).abs() > 4.0,
            "Arc trajectory must curve away from straight diagonal chord"
        );
    }
}
