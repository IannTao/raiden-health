use bevy::input::mouse::{AccumulatedMouseScroll, MouseScrollUnit};
use bevy::picking::Pickable;
use bevy::picking::hover::Hovered;
use bevy::prelude::*;
use bevy::ui::{InteractionDisabled, Pressed, ScrollPosition};
use bevy::ui_widgets::Button;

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

/// A standard button with one child text node.
pub fn button(
    label: impl Into<String>,
    font_size: f32,
    palette: ButtonPalette,
    width: Val,
) -> impl Bundle {
    (
        Button,
        Pickable::default(),
        Hovered::default(),
        Node {
            width,
            height: px(52),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            border: UiRect::all(px(1)),
            border_radius: BorderRadius::all(px(12)),
            padding: UiRect::horizontal(px(18)),
            flex_shrink: 0.0,
            ..default()
        },
        BackgroundColor(palette.normal),
        BorderColor::all(palette.border),
        palette,
        children![text(label, font_size, palette.text)],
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
    (
        Button,
        Pickable::default(),
        Hovered::default(),
        Node {
            width,
            height: px(52),
            justify_content: JustifyContent::Center,
            align_items: AlignItems::Center,
            border: UiRect::all(px(1)),
            border_radius: BorderRadius::all(px(12)),
            padding: UiRect::horizontal(px(18)),
            flex_shrink: 0.0,
            ..default()
        },
        BackgroundColor(palette.normal),
        BorderColor::all(palette.border),
        palette,
        children![(text(label, font_size, palette.text), marker)],
    )
}

/// A compact square button used by the numeric steppers.
pub fn stepper_button(label: &'static str, palette: ButtonPalette) -> impl Bundle {
    (
        Button,
        Pickable::default(),
        Hovered::default(),
        Node {
            width: px(42),
            height: px(42),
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
        children![text(label, 20.0, palette.text)],
    )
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

/// Full-screen root used by every screen.
pub fn screen_root() -> Node {
    Node {
        width: percent(100),
        height: percent(100),
        flex_direction: FlexDirection::Column,
        align_items: AlignItems::Center,
        justify_content: JustifyContent::Center,
        padding: UiRect::all(px(24)),
        ..default()
    }
}

/// Marks a root whose content may be taller than the window.
#[derive(Component)]
pub struct ScrollableRoot;

/// A full-screen root that starts at the top and scrolls with the mouse wheel
/// when its content is taller than the window.
pub fn scrollable_screen_root() -> impl Bundle {
    (
        Node {
            width: percent(100),
            height: percent(100),
            flex_direction: FlexDirection::Column,
            align_items: AlignItems::Center,
            justify_content: JustifyContent::FlexStart,
            padding: UiRect::all(px(24)),
            overflow: Overflow::scroll_y(),
            ..default()
        },
        ScrollPosition::default(),
        ScrollableRoot,
    )
}

pub fn plugin(app: &mut App) {
    app.add_systems(Update, (update_button_appearance, scroll_pages));
}

fn scroll_pages(
    scroll: Res<AccumulatedMouseScroll>,
    mut nodes: Query<&mut ScrollPosition, With<ScrollableRoot>>,
) {
    if scroll.delta.y.abs() < f32::EPSILON {
        return;
    }
    let pixels = match scroll.unit {
        MouseScrollUnit::Line => scroll.delta.y * 42.0,
        MouseScrollUnit::Pixel => scroll.delta.y,
    };
    for mut position in &mut nodes {
        position.0.y = (position.0.y - pixels).max(0.0);
    }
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
