//! Explicit, predictable image placement math and staging state machine.
//!
//! Images never silently wreck page layout ("two continents colliding"). Every placement checks
//! the target dimensions against the remaining [`SpaceBudget`] and returns a typed [`FitOutcome`]
//! so the UI can either place cleanly, loudly warn, or route the user through the explicit
//! [`ImageStagingState`] workflow.

use serde::{Deserialize, Serialize};

use crate::CoreError;
use crate::style::TextAlign;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ImageDimensions {
    pub width_px: u32,
    pub height_px: u32,
}

impl ImageDimensions {
    pub fn new(width_px: u32, height_px: u32) -> Result<Self, CoreError> {
        if width_px == 0 || height_px == 0 {
            return Err(CoreError::InvalidImageDimensions {
                width: width_px,
                height: height_px,
            });
        }
        Ok(Self {
            width_px,
            height_px,
        })
    }

    pub fn aspect_ratio(self) -> f32 {
        self.width_px as f32 / (self.height_px.max(1) as f32)
    }

    /// Aspect-ratio-preserving dimensions scaled to fit within `(max_width_pt, max_height_pt)`.
    /// Floored, never rounded up past the budget, so a suggestion always fits when re-checked;
    /// a non-finite or negative budget dimension scales to nothing.
    pub fn scaled_to_fit(self, max_width_pt: f32, max_height_pt: f32) -> (f32, f32) {
        let w = self.width_px as f32;
        let h = self.height_px as f32;
        if !(w > 0.0 && h > 0.0) {
            return (0.0, 0.0);
        }
        let budget_w = if max_width_pt.is_finite() { max_width_pt.max(0.0) } else { 0.0 };
        let budget_h = if max_height_pt.is_finite() { max_height_pt.max(0.0) } else { 0.0 };
        let scale = (budget_w / w).min(budget_h / h).clamp(0.0, 1.0);
        ((w * scale).floor(), (h * scale).floor())
    }
}

/// Built-in high-resolution procedural vector graphics kinds for in-house figures & diagrams,
/// alongside user-supplied file paths.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum ImageVisualKind {
    #[default]
    CircuitSchematic,
    ArchitectureDiagram,
    WaveformPlot,
}

impl ImageVisualKind {
    pub const ALL: [(Self, &'static str, ImageDimensions); 3] = [
        (
            Self::CircuitSchematic,
            "Logic Schematic (800×460)",
            ImageDimensions {
                width_px: 800,
                height_px: 460,
            },
        ),
        (
            Self::ArchitectureDiagram,
            "System Diagram (520×240)",
            ImageDimensions {
                width_px: 520,
                height_px: 240,
            },
        ),
        (
            Self::WaveformPlot,
            "Timing Plot (420×160)",
            ImageDimensions {
                width_px: 420,
                height_px: 160,
            },
        ),
    ];
}

/// Available layout space at the target insertion point on the page.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct SpaceBudget {
    pub available_width_pt: f32,
    pub remaining_height_pt: f32,
}

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub enum FitOutcome {
    /// Image fits cleanly in the remaining space without displacing surrounding layout.
    Fits { width_pt: f32, height_pt: f32 },
    /// Image exceeds the remaining space; UI must warn loudly and offer aspect-ratio-preserving fit.
    NotEnoughSpace {
        overflow_width_pt: f32,
        overflow_height_pt: f32,
        suggested_width_pt: f32,
        suggested_height_pt: f32,
    },
}

/// Checks whether an image at `(desired_width_pt, desired_height_pt)` fits in `budget`.
/// Only finite, positive sizes fit: NaN, infinite, zero or negative dimensions (or a non-finite
/// budget) are `NotEnoughSpace`, never a silent `Fits` — `(NaN - budget).max(0.0) == 0.0` must
/// not let poisoned geometry through.
pub fn check_image_fit(
    intrinsic: ImageDimensions,
    desired_width_pt: f32,
    desired_height_pt: f32,
    budget: SpaceBudget,
) -> FitOutcome {
    let sizes_ok = desired_width_pt.is_finite()
        && desired_height_pt.is_finite()
        && desired_width_pt > 0.0
        && desired_height_pt > 0.0;
    let budget_ok = budget.available_width_pt.is_finite()
        && budget.remaining_height_pt.is_finite()
        && budget.available_width_pt >= 0.0
        && budget.remaining_height_pt >= 0.0;
    let overflow = |desired: f32, available: f32| {
        let over = desired - available;
        if over.is_finite() { over.max(0.0) } else if desired.is_nan() { 0.0 } else { f32::INFINITY }
    };
    let overflow_w = overflow(desired_width_pt, budget.available_width_pt);
    let overflow_h = overflow(desired_height_pt, budget.remaining_height_pt);

    if sizes_ok && budget_ok && overflow_w == 0.0 && overflow_h == 0.0 {
        return FitOutcome::Fits {
            width_pt: desired_width_pt,
            height_pt: desired_height_pt,
        };
    }

    let (suggested_width_pt, suggested_height_pt) =
        intrinsic.scaled_to_fit(budget.available_width_pt, budget.remaining_height_pt);

    FitOutcome::NotEnoughSpace {
        overflow_width_pt: overflow_w,
        overflow_height_pt: overflow_h,
        suggested_width_pt,
        suggested_height_pt,
    }
}

/// Explicit state machine for staging & sizing an image before committing it to the document.
#[derive(Debug, Clone, PartialEq)]
pub enum ImageStagingState {
    Closed,
    Staging {
        visual: ImageVisualKind,
        caption: String,
        intrinsic: ImageDimensions,
        width_pt: f32,
        height_pt: f32,
        lock_aspect: bool,
        align: TextAlign,
        budget: SpaceBudget,
        fit: FitOutcome,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum ImageStagingEvent {
    Open {
        visual: ImageVisualKind,
        caption: String,
        budget: SpaceBudget,
    },
    SetWidth(f32),
    SetHeight(f32),
    SetLockAspect(bool),
    SetAlign(TextAlign),
    ShrinkToFit,
    Cancel,
    Commit,
    /// Places a figure too tall for the space left on its page at the top of the next one: closes only
    /// when the staged size fits `page`, an empty page's body.
    CommitToNextPage { page: SpaceBudget },
}

/// Pure transition table for [`ImageStagingState`]. Every transition is handled here; add a variant
/// or arm rather than scattering flags across UI views.
pub fn transition_image_staging(
    state: ImageStagingState,
    event: ImageStagingEvent,
) -> ImageStagingState {
    match (state, event) {
        (_, ImageStagingEvent::Open { visual, caption, budget }) => {
            let intrinsic = ImageVisualKind::ALL
                .iter()
                .find(|(k, _, _)| *k == visual)
                .map(|(_, _, dims)| *dims)
                .unwrap_or(ImageDimensions {
                    width_px: 420,
                    height_px: 200,
                });
            let width_pt = intrinsic.width_px as f32;
            let height_pt = intrinsic.height_px as f32;
            let fit = check_image_fit(intrinsic, width_pt, height_pt, budget);
            ImageStagingState::Staging {
                visual,
                caption,
                intrinsic,
                width_pt,
                height_pt,
                lock_aspect: true,
                align: TextAlign::Left,
                budget,
                fit,
            }
        }
        (ImageStagingState::Closed, _) => ImageStagingState::Closed,
        (_, ImageStagingEvent::Cancel) => ImageStagingState::Closed,
        (
            ImageStagingState::Staging {
                fit: FitOutcome::Fits { .. },
                width_pt,
                height_pt,
                ..
            },
            ImageStagingEvent::Commit,
        ) if width_pt.is_finite() && height_pt.is_finite() && width_pt > 0.0 && height_pt > 0.0 => {
            ImageStagingState::Closed
        }
        // Refuses silent overflow: committing an oversized image keeps Staging open so the warning stays visible.
        (
            s @ ImageStagingState::Staging {
                fit: FitOutcome::NotEnoughSpace { .. },
                ..
            },
            ImageStagingEvent::Commit,
        ) => s,
        // A `Fits` recorded for a non-positive or non-finite size (hand-built state) still refuses.
        (s @ ImageStagingState::Staging { .. }, ImageStagingEvent::Commit) => s,
        (
            s @ ImageStagingState::Staging { intrinsic, width_pt, height_pt, .. },
            ImageStagingEvent::CommitToNextPage { page },
        ) => match check_image_fit(intrinsic, width_pt, height_pt, page) {
            FitOutcome::Fits { .. } => ImageStagingState::Closed,
            FitOutcome::NotEnoughSpace { .. } => s,
        },
        (
            ImageStagingState::Staging {
                visual,
                caption,
                intrinsic,
                width_pt: prev_width,
                mut height_pt,
                lock_aspect,
                align,
                budget,
                ..
            },
            ImageStagingEvent::SetWidth(raw_w),
        ) => {
            // A non-finite width (a runaway slider value) keeps the previous size: `f32::clamp`
            // would pass NaN straight through into the staged geometry.
            let width_pt = if raw_w.is_finite() { raw_w.clamp(40.0, 1200.0) } else { prev_width };
            if lock_aspect {
                height_pt = (width_pt / intrinsic.aspect_ratio()).max(24.0).round();
            }
            let fit = check_image_fit(intrinsic, width_pt, height_pt, budget);
            ImageStagingState::Staging {
                visual,
                caption,
                intrinsic,
                width_pt,
                height_pt,
                lock_aspect,
                align,
                budget,
                fit,
            }
        }
        (
            ImageStagingState::Staging {
                visual,
                caption,
                intrinsic,
                mut width_pt,
                height_pt: prev_height,
                lock_aspect,
                align,
                budget,
                ..
            },
            ImageStagingEvent::SetHeight(raw_h),
        ) => {
            let height_pt = if raw_h.is_finite() { raw_h.clamp(24.0, 1200.0) } else { prev_height };
            if lock_aspect {
                width_pt = (height_pt * intrinsic.aspect_ratio()).max(40.0).round();
            }
            let fit = check_image_fit(intrinsic, width_pt, height_pt, budget);
            ImageStagingState::Staging {
                visual,
                caption,
                intrinsic,
                width_pt,
                height_pt,
                lock_aspect,
                align,
                budget,
                fit,
            }
        }
        (
            ImageStagingState::Staging {
                visual,
                caption,
                intrinsic,
                width_pt,
                height_pt,
                align,
                budget,
                fit,
                ..
            },
            ImageStagingEvent::SetLockAspect(lock_aspect),
        ) => ImageStagingState::Staging {
            visual,
            caption,
            intrinsic,
            width_pt,
            height_pt,
            lock_aspect,
            align,
            budget,
            fit,
        },
        (
            ImageStagingState::Staging {
                visual,
                caption,
                intrinsic,
                width_pt,
                height_pt,
                lock_aspect,
                budget,
                fit,
                ..
            },
            ImageStagingEvent::SetAlign(align),
        ) => ImageStagingState::Staging {
            visual,
            caption,
            intrinsic,
            width_pt,
            height_pt,
            lock_aspect,
            align,
            budget,
            fit,
        },
        (
            ImageStagingState::Staging {
                visual,
                caption,
                intrinsic,
                lock_aspect,
                align,
                budget,
                ..
            },
            ImageStagingEvent::ShrinkToFit,
        ) => {
            let (width_pt, height_pt) =
                intrinsic.scaled_to_fit(budget.available_width_pt, budget.remaining_height_pt);
            let fit = check_image_fit(intrinsic, width_pt, height_pt, budget);
            ImageStagingState::Staging {
                visual,
                caption,
                intrinsic,
                width_pt,
                height_pt,
                lock_aspect,
                align,
                budget,
                fit,
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn image_fit_cases() {
        let dims = ImageDimensions {
            width_px: 1000,
            height_px: 500,
        };
        let budget = SpaceBudget {
            available_width_pt: 468.0,
            remaining_height_pt: 300.0,
        };

        let cases = [
            (
                "fits comfortably",
                400.0,
                200.0,
                FitOutcome::Fits {
                    width_pt: 400.0,
                    height_pt: 200.0,
                },
            ),
            (
                "fits exact boundary",
                468.0,
                300.0,
                FitOutcome::Fits {
                    width_pt: 468.0,
                    height_pt: 300.0,
                },
            ),
            (
                "overflows width suggests aspect-preserved fit",
                600.0,
                300.0,
                FitOutcome::NotEnoughSpace {
                    overflow_width_pt: 132.0,
                    overflow_height_pt: 0.0,
                    suggested_width_pt: 468.0,
                    suggested_height_pt: 234.0,
                },
            ),
            (
                "overflows height suggests aspect-preserved fit",
                400.0,
                400.0,
                FitOutcome::NotEnoughSpace {
                    overflow_width_pt: 0.0,
                    overflow_height_pt: 100.0,
                    suggested_width_pt: 468.0,
                    suggested_height_pt: 234.0,
                },
            ),
        ];

        for (name, w, h, expected) in cases {
            assert_eq!(check_image_fit(dims, w, h, budget), expected, "case: {name}");
        }
    }

    #[test]
    fn image_staging_state_machine_transitions() {
        let budget = SpaceBudget {
            available_width_pt: 468.0,
            remaining_height_pt: 320.0,
        };

        // 1. Closed ignores resize/commit
        assert_eq!(
            transition_image_staging(ImageStagingState::Closed, ImageStagingEvent::ShrinkToFit),
            ImageStagingState::Closed
        );

        // 2. Opening 800x460 schematic detects overflow and blocks silent commit
        let opened = transition_image_staging(
            ImageStagingState::Closed,
            ImageStagingEvent::Open {
                visual: ImageVisualKind::CircuitSchematic,
                caption: "4-stage MUX register".to_string(),
                budget,
            },
        );
        assert!(matches!(
            opened,
            ImageStagingState::Staging {
                fit: FitOutcome::NotEnoughSpace { .. },
                ..
            }
        ));
        let blocked_commit =
            transition_image_staging(opened.clone(), ImageStagingEvent::Commit);
        assert_eq!(blocked_commit, opened);

        // 3. ShrinkToFit resolves fit -> Commit closes cleanly
        let fitted = transition_image_staging(opened, ImageStagingEvent::ShrinkToFit);
        assert!(matches!(
            fitted,
            ImageStagingState::Staging {
                fit: FitOutcome::Fits { .. },
                ..
            }
        ));
        let committed = transition_image_staging(fitted, ImageStagingEvent::Commit);
        assert_eq!(committed, ImageStagingState::Closed);
    }

    #[test]
    fn next_page_placement_needs_a_page_the_figure_fits() {
        let short = SpaceBudget { available_width_pt: 900.0, remaining_height_pt: 100.0 };
        let opened = transition_image_staging(
            ImageStagingState::Closed,
            ImageStagingEvent::Open { visual: ImageVisualKind::CircuitSchematic, caption: String::new(), budget: short },
        );
        for (page_height, closes) in [(720.0, true), (200.0, false)] {
            let page = SpaceBudget { available_width_pt: 900.0, remaining_height_pt: page_height };
            let next = transition_image_staging(opened.clone(), ImageStagingEvent::CommitToNextPage { page });
            assert_eq!(next == ImageStagingState::Closed, closes, "a {page_height}pt page");
        }
    }

    #[test]
    fn invalid_sizes_never_fit() {
        let dims = ImageDimensions { width_px: 1000, height_px: 500 };
        let budget = SpaceBudget { available_width_pt: 468.0, remaining_height_pt: 300.0 };
        let zero_budget = SpaceBudget { available_width_pt: 0.0, remaining_height_pt: 0.0 };
        // (name, desired w, desired h, budget fits?)
        let cases = [
            ("NaN width", f32::NAN, 100.0, budget, false),
            ("negative width", -10.0, 100.0, budget, false),
            ("zero size", 0.0, 0.0, budget, false),
            ("infinite height", 100.0, f32::INFINITY, budget, false),
            ("NaN budget", 100.0, 100.0, SpaceBudget { available_width_pt: f32::NAN, remaining_height_pt: 300.0 }, false),
            ("zero budget", 100.0, 100.0, zero_budget, false),
            ("valid size", 100.0, 100.0, budget, true),
        ];
        for (name, w, h, budget, fits) in cases {
            assert_eq!(matches!(check_image_fit(dims, w, h, budget), FitOutcome::Fits { .. }), fits, "case: {name}");
        }
        // A suggestion for a zero budget is 0x0 and re-checking it still refuses (never committable).
        let (sw, sh) = dims.scaled_to_fit(0.0, 0.0);
        assert_eq!((sw, sh), (0.0, 0.0));
        assert!(matches!(check_image_fit(dims, sw, sh, zero_budget), FitOutcome::NotEnoughSpace { .. }));
    }

    #[test]
    fn shrink_to_fit_always_reaches_fits() {
        let dims = ImageDimensions { width_px: 1000, height_px: 500 };
        // Fractional budget: rounding up suggested 468x234 into a 467.5pt column forever.
        let budget = SpaceBudget { available_width_pt: 467.5, remaining_height_pt: 1000.0 };
        let (sw, sh) = dims.scaled_to_fit(budget.available_width_pt, budget.remaining_height_pt);
        assert!(sw <= 467.5 && sh <= 1000.0, "suggested {sw}x{sh} within budget");
        assert!(matches!(check_image_fit(dims, sw, sh, budget), FitOutcome::Fits { .. }));

        let opened = transition_image_staging(
            ImageStagingState::Closed,
            ImageStagingEvent::Open { visual: ImageVisualKind::CircuitSchematic, caption: String::new(), budget },
        );
        // Non-finite slider values keep the staged size instead of poisoning it.
        let poisoned = transition_image_staging(opened.clone(), ImageStagingEvent::SetWidth(f32::NAN));
        assert_eq!(poisoned, opened);
        let fitted = transition_image_staging(opened, ImageStagingEvent::ShrinkToFit);
        assert_eq!(transition_image_staging(fitted, ImageStagingEvent::Commit), ImageStagingState::Closed);
    }

    #[test]
    fn zero_image_dimensions_rejected() {
        assert_eq!(
            ImageDimensions::new(0, 100),
            Err(CoreError::InvalidImageDimensions {
                width: 0,
                height: 100
            })
        );
    }
}
