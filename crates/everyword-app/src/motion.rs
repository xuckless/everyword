//! `design.motion`, 1:1: `CreatorStudio`'s curves and timings (exits shorter than entrances), and the
//! moves the design's stylesheet and scripts make with them: menus that grow from their trigger,
//! overlapping swaps that swipe sideways, docked panels that slide, the inspector seam's rubber band, the
//! save pulse and the staged figure's arc onto the page.

use std::time::Duration;

use parallax::gpui::{Bounds, Pixels, Point, point, px, size};
use parallax::motion::curves::{Cubic, Curve as _};
use parallax::motion::chain::ScaleEffect;
use parallax::motion::{Chain as _, Effects, Timing, Transition};

/// Entrances.
pub const EASE_OUT: Cubic = Cubic::new(0.22, 1.0, 0.36, 1.0);
/// Moves.
pub const EASE_IN_OUT: Cubic = Cubic::new(0.65, 0.0, 0.35, 1.0);
/// Exits.
pub const EASE_IN: Cubic = Cubic::new(0.55, 0.0, 1.0, 0.45);
/// CSS's default `ease`: what the design's transitions run on when they name no curve (`--t-hover`).
pub const EASE: Cubic = Cubic::new(0.25, 0.1, 0.25, 1.0);
/// Raw progress, for moves that apply their own curve ([`pulse`], [`arc_bounds`]).
pub const LINEAR: Cubic = Cubic::new(0.0, 0.0, 1.0, 1.0);

/// Menus and popovers: from the trigger, from 0.95.
pub const OPEN_MS: u64 = 200;
pub const CLOSE_MS: u64 = 160;
/// Segmented thumb, switch knob, panels' width, page re-centre, zoom.
pub const MOVE_MS: u64 = 260;
pub const PANEL_IN_MS: u64 = 280;
pub const PANEL_OUT_MS: u64 = 224;
/// Tab swaps: the old one leaves while the new one sweeps in from the right.
pub const OVERLAP_IN_MS: u64 = 240;
pub const OVERLAP_OUT_MS: u64 = 190;
/// How far a swap's panes travel sideways as they pass each other.
pub const OVERLAP_DRIFT: f32 = 12.0;
pub const HOVER_MS: u64 = 150;
pub const PRESS_MS: u64 = 120;
pub const PRESS_SCALE: f32 = 0.97;
pub const POPOVER_SCALE: f32 = 0.95;
/// How far a row swipes in from the left as it arrives. Every row moves together: a per-row
/// stagger left the panel blank for a beat, then flashed rows in one by one.
pub const ROW_SWIPE: f32 = 12.0;
pub const KNOB_STRETCH: f32 = 0.12;
/// Save dot, landed figure.
pub const PULSE_MS: u64 = 700;
/// How far the pulse ring spreads (`pulse0`: two units).
pub const PULSE_SPREAD: f32 = 8.0;
/// Figure flight.
pub const ARC_MS: u64 = 420;
/// The figure's highest lift above the straight line, and its share of the distance.
pub const ARC_LIFT_MAX: f32 = 160.0;
pub const ARC_LIFT_SHARE: f32 = 0.3;
/// Share of the overshoot the inspector seam follows past its limits.
pub const SEAM_RUBBER: f32 = 0.3;

pub fn timing(ms: u64, curve: Cubic) -> Transition {
    Timing::new(Duration::from_millis(ms), curve).into()
}

/// `transition: background-color var(--t-hover), color var(--t-hover)`: colours under the pointer.
pub fn hover() -> Transition {
    timing(HOVER_MS, EASE)
}

/// `.btn { transition: scale var(--t-open) var(--out) }` and `:active { transition-duration: var(--t-press) }`:
/// a press goes down at the press's speed and comes back at the open's.
pub fn press(held: bool) -> Transition {
    timing(if held { PRESS_MS } else { OPEN_MS }, EASE_OUT)
}

/// Panels' width, the page re-centring and zoom.
pub fn move_transition() -> Transition {
    timing(MOVE_MS, EASE_IN_OUT)
}

/// `.pops`: floating glass grows from `anchor` (fractions of its size: the trigger's side) at 0.95 and
/// fades in.
pub fn pop_in(anchor: Point<f32>) -> Effects {
    Effects::new()
        .fade_in()
        .duration(Duration::from_millis(OPEN_MS))
        .curve(EASE_OUT)
        .add_effect(ScaleEffect { begin: POPOVER_SCALE, end: 1.0, alignment: anchor })
}

/// `.pops.closing`: back toward `anchor`, 20% faster.
pub fn pop_out(anchor: Point<f32>) -> Effects {
    Effects::new()
        .fade_out()
        .duration(Duration::from_millis(CLOSE_MS))
        .curve(EASE_IN)
        .add_effect(ScaleEffect { begin: 1.0, end: POPOVER_SCALE, alignment: anchor })
}

/// The new pane swipes in from the right as it fades in (a left-to-right pass, not a rise).
pub fn overlap_in() -> Effects {
    Effects::new()
        .fade_in()
        .duration(Duration::from_millis(OVERLAP_IN_MS))
        .curve(EASE_OUT)
        .move_x(Some(px(OVERLAP_DRIFT)), Some(px(0.)))
}

/// The old pane swipes out to the left as it fades away.
pub fn overlap_out() -> Effects {
    Effects::new()
        .fade_out()
        .duration(Duration::from_millis(OVERLAP_OUT_MS))
        .curve(EASE_IN_OUT)
        .move_x(Some(px(0.)), Some(px(-OVERLAP_DRIFT)))
}

/// A panel's rows swipe in together from the left — one shared motion for the whole panel, never
/// a stagger: delayed rows left a turning menu blank, then flashed in one by one. The index is
/// kept for call-site symmetry and deliberately unused.
pub fn row_in(_index: usize) -> Effects {
    Effects::new()
        .fade_in()
        .duration(Duration::from_millis(OPEN_MS))
        .curve(EASE_OUT)
        .move_x(Some(px(-ROW_SWIPE)), Some(px(0.)))
}

/// A docked panel sliding in from `from_x` (its own width, signed toward its window edge).
pub fn panel_in(from_x: f32) -> Effects {
    Effects::new()
        .duration(Duration::from_millis(PANEL_IN_MS))
        .curve(EASE_OUT)
        .move_x(Some(px(from_x)), Some(px(0.)))
}

/// A docked panel sliding out to `to_x`.
pub fn panel_out(to_x: f32) -> Effects {
    Effects::new()
        .duration(Duration::from_millis(PANEL_OUT_MS))
        .curve(EASE_IN)
        .move_x(Some(px(0.)), Some(px(to_x)))
}

/// The inspector seam while held: 1:1 inside the limits, `SEAM_RUBBER` of the overshoot past them.
pub fn rubber(raw: f32, min: f32, max: f32) -> f32 {
    if raw < min {
        min - (min - raw) * SEAM_RUBBER
    } else if raw > max {
        max + (raw - max) * SEAM_RUBBER
    } else {
        raw
    }
}

/// `pulse0`: a mint ring spreading from 0 to `PULSE_SPREAD` as it fades, at linear `progress`.
/// Returns the ring's spread and alpha.
pub fn pulse(progress: f32) -> (f32, f32) {
    let t = EASE_OUT.transform(progress.clamp(0., 1.));
    (PULSE_SPREAD * t, 1. - t)
}

/// The staged figure's flight from the sheet to the page at linear `progress`: eased by `EASE_IN_OUT`,
/// it travels the straight line lifted by a parabola (`4t(1 - t)` of the lift) and scales to its place.
pub fn arc_bounds(from: Bounds<Pixels>, to: Bounds<Pixels>, progress: f32) -> Bounds<Pixels> {
    let t = EASE_IN_OUT.transform(progress.clamp(0., 1.));
    let (dx, dy) = ((to.origin.x - from.origin.x).as_f32(), (to.origin.y - from.origin.y).as_f32());
    let lift = (dx.hypot(dy) * ARC_LIFT_SHARE).min(ARC_LIFT_MAX) * 4. * t * (1. - t);
    let lerp = |a: Pixels, b: Pixels| a + (b - a) * t;
    Bounds::new(
        point(from.origin.x + px(dx * t), from.origin.y + px(dy * t - lift)),
        size(lerp(from.size.width, to.size.width), lerp(from.size.height, to.size.height)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exits_are_shorter_than_entrances() {
        for (name, enter, exit) in [
            ("menu", OPEN_MS, CLOSE_MS),
            ("panel", PANEL_IN_MS, PANEL_OUT_MS),
            ("overlap", OVERLAP_IN_MS, OVERLAP_OUT_MS),
        ] {
            assert!(exit < enter, "{name}: exit {exit}ms is shorter than entrance {enter}ms");
            assert!(exit * 10 >= enter * 7, "{name}: exit is about 20% shorter, not more");
        }
    }

    #[test]
    fn the_seam_follows_a_fraction_of_the_overshoot() {
        for (raw, want) in [(300., 300.), (200., 248. - 48. * SEAM_RUBBER), (400., 360. + 40. * SEAM_RUBBER)] {
            assert!((rubber(raw, 248., 360.) - want).abs() < 1e-4, "rubber({raw}) = {want}");
        }
    }

    #[test]
    fn the_figure_flies_an_arc_and_lands_in_place() {
        let from = Bounds::new(point(px(900.), px(90.)), size(px(100.), px(56.)));
        let to = Bounds::new(point(px(300.), px(500.)), size(px(400.), px(224.)));
        assert_eq!(arc_bounds(from, to, 0.), from);
        assert_eq!(arc_bounds(from, to, 1.), to);
        let mid = arc_bounds(from, to, 0.5);
        let straight_y = (90. + 500.) / 2.;
        assert!(mid.origin.y.as_f32() < straight_y - 100., "the flight lifts above the straight line");
        assert_eq!(pulse(0.), (0., 1.));
        assert_eq!(pulse(1.), (PULSE_SPREAD, 0.));
    }
}
