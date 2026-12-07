//! Declarative 20-law motion specification for `everyword`.
//!
//! Shared timing, spring response, and geometry for editor chrome.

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

/// Fast arrival with a small rebound for finite entrance effects.
pub const REBOUND: Cubic = Cubic::new(0.18, 1.45, 0.35, 1.0);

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

/// Law #3 & #6: list rows and settling details stagger by `12ms`.
pub const ROW_STAGGER_MS: u64 = 12;

/// Law #4: tactile press scale (`0.97` over `120ms` in, `200ms` ease-out release).
pub const PRESS_SCALE: f32 = 0.97;
pub const PRESS_IN_MS: u64 = 120;
pub const PRESS_OUT_MS: u64 = 200;

/// Law #5: moving switch knobs and rail indicators stretch by `28%` along travel.
pub const KNOB_STRETCH: f32 = 0.28;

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
    Spring::from_response(Duration::from_millis(220), 0.59).into()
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
        .scale(Some(POPOVER_START_SCALE), Some(1.0)).curve(REBOUND)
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
        .move_y(Some(px(9.)), Some(px(0.))).curve(REBOUND)
}

/// Law #16 & #15: overlapping section/tab exit (`192ms` `-20%` fade + upward drift).
pub fn overlap_exit_effects() -> Effects {
    Effects::new()
        .fade_out()
        .duration(Duration::from_millis(OVERLAP_OUT_MS))
        .curve(EASE_IN_OUT)
        .move_y(Some(px(0.)), Some(px(-5.)))
}

/// Law #3 & #6: staggered row/detail entrance (`12ms * index` delay, `200ms` ease-out).
pub fn staggered_row_effects(index: usize) -> Effects {
    let delay_ms = (index.min(12) as u64) * ROW_STAGGER_MS;
    Effects::new()
        .fade_in()
        .delay(Duration::from_millis(delay_ms))
        .duration(Duration::from_millis(DROPDOWN_OPEN_MS))
        .curve(EASE_OUT)
        .move_y(Some(px(6.)), Some(px(0.))).curve(REBOUND)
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

/// Stretch toward the target and compress at the ends of the rail during overshoot.
pub fn rail_edges(position: f32, target: f32, segments: usize) -> (f32, f32) {
    let end = segments.max(1) as f32;
    let stretch = (target - position).abs().min(1.) * KNOB_STRETCH;
    (
        (position - stretch * 0.5).clamp(0., end - 0.5),
        (position + 1. + stretch * 0.5).clamp(0.5, end),
    )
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

        assert_eq!(ROW_STAGGER_MS, 12);
        assert!((PRESS_SCALE - 0.97).abs() < 1e-6);
        assert!((POPOVER_START_SCALE - 0.95).abs() < 1e-6);
        for (position, target, left, right) in [
            (1., 1., 1., 2.), (1., 2., 0.86, 2.14),
            (-0.2, 0., 0., 0.828), (3.2, 3., 3.172, 4.),
        ] {
            let edges = rail_edges(position, target, 4);
            assert!((edges.0 - left).abs() < 1e-5 && (edges.1 - right).abs() < 1e-5);
        }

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
