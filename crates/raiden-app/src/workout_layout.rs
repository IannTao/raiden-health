//! Far-field workout HUD layout tokens and responsive sizing (#85).
//!
//! The live workout screen is watched from 2–3 m away, so its HUD uses a
//! discrete far-field type scale, larger hit targets and a much larger 3D
//! companion viewport than the earlier compact layout. Every size decision is
//! a plain function of the logical viewport and the companion size mode, so the
//! layout can be asserted without opening a window:
//!
//! ```text
//! Viewport(1280×720 / 1440×900 / 800×600) ──► layout_for ──► nodes
//! CompanionSize::Standard / Expanded      ──► layout_for ──► nodes
//! ```
//!
//! The values are logical UI pixels (the same unit as `Node::px`).

use bevy::prelude::Resource;

/// Logical viewport padding on every side of the workout frame
/// (`ui::frame_screen_root`).
pub const FRAME_PADDING: f32 = 24.0;
/// Maximum content width so 1080p/1440p screens use their space without
/// stretching the HUD across an ultrawide display.
pub const PAGE_MAX_WIDTH: f32 = 1680.0;
/// Vertical gap between the header, body row and fixed emergency bar.
pub const PAGE_GAP: f32 = 12.0;
/// Horizontal gap between the visual column and the HUD column.
pub const COLUMN_GAP: f32 = 18.0;
/// Share of the content width given to the visual column on normal widths.
pub const WIDE_LEFT_FRACTION: f32 = 0.56;
/// Wider share when the companion is explicitly enlarged.
pub const EXPANDED_LEFT_FRACTION: f32 = 0.60;
/// Compact share so the HUD keeps a readable counter in 800×600.
pub const NARROW_LEFT_FRACTION: f32 = 0.46;
/// Below this content width the layout uses the compact share.
pub const WIDE_LAYOUT_MIN_CONTENT_WIDTH: f32 = 1100.0;
/// Lower bound of the visual column.
pub const LEFT_MIN_WIDTH: f32 = 340.0;
/// Upper bound of the visual column.
pub const LEFT_MAX_WIDTH: f32 = 900.0;
/// Lower bound of the right HUD column.
pub const RIGHT_MIN_WIDTH: f32 = 300.0;
/// Right padding of the visual scroll column that hosts the scrollbar gutter.
pub const LEFT_COLUMN_RIGHT_PADDING: f32 = 10.0;
/// Border (2 px) plus padding (2 × 6 px) around the companion viewport.
pub const COMPANION_CARD_INSET: f32 = 14.0;
/// Card padding, header row, status line and gaps outside the 3D viewport.
pub const COMPANION_CARD_CHROME_HEIGHT: f32 = 96.0;
/// Vertical gap between the camera preview card and the companion card.
pub const LEFT_STACK_GAP: f32 = 12.0;
/// Camera preview height as a share of the viewport height (standard mode).
pub const PREVIEW_HEIGHT_RATIO: f32 = 0.16;
/// Camera preview height share when the companion is enlarged.
pub const EXPANDED_PREVIEW_HEIGHT_RATIO: f32 = 0.12;
/// Minimum camera preview height.
pub const PREVIEW_MIN_HEIGHT: f32 = 96.0;
/// Maximum camera preview height in standard mode.
pub const PREVIEW_MAX_HEIGHT: f32 = 200.0;
/// Maximum camera preview height in enlarged mode.
pub const EXPANDED_PREVIEW_MAX_HEIGHT: f32 = 140.0;
/// Minimum 3D companion viewport height in standard mode (was ~150 px before
/// #85).
pub const COMPANION_MIN_VIEWPORT_HEIGHT: f32 = 260.0;
/// Minimum 3D companion viewport height in enlarged mode.
pub const COMPANION_EXPANDED_MIN_VIEWPORT_HEIGHT: f32 = 520.0;
/// HUD panel padding on each side.
pub const HUD_PANEL_PADDING: f32 = 22.0;
/// HUD panel border width.
pub const HUD_PANEL_BORDER: f32 = 1.0;
/// Header height allowance used when estimating the companion viewport size.
pub const HEADER_ALLOWANCE: f32 = 100.0;
/// Emergency bar height allowance used when estimating the companion viewport.
pub const EMERGENCY_BAR_ALLOWANCE: f32 = 66.0;
/// Character width of `"10 / 10"` in em, used to pick the hero counter token.
pub const REP_LABEL_EM: f32 = 4.0;

/// Discrete far-field rep-counter sizes, largest first (logical px).
///
/// The old HUD used 72 px. The largest tokens are chosen on common desktop
/// viewports; the smaller tokens keep the same counter inside 800×600 windows.
pub const HUD_REP_TOKENS: [f32; 5] = [104.0, 96.0, 84.0, 76.0, 64.0];

/// Live-cue banner text size (was 30 px).
pub const HUD_CUE_MIN_HEIGHT: f32 = 96.0;

/// Far-field HUD type scale, logical px. Every token is larger than the
/// pre-#85 value noted beside it.
pub const HUD_CUE_FONT: f32 = 36.0; // was 30
pub const HUD_STATUS_FONT: f32 = 32.0; // was 26
pub const HUD_GROUP_FONT: f32 = 30.0; // was 24
pub const HUD_CAPTION_FONT: f32 = 24.0; // was 20
pub const HUD_TITLE_FONT: f32 = 40.0; // was 34
pub const HUD_HEADER_LABEL_FONT: f32 = 18.0; // was 15
pub const HUD_BADGE_FONT: f32 = 16.0; // was 13
pub const HUD_GUIDANCE_FONT: f32 = 22.0; // was 16
pub const HUD_RULE_FONT: f32 = 16.0; // was 13
pub const HUD_HINT_FONT: f32 = 16.0; // was 13
pub const HUD_METRIC_FONT: f32 = 14.0; // was 12
pub const HUD_FAULT_TITLE_FONT: f32 = 22.0; // was 16
pub const HUD_FAULT_GUIDANCE_FONT: f32 = 18.0; // was 13
pub const HUD_FAULT_BUTTON_FONT: f32 = 18.0; // was 15
pub const HUD_FAULT_BUTTON_HEIGHT: f32 = 58.0; // was 52
pub const HUD_PROGRESS_HEIGHT: f32 = 26.0; // was 22
pub const HUD_GROUP_PROGRESS_HEIGHT: f32 = 16.0; // was 14
pub const HUD_DEMO_PARAGRAPH_FONT: f32 = 18.0; // was 14
pub const HUD_DEMO_REP_FONT: f32 = 26.0; // was 22
pub const HUD_DEMO_FINISH_FONT: f32 = 22.0; // was 20
pub const HUD_DEMO_BEAT_FONT: f32 = 19.0; // was 15
pub const HUD_PAUSE_TITLE_FONT: f32 = 44.0; // was 32
pub const HUD_PAUSE_BODY_FONT: f32 = 19.0; // was 15

/// Key button scale. The old buttons were 52 px high with 16–17 px labels.
pub const HUD_BUTTON_FONT: f32 = 22.0;
pub const HUD_PRIMARY_BUTTON_FONT: f32 = 26.0;
pub const HUD_BUTTON_HEIGHT: f32 = 62.0;
pub const HUD_PRIMARY_BUTTON_HEIGHT: f32 = 68.0;
pub const HUD_EMERGENCY_BUTTON_HEIGHT: f32 = 66.0;
pub const HUD_EMERGENCY_BUTTON_WIDTH: f32 = 176.0;
pub const HUD_MUTE_FONT: f32 = 20.0; // was 14
pub const HUD_MUTE_WIDTH: f32 = 148.0; // was 112
pub const HUD_MUTE_HEIGHT: f32 = 62.0; // was 52

/// Companion card controls and copy scale.
pub const COMPANION_TITLE_FONT: f32 = 19.0; // was 18
pub const COMPANION_CONTROL_FONT: f32 = 16.0; // was 14
pub const COMPANION_CONTROL_WIDTH: f32 = 96.0;
pub const COMPANION_CONTROL_HEIGHT: f32 = 46.0; // was 52 compact card row
pub const COMPANION_PLACEHOLDER_FONT: f32 = 24.0; // was 17
pub const COMPANION_STATUS_FONT: f32 = 18.0; // was 13
pub const COMPANION_NOTICE_FONT: f32 = 16.0; // was 13

/// Rest / transition countdown scale (was 64 px countdown, 30 px title).
pub const REST_COUNTDOWN_FONT: f32 = 96.0;
pub const REST_TITLE_FONT: f32 = 38.0;
pub const REST_SECTION_FONT: f32 = 20.0;
pub const REST_BODY_FONT: f32 = 18.0;
pub const REST_SUMMARY_FONT: f32 = 24.0;
pub const REST_FOOTNOTE_FONT: f32 = 16.0;
pub const REST_STEPPER_SIZE: f32 = 54.0;
pub const REST_STEPPER_FONT: f32 = 28.0;

/// Companion viewport size mode toggled from the companion card.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum CompanionSize {
    /// Default, already much larger than the pre-#85 window.
    #[default]
    Standard,
    /// Extra-large companion viewport for following the demonstration closely.
    Expanded,
}

impl CompanionSize {
    /// Flips between standard and enlarged.
    pub const fn toggled(self) -> Self {
        match self {
            Self::Standard => Self::Expanded,
            Self::Expanded => Self::Standard,
        }
    }
}

/// Bevy resource holding the ephemeral companion size choice for the current
/// app run (not persisted, matching the ephemeral companion visibility toggle).
#[derive(Resource, Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct CompanionSizeMode(pub CompanionSize);

/// Resolved workout layout for one logical viewport and companion mode.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct WorkoutLayout {
    /// Width available inside the frame padding, capped by `PAGE_MAX_WIDTH`.
    pub content_width: f32,
    /// Width of the visual column (camera preview + companion card).
    pub left_column_width: f32,
    /// Width of the right HUD column.
    pub right_column_width: f32,
    /// Inner text width of the HUD panel after padding and border.
    pub right_inner_width: f32,
    /// Camera preview card height.
    pub preview_height: f32,
    /// Minimum height of the companion card (viewport minimum + card chrome).
    pub companion_card_min_height: f32,
    /// Viewport width inside the companion card.
    pub companion_viewport_width: f32,
    /// Expected viewport height: fills the visual column when there is room,
    /// otherwise the minimum height of the selected companion mode.
    pub companion_viewport_height: f32,
    /// Rep counter font size chosen for the HUD column width.
    pub rep_font: f32,
    /// Whether the compact column share is active.
    pub narrow: bool,
    /// Whether the companion is enlarged.
    pub expanded: bool,
}

impl WorkoutLayout {
    /// Bounding box of the 3D companion viewport in logical pixels.
    pub fn companion_viewport_size(&self) -> (f32, f32) {
        (
            self.companion_viewport_width,
            self.companion_viewport_height,
        )
    }
}

/// Minimum companion viewport height for a companion mode.
pub const fn companion_min_viewport_height(companion: CompanionSize) -> f32 {
    match companion {
        CompanionSize::Standard => COMPANION_MIN_VIEWPORT_HEIGHT,
        CompanionSize::Expanded => COMPANION_EXPANDED_MIN_VIEWPORT_HEIGHT,
    }
}

/// Minimum total height of the companion card (viewport minimum + chrome).
pub const fn companion_card_min_height(companion: CompanionSize) -> f32 {
    companion_min_viewport_height(companion) + COMPANION_CARD_CHROME_HEIGHT
}

/// Picks the largest rep-counter token that fits inside `inner_width`.
pub fn rep_font_for_panel_width(inner_width: f32) -> f32 {
    let inner_width = if inner_width.is_finite() {
        inner_width.max(0.0)
    } else {
        0.0
    };
    for token in HUD_REP_TOKENS {
        if token * REP_LABEL_EM <= inner_width {
            return token;
        }
    }
    *HUD_REP_TOKENS
        .last()
        .expect("rep counter token list is never empty")
}

/// Camera preview height for a viewport height and companion mode.
pub fn preview_height_for(viewport_height: f32, companion: CompanionSize) -> f32 {
    let viewport_height = if viewport_height.is_finite() {
        viewport_height.max(0.0)
    } else {
        0.0
    };
    let (ratio, max) = match companion {
        CompanionSize::Standard => (PREVIEW_HEIGHT_RATIO, PREVIEW_MAX_HEIGHT),
        CompanionSize::Expanded => (EXPANDED_PREVIEW_HEIGHT_RATIO, EXPANDED_PREVIEW_MAX_HEIGHT),
    };
    (viewport_height * ratio).clamp(PREVIEW_MIN_HEIGHT.min(max), max)
}

/// Resolves the workout layout for a logical viewport size.
pub fn layout_for(
    viewport_width: f32,
    viewport_height: f32,
    companion: CompanionSize,
) -> WorkoutLayout {
    let viewport_width = sanitize(viewport_width).max(320.0);
    let viewport_height = sanitize(viewport_height).max(320.0);
    let expanded = companion == CompanionSize::Expanded;
    let content_width = (viewport_width - FRAME_PADDING * 2.0).clamp(300.0, PAGE_MAX_WIDTH);
    let narrow = content_width < WIDE_LAYOUT_MIN_CONTENT_WIDTH;
    let fraction = if narrow {
        NARROW_LEFT_FRACTION
    } else if expanded {
        EXPANDED_LEFT_FRACTION
    } else {
        WIDE_LEFT_FRACTION
    };
    let max_left = (content_width - COLUMN_GAP - RIGHT_MIN_WIDTH).max(LEFT_MIN_WIDTH);
    let left_column_width = (content_width * fraction)
        .clamp(LEFT_MIN_WIDTH, LEFT_MAX_WIDTH)
        .min(max_left);
    let right_column_width = (content_width - left_column_width - COLUMN_GAP).max(0.0);
    let right_inner_width =
        (right_column_width - 2.0 * HUD_PANEL_BORDER - 2.0 * HUD_PANEL_PADDING).max(0.0);
    let rep_font = rep_font_for_panel_width(right_inner_width);
    let preview_height = preview_height_for(viewport_height, companion);
    let companion_card_min_height = companion_card_min_height(companion);
    let companion_viewport_width =
        (left_column_width - LEFT_COLUMN_RIGHT_PADDING - COMPANION_CARD_INSET).max(0.0);

    let body_height = (viewport_height
        - FRAME_PADDING * 2.0
        - HEADER_ALLOWANCE
        - EMERGENCY_BAR_ALLOWANCE
        - PAGE_GAP * 2.0)
        .max(0.0);
    let available_card_height = body_height - preview_height - LEFT_STACK_GAP;
    let card_height = available_card_height.max(companion_card_min_height);
    let companion_viewport_height =
        (card_height - COMPANION_CARD_CHROME_HEIGHT).max(companion_min_viewport_height(companion));

    WorkoutLayout {
        content_width,
        left_column_width,
        right_column_width,
        right_inner_width,
        preview_height,
        companion_card_min_height,
        companion_viewport_width,
        companion_viewport_height,
        rep_font,
        narrow,
        expanded,
    }
}

fn sanitize(value: f32) -> f32 {
    if value.is_finite() { value } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;

    const PRE_85_REP_FONT: f32 = 72.0;
    const PRE_85_CUE_FONT: f32 = 30.0;
    const PRE_85_OLD_COMPANION_WIDTH: f32 = 364.0;
    const PRE_85_OLD_COMPANION_MIN_HEIGHT: f32 = 150.0;

    fn wide_viewports() -> [(f32, f32); 7] {
        [
            (1180.0, 820.0),
            (1280.0, 720.0),
            (1280.0, 800.0),
            (1440.0, 900.0),
            (1536.0, 864.0),
            (1706.0, 960.0),
            (1920.0, 1080.0),
        ]
    }

    #[test]
    #[allow(
        clippy::assertions_on_constants,
        reason = "the test pins the discrete far-field type tokens against pre-#85 baselines"
    )]
    fn the_far_field_type_scale_is_clearly_larger_than_the_previous_hud() {
        assert!(HUD_REP_TOKENS.windows(2).all(|w| w[0] > w[1]));
        assert_eq!(HUD_REP_TOKENS[0], 104.0);
        assert!(HUD_REP_TOKENS[0] >= PRE_85_REP_FONT * 1.4);
        assert!(HUD_CUE_FONT >= PRE_85_CUE_FONT * 1.2);
        assert!(HUD_STATUS_FONT >= 26.0 * 1.15);
        assert!(HUD_GROUP_FONT >= 24.0 * 1.15);
        assert!(HUD_CAPTION_FONT >= 20.0 * 1.15);
        assert!(HUD_TITLE_FONT >= 34.0 * 1.15);
        assert!(HUD_HEADER_LABEL_FONT >= 15.0 * 1.15);
        assert!(HUD_BADGE_FONT >= 13.0 * 1.15);
        assert!(HUD_GUIDANCE_FONT >= 16.0 * 1.3);
        assert!(HUD_BUTTON_FONT >= 17.0 * 1.25);
        assert!(HUD_BUTTON_HEIGHT >= 52.0 * 1.15);
        assert!(HUD_PRIMARY_BUTTON_HEIGHT > HUD_BUTTON_HEIGHT);
        assert!(HUD_EMERGENCY_BUTTON_HEIGHT > HUD_BUTTON_HEIGHT);
        assert!(HUD_MUTE_FONT >= 14.0 * 1.3);
        assert!(HUD_MUTE_WIDTH > 112.0 && HUD_MUTE_HEIGHT > 52.0);
        assert!(REST_COUNTDOWN_FONT >= 64.0 * 1.4);
        assert!(REST_TITLE_FONT >= 30.0 * 1.2);
        assert!(COMPANION_CONTROL_HEIGHT >= 42.0);
    }

    #[test]
    fn common_desktop_viewports_use_the_hero_counter_without_column_overlap() {
        for (width, height) in wide_viewports() {
            let layout = layout_for(width, height, CompanionSize::Standard);
            assert!(!layout.narrow, "{width}x{height} should use the wide share");
            assert!(
                layout.rep_font >= 96.0,
                "{width}x{height} picked {} px",
                layout.rep_font
            );
            assert!(layout.rep_font * REP_LABEL_EM <= layout.right_inner_width);
            assert!(layout.right_column_width >= RIGHT_MIN_WIDTH);
            assert!(layout.preview_height >= PREVIEW_MIN_HEIGHT);
            assert!(layout.preview_height <= PREVIEW_MAX_HEIGHT);
            assert!(
                layout.companion_card_min_height
                    >= companion_card_min_height(CompanionSize::Standard)
            );
            assert!(layout.companion_viewport_size().1 >= COMPANION_MIN_VIEWPORT_HEIGHT);
            assert!(layout.companion_viewport_size().0 >= 580.0);
            let expected_right = layout.content_width - layout.left_column_width - COLUMN_GAP;
            assert!(
                (layout.right_column_width - expected_right).abs() < 0.01,
                "{width}x{height}: columns must sit side by side with no overlap"
            );
            assert!(layout.preview_height + LEFT_STACK_GAP < height);
        }
    }

    #[test]
    fn a_small_800x600_window_keeps_both_columns_disjoint_and_readable() {
        let layout = layout_for(800.0, 600.0, CompanionSize::Standard);
        assert!(layout.narrow);
        assert!((layout.content_width - (800.0 - FRAME_PADDING * 2.0)).abs() < 0.01);
        assert!(layout.left_column_width >= LEFT_MIN_WIDTH);
        assert!(layout.right_column_width >= RIGHT_MIN_WIDTH);
        assert!(
            (layout.left_column_width + COLUMN_GAP + layout.right_column_width
                - layout.content_width)
                .abs()
                < 0.01,
            "left and right columns must fill the content width without overlap"
        );
        assert!(
            layout.rep_font >= 76.0,
            "compact counter {}",
            layout.rep_font
        );
        assert!(layout.rep_font * REP_LABEL_EM <= layout.right_inner_width);
        assert!(layout.preview_height >= PREVIEW_MIN_HEIGHT);
        assert!(layout.preview_height <= 120.0);
        assert!(layout.companion_viewport_width >= 300.0);
        assert!(layout.companion_viewport_height >= COMPANION_MIN_VIEWPORT_HEIGHT);
        // Vertical scrolling is expected in a short window; the card keeps its
        // minimum height instead of collapsing or clipping the 3D viewport.
        assert!(
            layout.companion_card_min_height
                >= COMPANION_MIN_VIEWPORT_HEIGHT + COMPANION_CARD_CHROME_HEIGHT
        );
    }

    #[test]
    fn the_default_companion_viewport_is_dramatically_larger_and_expands_on_toggle() {
        assert_eq!(CompanionSize::default(), CompanionSize::Standard);
        assert_eq!(CompanionSize::Standard.toggled(), CompanionSize::Expanded);
        assert_eq!(CompanionSize::Expanded.toggled(), CompanionSize::Standard);

        let standard = layout_for(1280.0, 720.0, CompanionSize::Standard);
        let expanded = layout_for(1280.0, 720.0, CompanionSize::Expanded);
        let (old_area, new_area) = (
            PRE_85_OLD_COMPANION_WIDTH * PRE_85_OLD_COMPANION_MIN_HEIGHT,
            standard.companion_viewport_width * standard.companion_viewport_height,
        );
        assert!(
            new_area >= old_area * 2.5,
            "default companion area {new_area} should dwarf the old {old_area}"
        );
        assert!(standard.companion_viewport_width >= 600.0);
        assert!(standard.companion_viewport_height >= COMPANION_MIN_VIEWPORT_HEIGHT);

        assert!(expanded.expanded);
        assert!(expanded.companion_viewport_height >= COMPANION_EXPANDED_MIN_VIEWPORT_HEIGHT);
        assert!(expanded.companion_card_min_height > standard.companion_card_min_height);
        assert!(expanded.companion_viewport_width > standard.companion_viewport_width);
        assert!(expanded.left_column_width > standard.left_column_width);
        assert!(expanded.preview_height <= standard.preview_height);
        assert!(expanded.rep_font >= 96.0);
    }

    #[test]
    fn rep_counter_tokens_stay_monotonic_across_viewport_widths() {
        let mut previous = 0.0_f32;
        for width in (800..=2400).step_by(25) {
            let layout = layout_for(width as f32, 900.0, CompanionSize::Standard);
            assert!(layout.rep_font.is_finite() && layout.rep_font >= 64.0);
            assert!(
                layout.rep_font >= previous,
                "width {width} shrank the font back"
            );
            assert!(layout.rep_font * REP_LABEL_EM <= layout.right_inner_width);
            assert!(
                layout.left_column_width + COLUMN_GAP + layout.right_column_width
                    <= layout.content_width + 0.01
            );
            previous = layout.rep_font;
        }
    }

    #[test]
    fn the_wide_compact_boundary_never_drops_below_the_predictable_tokens() {
        for content in [
            WIDE_LAYOUT_MIN_CONTENT_WIDTH - 2.0,
            WIDE_LAYOUT_MIN_CONTENT_WIDTH,
            WIDE_LAYOUT_MIN_CONTENT_WIDTH + 2.0,
        ] {
            let layout = layout_for(
                content + FRAME_PADDING * 2.0,
                900.0,
                CompanionSize::Standard,
            );
            assert!(layout.rep_font >= 96.0);
            assert!(layout.rep_font * REP_LABEL_EM <= layout.right_inner_width);
        }
        // Out-of-range inputs are sanitized instead of producing NaN geometry.
        for (width, height) in [(0.0, 0.0), (-10.0, f32::NAN), (f32::INFINITY, 600.0)] {
            let layout = layout_for(width, height, CompanionSize::Standard);
            assert!(layout.left_column_width.is_finite());
            assert!(layout.right_column_width.is_finite());
            assert!(layout.right_column_width >= 0.0);
            assert!(layout.companion_viewport_width.is_finite());
            assert!(layout.preview_height.is_finite());
        }
    }

    #[test]
    fn preview_and_companion_heights_scale_with_the_window() {
        let small = layout_for(800.0, 600.0, CompanionSize::Standard);
        let large = layout_for(1920.0, 1080.0, CompanionSize::Standard);
        assert!(large.preview_height >= small.preview_height);
        assert!(large.companion_viewport_height > small.companion_viewport_height);
        assert!(large.companion_viewport_width > small.companion_viewport_width);
        // Camera preview never starves the companion in enlarged mode.
        let expanded = layout_for(1920.0, 1080.0, CompanionSize::Expanded);
        assert!(
            expanded.companion_viewport_height >= COMPANION_EXPANDED_MIN_VIEWPORT_HEIGHT,
            "expanded companion should stay large even on 1080p"
        );
    }
}
