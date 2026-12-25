use bevy::picking::Pickable;
use bevy::picking::hover::Hovered;
use bevy::prelude::*;
use bevy::ui::{InteractionDisabled, Pressed, ScrollPosition};
use bevy::ui_widgets::Button;

use crate::scroll;
use crate::{font, theme};

/// Visual palette for one button. Stored on the entity so a single system can
/// restyle every button without knowing which action it triggers.
#[derive(Component, Clone, Copy)]
pub struct ButtonPalette {
    pub normal: Color,
    pub hovered: Color,
    pub pressed: Color,
    pub border: Color,
    pub text: Color,
}

impl ButtonPalette {
    pub const fn primary() -> Self {
        Self {
            normal: theme::ACCENT,
            hovered: Color::srgb(0.463, 0.855, 0.702),
            pressed: theme::ACCENT_DARK,
            border: theme::ACCENT,
            text: theme::BUTTON_TEXT_DARK,
        }
    }

    pub const fn secondary() -> Self {
        Self {
            normal: theme::SURFACE_ALT,
            hovered: Color::srgb(0.141, 0.169, 0.204),
            pressed: theme::SURFACE_BORDER,
            border: theme::SURFACE_BORDER,
            text: theme::TEXT_PRIMARY,
        }
    }

    /// Emergency / end-training palette: dark amber surface with a clear red
    /// outline and label so the stop control stands apart from secondary
    /// buttons from 2–3 m away.
    pub const fn danger() -> Self {
        Self {
            normal: theme::WARNING_SURFACE,
            hovered: Color::srgb(0.19, 0.121, 0.082),
            pressed: Color::srgb(0.24, 0.145, 0.102),
            border: theme::DANGER,
            text: theme::DANGER,
        }
    }
}

/// A text bundle using the shared Chinese font stack.
pub fn text(content: impl Into<String>, size: f32, color: Color) -> impl Bundle {
    (
        Text::new(content),
        TextFont {
            font: font::ui_font(),
            font_size: FontSize::Px(size),
            ..default()
        },
        TextColor(color),
        // Let clicks on the label reach the surrounding button or row.
        // Without this, the text node would swallow pointer events and the
        // button would only respond when the click missed the glyphs.
        Pickable::IGNORE,
    )
}

/// A wrapping paragraph. `AnyCharacter` is required for Chinese text because
/// there are no spaces between words.
pub fn paragraph(content: impl Into<String>, size: f32, color: Color) -> impl Bundle {
    (
        text(content, size, color),
        TextLayout::new(Justify::Left, LineBreak::AnyCharacter),
        Node {
            width: percent(100),
            ..default()
        },
    )
}

/// A wrapping paragraph that fills the remaining space in a row.
pub fn flex_paragraph(content: impl Into<String>, size: f32, color: Color) -> impl Bundle {
    (
        text(content, size, color),
        TextLayout::new(Justify::Left, LineBreak::AnyCharacter),
        Node {
            flex_grow: 1.0,
            ..default()
        },
    )
}

/// A centered wrapping paragraph for far-field cue banners.
pub fn centered_paragraph(content: impl Into<String>, size: f32, color: Color) -> impl Bundle {
    (
        text(content, size, color),
        TextLayout::new(Justify::Center, LineBreak::AnyCharacter),
        Node {
            width: percent(100),
            ..default()
        },
    )
}

/// Height of a standard workspace button.
pub const STANDARD_BUTTON_HEIGHT: f32 = 52.0;

/// A standard button with an explicit height for the far-field workout HUD.
pub fn button_sized(
    label: impl Into<String>,
    font_size: f32,
    palette: ButtonPalette,
    width: Val,
    height: f32,
) -> impl Bundle {
    button_sized_padding(label, font_size, palette, width, height, 18.0)
}

/// A button with an explicit height and horizontal padding. Compact padding
/// keeps four-character labels on one line inside narrow companion cards.
pub fn button_sized_padding(
    label: impl Into<String>,
    font_size: f32,
    palette: ButtonPalette,
    width: Val,
    height: f32,
    horizontal_padding: f32,
) -> impl Bundle {
    (
        Button,
        Pickable::default(),
        Hovered::default(),
        Node {
            width,
            height: px(height),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            border: UiRect::all(px(1)),
            border_radius: BorderRadius::all(px(12)),
            padding: UiRect::horizontal(px(horizontal_padding)),
            flex_shrink: 0.0,
            ..default()
        },
        BackgroundColor(palette.normal),
        BorderColor::all(palette.border),
        palette,
        children![text(label, font_size, palette.text)],
    )
}

/// A standard button with one child text node.
pub fn button(
    label: impl Into<String>,
    font_size: f32,
    palette: ButtonPalette,
    width: Val,
) -> impl Bundle {
    button_sized(label, font_size, palette, width, STANDARD_BUTTON_HEIGHT)
}

/// A button whose label carries a marker component, with an explicit height.
pub fn button_marked_sized<M: Component>(
    label: impl Into<String>,
    font_size: f32,
    palette: ButtonPalette,
    width: Val,
    height: f32,
    marker: M,
) -> impl Bundle {
    button_marked_sized_padding(label, font_size, palette, width, height, 18.0, marker)
}

/// A marker-label button with explicit height and horizontal padding.
pub fn button_marked_sized_padding<M: Component>(
    label: impl Into<String>,
    font_size: f32,
    palette: ButtonPalette,
    width: Val,
    height: f32,
    horizontal_padding: f32,
    marker: M,
) -> impl Bundle {
    (
        Button,
        Pickable::default(),
        Hovered::default(),
        Node {
            width,
            height: px(height),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            border: UiRect::all(px(1)),
            border_radius: BorderRadius::all(px(12)),
            padding: UiRect::horizontal(px(horizontal_padding)),
            flex_shrink: 0.0,
            ..default()
        },
        BackgroundColor(palette.normal),
        BorderColor::all(palette.border),
        palette,
        children![(text(label, font_size, palette.text), marker)],
    )
}

/// A standard button whose label text carries an extra marker component, so a
/// system can update the label without searching the whole UI tree.
pub fn button_marked<M: Component>(
    label: impl Into<String>,
    font_size: f32,
    palette: ButtonPalette,
    width: Val,
    marker: M,
) -> impl Bundle {
    button_marked_sized(
        label,
        font_size,
        palette,
        width,
        STANDARD_BUTTON_HEIGHT,
        marker,
    )
}

/// A numeric stepper button sized for the far-field workout HUD.
pub fn stepper_button_sized(
    label: &'static str,
    palette: ButtonPalette,
    size: f32,
    font_size: f32,
) -> impl Bundle {
    (
        Button,
        Pickable::default(),
        Hovered::default(),
        Node {
            width: px(size),
            height: px(size),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            border: UiRect::all(px(1)),
            border_radius: BorderRadius::all(px(10)),
            flex_shrink: 0.0,
            ..default()
        },
        BackgroundColor(palette.normal),
        BorderColor::all(palette.border),
        palette,
        children![text(label, font_size, palette.text)],
    )
}

/// A compact square button used by the numeric steppers.
pub fn stepper_button(label: &'static str, palette: ButtonPalette) -> impl Bundle {
    stepper_button_sized(label, palette, 42.0, 20.0)
}

/// A one-pixel horizontal separator.
pub fn divider() -> impl Bundle {
    (
        Node {
            width: percent(100),
            height: px(1),
            flex_shrink: 0.0,
            ..default()
        },
        BackgroundColor(theme::SURFACE_BORDER),
    )
}

/// Full-screen root used by every screen. Centers its content; only use this
/// when the content fits or the screen itself manages its scroll area.
pub fn screen_root() -> Node {
    Node {
        width: vw(100),
        height: vh(100),
        flex_direction: FlexDirection::Column,
        align_items: AlignItems::Center,
        justify_content: JustifyContent::Center,
        padding: UiRect::all(px(24)),
        ..default()
    }
}

/// Full-screen frame with a top-aligned, height-constrained content column.
/// Pages that keep a fixed header (and mute button) or a fixed 3D viewport use
/// this so their inner scroll areas never push key controls off screen.
pub fn frame_screen_root() -> Node {
    Node {
        width: vw(100),
        height: vh(100),
        flex_direction: FlexDirection::Column,
        align_items: AlignItems::Center,
        justify_content: JustifyContent::FlexStart,
        padding: UiRect::all(px(24)),
        ..default()
    }
}

/// A full-screen root that starts at the top and scrolls with the mouse wheel
/// when its content is taller than the window. Call
/// `scroll::spawn_scrollbar(root)` after spawning its children.
pub fn scrollable_screen_root() -> impl Bundle {
    (
        Node {
            width: vw(100),
            height: vh(100),
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::Center,
            justify_content: JustifyContent::FlexStart,
            padding: UiRect::all(px(24)),
            overflow: Overflow::scroll_y(),
            ..default()
        },
        ScrollPosition::default(),
        scroll::ScrollRegion,
    )
}

pub fn plugin(app: &mut App) {
    app.add_systems(Update, update_button_appearance);
    scroll::plugin(app);
}

type ButtonAppearanceQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static Hovered,
        Has<Pressed>,
        Has<InteractionDisabled>,
        &'static ButtonPalette,
        &'static mut BackgroundColor,
    ),
    With<Button>,
>;

fn update_button_appearance(mut buttons: ButtonAppearanceQuery<'_, '_>) {
    for (hovered, pressed, disabled, palette, mut background) in &mut buttons {
        background.0 = if disabled {
            theme::DISABLED
        } else if pressed {
            palette.pressed
        } else if hovered.get() {
            palette.hovered
        } else {
            palette.normal
        };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn full_screen_roots_pin_to_the_viewport_instead_of_growing_with_content() {
        // A percentage height on a root node is resolved against the implicit
        // UI grid's auto row in Bevy 0.20, so an overflowing page would grow
        // past the window and never scroll. Viewport units keep the root at
        // the window size on every DPI and window size.
        let mut app = App::new();
        let centered = app.world_mut().spawn(screen_root()).id();
        let framed = app.world_mut().spawn(frame_screen_root()).id();
        let scrolling = app.world_mut().spawn(scrollable_screen_root()).id();
        for entity in [centered, framed] {
            let node = app.world().entity(entity).get::<Node>().unwrap();
            assert_eq!(node.width, vw(100));
            assert_eq!(node.height, vh(100));
        }
        let node = app.world().entity(scrolling).get::<Node>().unwrap();
        assert_eq!(node.width, vw(100));
        assert_eq!(node.height, vh(100));
        assert_eq!(node.overflow.y, OverflowAxis::Scroll);
        assert!(
            app.world()
                .entity(scrolling)
                .get::<scroll::ScrollRegion>()
                .is_some()
        );
        assert!(
            app.world()
                .entity(scrolling)
                .get::<ScrollPosition>()
                .is_some()
        );
    }
}
