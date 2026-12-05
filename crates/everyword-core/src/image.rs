//! Explicit, predictable image placement math.
//!
//! Images never silently wreck page layout ("two continents colliding"). Every placement checks
//! the target dimensions against the remaining [`SpaceBudget`] and returns a typed [`FitOutcome`]
//! so the UI can either place cleanly, loudly warn, or route the user to the Image Staging panel.

use serde::{Deserialize, Serialize};

use crate::CoreError;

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

    /// Aspect-ratio-preserving dimensions scaled to fit within `(max_width_pt, max_height_pt)`.
    pub fn scaled_to_fit(self, max_width_pt: f32, max_height_pt: f32) -> (f32, f32) {
        let w = self.width_px as f32;
        let h = self.height_px as f32;
        let scale = (max_width_pt / w).min(max_height_pt / h).clamp(0.0, 1.0);
        (w * scale, h * scale)
    }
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
    /// Image exceeds the remaining space; UI must warn loudly or open the Image Staging panel
    /// with the suggested aspect-ratio-preserving fit dimensions.
    NotEnoughSpace {
        overflow_width_pt: f32,
        overflow_height_pt: f32,
        suggested_width_pt: f32,
        suggested_height_pt: f32,
    },
}

/// Checks whether an image at `(desired_width_pt, desired_height_pt)` fits in `budget`.
pub fn check_image_fit(
    intrinsic: ImageDimensions,
    desired_width_pt: f32,
    desired_height_pt: f32,
    budget: SpaceBudget,
) -> FitOutcome {
    let overflow_w = (desired_width_pt - budget.available_width_pt).max(0.0);
    let overflow_h = (desired_height_pt - budget.remaining_height_pt).max(0.0);

    if overflow_w == 0.0 && overflow_h == 0.0 {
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
