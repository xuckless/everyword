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
        // Floored independently, an extreme aspect (10000x1 in a 10pt box) would suggest a
        // zero side no fit check can ever accept; keep each side at 1pt when its budget
        // has room for a whole point.
        let side = |v: f32, budget: f32| if budget >= 1.0 { v.floor().max(1.0) } else { v.floor() };
        (side(w * scale, budget_w), side(h * scale, budget_h))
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
    /// A real imported image file: the bytes live on the `ImageBlock`, not a built-in drawing.
    External,
}

/// Visible rectangle of an image as fractions of the source frame (`0.`–`1.`); the full frame
/// by default. Sanitised by [`ImageCrop::clamped`] so a hand-edited file can never crop to
/// nothing or outside the picture.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct ImageCrop {
    pub left: f32,
    pub top: f32,
    pub width: f32,
    pub height: f32,
}

impl Default for ImageCrop {
    fn default() -> Self {
        Self { left: 0.0, top: 0.0, width: 1.0, height: 1.0 }
    }
}

impl ImageCrop {
    /// The smallest visible fraction on a side: a crop can zoom, never vanish.
    pub const MIN_FRACTION: f32 = 0.02;

    pub fn is_full(self) -> bool {
        self.clamped() == Self::default()
    }

    /// Every component finite and inside the frame, the rect at least [`Self::MIN_FRACTION`]
    /// on each side and wholly within the source. The one sanitiser every crop goes through.
    pub fn clamped(self) -> Self {
        let side = |v: f32, fallback: f32| if v.is_finite() { v } else { fallback };
        let width = side(self.width, 1.0).clamp(Self::MIN_FRACTION, 1.0);
        let height = side(self.height, 1.0).clamp(Self::MIN_FRACTION, 1.0);
        let left = side(self.left, 0.0).clamp(0.0, 1.0 - width);
        let top = side(self.top, 0.0).clamp(0.0, 1.0 - height);
        Self { left, top, width, height }
    }

    /// Pixel dimensions of the visible rect (floored, at least 1×1).
    pub fn cropped_dimensions(self, intrinsic: ImageDimensions) -> ImageDimensions {
        let c = self.clamped();
        ImageDimensions {
            width_px: ((intrinsic.width_px as f32 * c.width) as u32).max(1),
            height_px: ((intrinsic.height_px as f32 * c.height) as u32).max(1),
        }
    }
}

/// Sniffs a real image file's format and pixel dimensions from its header bytes (PNG, JPEG,
/// GIF, BMP, WebP), returning `None` for anything else. Pure header math: no decoding, so a
/// corrupt body still stages (and fails loudly when drawn/exported), never lies about size.
pub fn sniff_image(bytes: &[u8]) -> Option<(ImageDimensions, &'static str)> {
    let le16 = |at: usize| -> Option<u16> { Some(u16::from_le_bytes(bytes.get(at..at + 2)?.try_into().ok()?)) };
    let be16 = |at: usize| -> Option<u16> { Some(u16::from_be_bytes(bytes.get(at..at + 2)?.try_into().ok()?)) };
    let le32 = |at: usize| -> Option<u32> { Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?)) };
    let be32 = |at: usize| -> Option<u32> { Some(u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?)) };
    let dims = |w: u32, h: u32, format: &'static str| {
        (w > 0 && h > 0).then_some((ImageDimensions { width_px: w, height_px: h }, format))
    };
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        // IHDR is the first chunk: length(4) type(4) width(4 BE) height(4 BE).
        return dims(be32(16)?, be32(20)?, "png");
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return dims(u32::from(le16(6)?), u32::from(le16(8)?), "gif");
    }
    if bytes.starts_with(b"BM") {
        // The 12-byte OS/2 core header carries u16 width/height at 18/20; the 40-byte
        // header carries i32s at 18/22 (negative height = top-down).
        return if le32(14) == Some(12) {
            dims(u32::from(le16(18)?), u32::from(le16(20)?), "bmp")
        } else {
            dims(le32(18)?, (le32(22)? as i32).unsigned_abs(), "bmp")
        };
    }
    if bytes.starts_with(b"\xff\xd8") {
        // Walk JPEG markers to a start-of-frame: FF Cn (except C4/C8/CC) carries H then W.
        let mut i = 2usize;
        while i + 9 < bytes.len() {
            if bytes[i] != 0xFF {
                i += 1;
                continue;
            }
            // 0xFF fill bytes may pad before a marker; skip them (and a stuffed 0x00).
            if matches!(bytes[i + 1], 0xFF | 0x00) {
                i += 1;
                continue;
            }
            let marker = bytes[i + 1];
            if matches!(marker, 0xC0..=0xCF) && !matches!(marker, 0xC4 | 0xC8 | 0xCC) {
                return dims(u32::from(be16(i + 7)?), u32::from(be16(i + 5)?), "jpeg");
            }
            if marker == 0xDA {
                break; // start of scan: no frame header follows
            }
            // Standalone markers (RSTn, TEM) carry no length field.
            if matches!(marker, 0xD0..=0xD9 | 0x01) {
                i += 2;
                continue;
            }
            let seg_len = usize::from(be16(i + 2)?);
            i += 2 + seg_len.max(2);
        }
        return None;
    }
    if bytes.len() >= 21 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return match &bytes[12..16] {
            b"VP8 " => dims(le16(26)? as u32 & 0x3FFF, le16(28)? as u32 & 0x3FFF, "webp"),
            // VP8L packs (width-1, height-1) as two 14-bit fields of one little-endian u32.
            b"VP8L" => {
                let packed = le32(21)?;
                dims((packed & 0x3FFF) + 1, ((packed >> 14) & 0x3FFF) + 1, "webp")
            }
            // VP8X stores (canvas-1) in 24 bits per side.
            b"VP8X" => dims((le32(24)? & 0x00FF_FFFF) + 1, (le32(27)? & 0x00FF_FFFF) + 1, "webp"),
            _ => None,
        };
    }
    None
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
        /// Visible fraction of the source; fit math and locked aspect use the cropped size.
        crop: ImageCrop,
        /// Real imported image bytes for `ImageVisualKind::External`, empty for built-in figures.
        asset_bytes: Vec<u8>,
        asset_format: String,
        /// The imported file's name, kept as the placed block's asset id (built-in figures empty).
        asset_id: String,
    },
}

#[derive(Debug, Clone, PartialEq)]
pub enum ImageStagingEvent {
    Open {
        visual: ImageVisualKind,
        caption: String,
        budget: SpaceBudget,
    },
    /// Stages a real imported image file (its sniffed dimensions and bytes ride along).
    OpenExternal {
        caption: String,
        intrinsic: ImageDimensions,
        budget: SpaceBudget,
        asset_bytes: Vec<u8>,
        asset_format: String,
        /// The file's name, used as the placed block's asset id.
        asset_id: String,
    },
    SetWidth(f32),
    SetHeight(f32),
    SetLockAspect(bool),
    SetAlign(TextAlign),
    SetCrop(ImageCrop),
    ShrinkToFit,
    Cancel,
    Commit,
    /// Places a figure too tall for the space left on its page at the top of the next one: closes only
    /// when the staged size fits `page`, an empty page's body.
    CommitToNextPage { page: SpaceBudget },
}

/// Pure transition table for [`ImageStagingState`]. Every transition is handled here; add a variant
/// or arm rather than scattering flags across UI views. Field updates mutate the one staging
/// value in place, so a new field can never be dropped by a reconstruction arm.
pub fn transition_image_staging(
    state: ImageStagingState,
    event: ImageStagingEvent,
) -> ImageStagingState {
    // Every field update recomputes `fit` against the cropped size: cropping zoom changes the
    // aspect the budget sees, and an uncropped check would happily commit an overflow.
    fn refit(
        intrinsic: ImageDimensions,
        crop: ImageCrop,
        width_pt: f32,
        height_pt: f32,
        budget: SpaceBudget,
    ) -> FitOutcome {
        check_image_fit(crop.cropped_dimensions(intrinsic), width_pt, height_pt, budget)
    }
    match (state, event) {
        (_, ImageStagingEvent::Open { visual, caption, budget }) => {
            let intrinsic = ImageVisualKind::ALL
                .iter()
                .find(|(k, _, _)| *k == visual)
                .map(|(_, _, dims)| *dims)
                .unwrap_or(ImageDimensions { width_px: 420, height_px: 200 });
            let width_pt = intrinsic.width_px as f32;
            let height_pt = intrinsic.height_px as f32;
            let fit = check_image_fit(intrinsic, width_pt, height_pt, budget);
            ImageStagingState::Staging {
                visual, caption, intrinsic, width_pt, height_pt,
                lock_aspect: true, align: TextAlign::Left, budget, fit,
                crop: ImageCrop::default(), asset_bytes: Vec::new(), asset_format: String::new(),
                asset_id: String::new(),
            }
        }
        (_, ImageStagingEvent::OpenExternal { caption, intrinsic, budget, asset_bytes, asset_format, asset_id }) => {
            let width_pt = intrinsic.width_px as f32;
            let height_pt = intrinsic.height_px as f32;
            let fit = check_image_fit(intrinsic, width_pt, height_pt, budget);
            ImageStagingState::Staging {
                visual: ImageVisualKind::External, caption, intrinsic, width_pt, height_pt,
                lock_aspect: true, align: TextAlign::Left, budget, fit,
                crop: ImageCrop::default(), asset_bytes, asset_format, asset_id,
            }
        }
        (ImageStagingState::Closed, _) => ImageStagingState::Closed,
        (_, ImageStagingEvent::Cancel) => ImageStagingState::Closed,
        (
            ImageStagingState::Staging { fit: FitOutcome::Fits { .. }, width_pt, height_pt, .. },
            ImageStagingEvent::Commit,
        ) if width_pt.is_finite() && height_pt.is_finite() && width_pt > 0.0 && height_pt > 0.0 => {
            ImageStagingState::Closed
        }
        // Refuses silent overflow (and a hand-built `Fits` for a non-positive size): committing
        // an oversized image keeps Staging open so the warning stays visible.
        (s @ ImageStagingState::Staging { .. }, ImageStagingEvent::Commit) => s,
        (
            s @ ImageStagingState::Staging { intrinsic, crop, width_pt, height_pt, .. },
            ImageStagingEvent::CommitToNextPage { page },
        ) => match refit(intrinsic, crop, width_pt, height_pt, page) {
            FitOutcome::Fits { .. } => ImageStagingState::Closed,
            FitOutcome::NotEnoughSpace { .. } => s,
        },
        (mut s @ ImageStagingState::Staging { .. }, event) => {
            let ImageStagingState::Staging {
                intrinsic, crop, width_pt, height_pt, lock_aspect, align, budget, fit, ..
            } = &mut s else { return s };
            let dims = crop.cropped_dimensions(*intrinsic);
            match event {
                ImageStagingEvent::SetWidth(raw_w) => {
                    // A non-finite width (a runaway slider value) keeps the previous size:
                    // `f32::clamp` would pass NaN straight through into the staged geometry.
                    if raw_w.is_finite() {
                        *width_pt = raw_w.clamp(40.0, 1200.0);
                    }
                    if *lock_aspect {
                        *height_pt = (*width_pt / dims.aspect_ratio()).max(24.0).round();
                    }
                }
                ImageStagingEvent::SetHeight(raw_h) => {
                    if raw_h.is_finite() {
                        *height_pt = raw_h.clamp(24.0, 1200.0);
                    }
                    if *lock_aspect {
                        *width_pt = (*height_pt * dims.aspect_ratio()).max(40.0).round();
                    }
                }
                ImageStagingEvent::SetCrop(new_crop) => {
                    *crop = new_crop.clamped();
                    let dims = crop.cropped_dimensions(*intrinsic);
                    if *lock_aspect {
                        *height_pt = (*width_pt / dims.aspect_ratio()).max(24.0).round();
                    }
                }
                ImageStagingEvent::ShrinkToFit => {
                    let (w, h) = dims.scaled_to_fit(budget.available_width_pt, budget.remaining_height_pt);
                    *width_pt = w;
                    *height_pt = h;
                }
                ImageStagingEvent::SetLockAspect(on) => *lock_aspect = on,
                ImageStagingEvent::SetAlign(a) => *align = a,
                _ => {}
            }
            *fit = refit(*intrinsic, *crop, *width_pt, *height_pt, *budget);
            s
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
    fn webp_and_extreme_aspect_dimensions() {
        // VP8L: (100-1) | (2000-1)<<14 packed at bytes 21..25, signature byte at 20.
        let mut vp8l = vec![0u8; 32];
        vp8l[0..4].copy_from_slice(b"RIFF");
        vp8l[8..12].copy_from_slice(b"WEBP");
        vp8l[12..16].copy_from_slice(b"VP8L");
        vp8l[20] = 0x2F;
        vp8l[21..25].copy_from_slice(&(99u32 | (1999u32 << 14)).to_le_bytes());
        assert_eq!(sniff_image(&vp8l), Some((ImageDimensions { width_px: 100, height_px: 2000 }, "webp")));
        // VP8X: canvas minus one in 24 bits per side (640x480, and the 1x1 edge).
        let mut vp8x = vec![0u8; 32];
        vp8x[0..4].copy_from_slice(b"RIFF");
        vp8x[8..12].copy_from_slice(b"WEBP");
        vp8x[12..16].copy_from_slice(b"VP8X");
        vp8x[24] = 0x7F; vp8x[25] = 0x02; vp8x[27] = 0xDF; vp8x[28] = 0x01; // 639, 479
        assert_eq!(sniff_image(&vp8x), Some((ImageDimensions { width_px: 640, height_px: 480 }, "webp")));
        let mut tiny = vp8x.clone();
        tiny[24] = 0; tiny[25] = 0; tiny[27] = 0; tiny[28] = 0;
        assert_eq!(sniff_image(&tiny), Some((ImageDimensions { width_px: 1, height_px: 1 }, "webp")));

        // BMP with the 12-byte OS/2 core header: width/height are u16 at 18/20, not the
        // u32 pair the 40-byte header carries — read as u32 they invent a huge picture.
        let mut core = vec![0u8; 26];
        core[0..2].copy_from_slice(b"BM");
        core[14..18].copy_from_slice(&12u32.to_le_bytes());
        core[18..20].copy_from_slice(&2u16.to_le_bytes());
        core[20..22].copy_from_slice(&3u16.to_le_bytes());
        assert_eq!(sniff_image(&core), Some((ImageDimensions { width_px: 2, height_px: 3 }, "bmp")));

        // Extreme aspect: the suggestion never has a zero side its budget could hold.
        let banner = ImageDimensions { width_px: 10000, height_px: 1 };
        assert_eq!(banner.scaled_to_fit(10.0, 10.0), (10.0, 1.0));
        let tower = ImageDimensions { width_px: 1, height_px: 10000 };
        assert_eq!(tower.scaled_to_fit(10.0, 10.0), (1.0, 10.0));
        assert_eq!(banner.scaled_to_fit(0.5, 10.0), (0.0, 1.0), "a side clamps only when its own budget holds a point");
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
