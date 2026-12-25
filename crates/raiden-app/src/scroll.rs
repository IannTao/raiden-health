//! Reusable vertical scrolling container and visible scrollbar.
//!
//! Every scrollable surface in the app uses the same building blocks:
//!
//! - [`region`] wraps a `Node` so it scrolls vertically with Bevy's
//!   `Overflow::scroll_y()` + `ScrollPosition` and marks it with
//!   [`ScrollRegion`].
//! - [`spawn_scrollbar`] adds a theme-coloured track and thumb as an
//!   absolutely positioned overlay inside the region. The track ignores the
//!   parent scroll offset, so it stays pinned to the viewport edge.
//! - [`plugin`] wires the wheel observer, a headless scrollbar sync system and
//!   the thumb drag / track page-click observers.
//!
//! All scroll math lives in pure functions ([`max_scroll`],
//! [`clamp_scroll`], [`thumb_metrics`], [`scroll_after_wheel`],
//! [`track_click_scroll`], [`drag_scroll`]) so the clamping rules, thumb
//! proportions and input mapping are testable without a window.

use bevy::input::mouse::MouseScrollUnit;
use bevy::math::BVec2;
use bevy::picking::Pickable;
use bevy::picking::events::{
    PointerCancel, PointerClick, PointerDrag, PointerDragEnd, PointerDragStart, PointerScroll,
};
use bevy::picking::hover::Hovered;
use bevy::prelude::*;
use bevy::ui::{ComputedNode, IgnoreScroll, Overflow, OverflowAxis, ScrollPosition, UiScale};

use crate::theme;

/// Width of the visible scrollbar thumb and track in logical pixels.
pub const SCROLLBAR_WIDTH: f32 = 8.0;
/// Gap between the scrollbar and the viewport edge.
pub const SCROLLBAR_INSET: f32 = 4.0;
/// Smallest thumb length so the bar stays draggable in very long content.
pub const MIN_THUMB_LENGTH: f32 = 28.0;
/// Pixels scrolled per wheel line, matching the previous page-wheel speed.
pub const WHEEL_LINE_PIXELS: f32 = 42.0;

/// Marks a `Node` whose vertical overflow is scrolled with `ScrollPosition`.
#[derive(Component)]
pub struct ScrollRegion;

/// Marks the clickable scrollbar track.
#[derive(Component, Default)]
pub struct ScrollbarTrack;

/// Marks the draggable thumb and remembers the drag origin scroll offset.
#[derive(Component, Default)]
pub struct ScrollbarThumb {
    pub dragging: bool,
    pub drag_origin: f32,
}

/// Computed thumb geometry relative to the track's top edge.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ThumbMetrics {
    /// Thumb length along the track in logical pixels.
    pub length: f32,
    /// Thumb offset from the track's top edge in logical pixels.
    pub position: f32,
}

/// Largest valid vertical scroll offset for a viewport/content pair.
pub fn max_scroll(visible: f32, content: f32) -> f32 {
    if !visible.is_finite() || !content.is_finite() {
        return 0.0;
    }
    (content - visible).max(0.0)
}

/// Clamps a scroll offset into `0..=max_scroll(visible, content)`.
pub fn clamp_scroll(offset: f32, visible: f32, content: f32) -> f32 {
    if !offset.is_finite() {
        return 0.0;
    }
    offset.clamp(0.0, max_scroll(visible, content))
}

/// Converts a wheel delta in lines or pixels into logical pixels.
pub fn wheel_delta_pixels(unit: MouseScrollUnit, delta: f32, line_pixels: f32) -> f32 {
    match unit {
        MouseScrollUnit::Line => delta * line_pixels,
        MouseScrollUnit::Pixel => delta,
    }
}

/// Applies one wheel event to a scroll offset, clamped to the valid range.
/// Positive `delta_y` scrolls toward the top, matching `ScrollPosition`'s sign.
pub fn scroll_after_wheel(
    offset: f32,
    delta_y: f32,
    unit: MouseScrollUnit,
    visible: f32,
    content: f32,
    line_pixels: f32,
) -> f32 {
    let pixels = wheel_delta_pixels(unit, delta_y, line_pixels);
    clamp_scroll(offset - pixels, visible, content)
}

/// Computes the thumb length and offset, returning `None` when the content
/// fits inside the viewport (the scrollbar should stay hidden).
pub fn thumb_metrics(
    offset: f32,
    visible: f32,
    content: f32,
    track: f32,
    min_thumb: f32,
) -> Option<ThumbMetrics> {
    if !visible.is_finite()
        || !content.is_finite()
        || !track.is_finite()
        || visible <= 0.0
        || track <= 0.0
        || content <= visible
    {
        return None;
    }
    let max = content - visible;
    let min_thumb = min_thumb.max(0.0).min(track);
    let length = (track * visible / content).max(min_thumb).min(track);
    let travel = (track - length).max(0.0);
    let offset = clamp_scroll(offset, visible, content);
    let position = if max > 0.0 {
        offset / max * travel
    } else {
        0.0
    };
    Some(ThumbMetrics { length, position })
}

/// Maps a click on the track to a page-sized scroll step: above the thumb
/// scrolls up one viewport, below it scrolls down one viewport.
pub fn track_click_scroll(
    current: f32,
    click_y: f32,
    thumb_position: f32,
    thumb_length: f32,
    visible: f32,
    content: f32,
) -> f32 {
    let current = clamp_scroll(current, visible, content);
    if max_scroll(visible, content) <= 0.0 {
        return 0.0;
    }
    if click_y < thumb_position {
        clamp_scroll(current - visible, visible, content)
    } else if click_y > thumb_position + thumb_length {
        clamp_scroll(current + visible, visible, content)
    } else {
        current
    }
}

/// Maps a thumb drag distance (from the drag origin in logical pixels) to a
/// scroll offset. Moving the thumb by the full track travel maps exactly to
/// `max_scroll`.
pub fn drag_scroll(
    origin: f32,
    distance: f32,
    visible: f32,
    content: f32,
    track: f32,
    min_thumb: f32,
) -> f32 {
    let origin = clamp_scroll(origin, visible, content);
    let Some(metrics) = thumb_metrics(origin, visible, content, track, min_thumb) else {
        return 0.0;
    };
    let travel = track - metrics.length;
    if travel <= f32::EPSILON || !distance.is_finite() {
        return origin;
    }
    let range = max_scroll(visible, content);
    clamp_scroll(origin + distance * range / travel, visible, content)
}

/// Visible and full content heights of a scroll region in logical pixels.
pub fn region_heights(node: &ComputedNode) -> (f32, f32) {
    let scale = node.inverse_scale_factor();
    let visible = ((node.size().y - node.scrollbar_size.y) * scale).max(0.0);
    let content = (node.content_size().y * scale).max(0.0);
    (visible, content)
}

/// Builds a scrollable region bundle from a layout node.
pub fn region(mut node: Node) -> impl Bundle {
    node.overflow = Overflow::scroll_y();
    (node, ScrollPosition::default(), ScrollRegion)
}

/// Spawns a scrollable region and fills it with `build`, then appends the
/// scrollbar overlay so it stays on top of the content.
pub fn spawn_region(
    parent: &mut ChildSpawnerCommands<'_>,
    node: Node,
    build: impl FnOnce(&mut ChildSpawnerCommands<'_>),
) -> Entity {
    let mut entity = parent.spawn(region(node));
    let id = entity.id();
    entity.with_children(|viewport| {
        build(viewport);
        spawn_scrollbar(viewport);
    });
    id
}

/// The fixed scrollbar overlay bundle: track plus draggable thumb.
pub fn scrollbar() -> impl Bundle {
    (
        Node {
            position_type: PositionType::Absolute,
            right: px(SCROLLBAR_INSET),
            top: px(SCROLLBAR_INSET),
            bottom: px(SCROLLBAR_INSET),
            width: px(SCROLLBAR_WIDTH),
            border_radius: BorderRadius::all(px(999)),
            ..default()
        },
        IgnoreScroll(BVec2::new(true, true)),
        BackgroundColor(theme::SURFACE_ALT.with_alpha(0.5)),
        Pickable::default(),
        Hovered::default(),
        ZIndex(50),
        ScrollbarTrack,
        children![(
            Node {
                position_type: PositionType::Absolute,
                left: px(0),
                right: px(0),
                top: px(0),
                height: px(0),
                border_radius: BorderRadius::all(px(999)),
                ..default()
            },
            BackgroundColor(theme::TEXT_FAINT),
            Pickable::default(),
            Hovered::default(),
            ScrollbarThumb::default(),
        )],
    )
}

/// Appends a scrollbar overlay to an existing scroll region entity.
pub fn spawn_scrollbar(parent: &mut ChildSpawnerCommands<'_>) {
    parent.spawn(scrollbar());
}

pub fn plugin(app: &mut App) {
    app.add_observer(on_region_scroll)
        .add_observer(on_track_click)
        .add_observer(on_thumb_drag_start)
        .add_observer(on_thumb_drag)
        .add_observer(on_thumb_drag_end)
        .add_observer(on_thumb_cancel)
        .add_systems(Update, sync_scrollbars);
}

fn on_region_scroll(
    mut event: On<PointerScroll>,
    mut regions: Query<(&Node, &ComputedNode, &mut ScrollPosition), With<ScrollRegion>>,
) {
    let Ok((node, computed, mut position)) = regions.get_mut(event.entity) else {
        return;
    };
    if node.overflow.y != OverflowAxis::Scroll {
        return;
    }
    event.propagate(false);
    let (visible, content) = region_heights(computed);
    let next = scroll_after_wheel(
        position.y,
        event.y,
        event.unit,
        visible,
        content,
        WHEEL_LINE_PIXELS,
    );
    if (next - position.y).abs() > f32::EPSILON {
        position.y = next;
    }
}

fn on_track_click(
    mut event: On<PointerClick>,
    thumbs: Query<(), With<ScrollbarThumb>>,
    tracks: Query<(Entity, &ComputedNode), With<ScrollbarTrack>>,
    parents: Query<&ChildOf>,
    mut regions: Query<(&mut ScrollPosition, &ComputedNode), With<ScrollRegion>>,
) {
    if thumbs.contains(event.entity) {
        // A click on the thumb must not bubble into a track page-jump.
        event.propagate(false);
        return;
    }
    let Ok((track_entity, track_node)) = tracks.get(event.entity) else {
        return;
    };
    event.propagate(false);
    let Some(normalized_y) = event.hit.position.map(|position| position.y) else {
        return;
    };
    let Some(region_entity) = parents
        .iter_ancestors(track_entity)
        .find(|entity| regions.contains(*entity))
    else {
        return;
    };
    let Ok((mut scroll, region_node)) = regions.get_mut(region_entity) else {
        return;
    };
    let (visible, content) = region_heights(region_node);
    let track_length = (track_node.size().y * track_node.inverse_scale_factor()).max(0.0);
    let Some(metrics) = thumb_metrics(scroll.y, visible, content, track_length, MIN_THUMB_LENGTH)
    else {
        return;
    };
    let click_y = (normalized_y + 0.5).clamp(0.0, 1.0) * track_length;
    let next = track_click_scroll(
        scroll.y,
        click_y,
        metrics.position,
        metrics.length,
        visible,
        content,
    );
    if (next - scroll.y).abs() > f32::EPSILON {
        scroll.y = next;
    }
}

fn on_thumb_drag_start(
    mut event: On<PointerDragStart>,
    mut thumbs: Query<&mut ScrollbarThumb>,
    parents: Query<&ChildOf>,
    regions: Query<(&ScrollPosition, &ComputedNode), With<ScrollRegion>>,
) {
    let Ok(mut thumb) = thumbs.get_mut(event.entity) else {
        return;
    };
    event.propagate(false);
    let Some(region_entity) = parents
        .iter_ancestors(event.entity)
        .find(|entity| regions.contains(*entity))
    else {
        return;
    };
    let Ok((scroll, region_node)) = regions.get(region_entity) else {
        return;
    };
    let (visible, content) = region_heights(region_node);
    thumb.dragging = true;
    thumb.drag_origin = clamp_scroll(scroll.y, visible, content);
}

fn on_thumb_drag(
    mut event: On<PointerDrag>,
    thumbs: Query<&ScrollbarThumb>,
    parents: Query<&ChildOf>,
    tracks: Query<&ComputedNode, With<ScrollbarTrack>>,
    mut regions: Query<(&mut ScrollPosition, &ComputedNode), With<ScrollRegion>>,
    ui_scale: Option<Res<UiScale>>,
) {
    let Ok(thumb) = thumbs.get(event.entity) else {
        return;
    };
    if !thumb.dragging {
        return;
    }
    event.propagate(false);
    let Some(track_entity) = parents
        .iter_ancestors(event.entity)
        .find(|entity| tracks.contains(*entity))
    else {
        return;
    };
    let Some(region_entity) = parents
        .iter_ancestors(event.entity)
        .find(|entity| regions.contains(*entity))
    else {
        return;
    };
    let Ok(track_node) = tracks.get(track_entity) else {
        return;
    };
    let Ok((mut scroll, region_node)) = regions.get_mut(region_entity) else {
        return;
    };
    let scale = ui_scale
        .as_ref()
        .map_or(1.0, |scale| scale.0.max(f32::EPSILON));
    let distance = event.distance.y / scale;
    let track_length = (track_node.size().y * track_node.inverse_scale_factor()).max(0.0);
    let (visible, content) = region_heights(region_node);
    let next = drag_scroll(
        thumb.drag_origin,
        distance,
        visible,
        content,
        track_length,
        MIN_THUMB_LENGTH,
    );
    if (next - scroll.y).abs() > f32::EPSILON {
        scroll.y = next;
    }
}

fn on_thumb_drag_end(mut event: On<PointerDragEnd>, mut thumbs: Query<&mut ScrollbarThumb>) {
    if let Ok(mut thumb) = thumbs.get_mut(event.entity) {
        event.propagate(false);
        thumb.dragging = false;
    }
}

fn on_thumb_cancel(mut event: On<PointerCancel>, mut thumbs: Query<&mut ScrollbarThumb>) {
    if let Ok(mut thumb) = thumbs.get_mut(event.entity) {
        event.propagate(false);
        thumb.dragging = false;
    }
}

type ScrollbarTrackQuery<'w, 's> = Query<
    'w,
    's,
    (
        Entity,
        &'static Children,
        &'static ComputedNode,
        &'static mut Visibility,
        Option<&'static Hovered>,
        &'static mut BackgroundColor,
    ),
    (With<ScrollbarTrack>, Without<ScrollbarThumb>),
>;

type ScrollbarThumbQuery<'w, 's> = Query<
    'w,
    's,
    (
        &'static ScrollbarThumb,
        &'static mut Node,
        Option<&'static Hovered>,
        &'static mut BackgroundColor,
    ),
    (With<ScrollbarThumb>, Without<ScrollbarTrack>),
>;

type ScrollRegionQuery<'w, 's> = Query<
    'w,
    's,
    (&'static mut ScrollPosition, &'static ComputedNode),
    (
        With<ScrollRegion>,
        Without<ScrollbarTrack>,
        Without<ScrollbarThumb>,
    ),
>;

/// Clamps every scroll region to its current content and updates each
/// scrollbar's visibility, thumb size, thumb offset and highlight colour.
#[allow(
    clippy::type_complexity,
    reason = "one query per scrollbar role keeps the sync independent and testable"
)]
fn sync_scrollbars(
    parents: Query<&ChildOf>,
    mut bars: ScrollbarTrackQuery<'_, '_>,
    mut thumbs: ScrollbarThumbQuery<'_, '_>,
    mut regions: ScrollRegionQuery<'_, '_>,
) {
    for (bar_entity, children, bar_node, mut visibility, bar_hovered, mut bar_bg) in &mut bars {
        let Some(region_entity) = parents
            .iter_ancestors(bar_entity)
            .find(|entity| regions.contains(*entity))
        else {
            continue;
        };
        let Ok((mut scroll, region_node)) = regions.get_mut(region_entity) else {
            continue;
        };
        let (visible, content) = region_heights(region_node);
        let offset = clamp_scroll(scroll.y, visible, content);
        if (offset - scroll.y).abs() > f32::EPSILON {
            scroll.y = offset;
        }
        let track_length = (bar_node.size().y * bar_node.inverse_scale_factor()).max(0.0);
        let metrics = thumb_metrics(offset, visible, content, track_length, MIN_THUMB_LENGTH);
        let next_visibility = if metrics.is_some() {
            Visibility::Visible
        } else {
            Visibility::Hidden
        };
        if *visibility != next_visibility {
            *visibility = next_visibility;
        }
        let track_color = if bar_hovered.is_some_and(Hovered::get) {
            theme::SURFACE_ALT.with_alpha(0.8)
        } else {
            theme::SURFACE_ALT.with_alpha(0.5)
        };
        if bar_bg.0 != track_color {
            bar_bg.0 = track_color;
        }
        for child in children.iter() {
            let Ok((thumb, mut thumb_ui, thumb_hovered, mut thumb_bg)) = thumbs.get_mut(child)
            else {
                continue;
            };
            let color = if thumb.dragging || thumb_hovered.is_some_and(Hovered::get) {
                theme::ACCENT
            } else {
                theme::TEXT_FAINT
            };
            if thumb_bg.0 != color {
                thumb_bg.0 = color;
            }
            match metrics {
                Some(metrics) => {
                    let top = Val::Px(metrics.position);
                    let height = Val::Px(metrics.length);
                    if thumb_ui.top != top {
                        thumb_ui.top = top;
                    }
                    if thumb_ui.height != height {
                        thumb_ui.height = height;
                    }
                }
                None => {
                    if thumb_ui.top != Val::Px(0.0) {
                        thumb_ui.top = Val::Px(0.0);
                    }
                    if thumb_ui.height != Val::Px(0.0) {
                        thumb_ui.height = Val::Px(0.0);
                    }
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bevy::picking::backend::HitData;

    #[test]
    fn scroll_offsets_clamp_between_zero_and_max_scroll() {
        assert_eq!(max_scroll(400.0, 900.0), 500.0);
        assert_eq!(max_scroll(400.0, 400.0), 0.0);
        assert_eq!(max_scroll(400.0, 200.0), 0.0);
        assert_eq!(clamp_scroll(-30.0, 400.0, 900.0), 0.0);
        assert_eq!(clamp_scroll(120.0, 400.0, 900.0), 120.0);
        assert_eq!(clamp_scroll(999.0, 400.0, 900.0), 500.0);
        assert_eq!(clamp_scroll(999.0, 400.0, 200.0), 0.0);
        assert_eq!(clamp_scroll(f32::NAN, 400.0, 900.0), 0.0);
    }

    #[test]
    fn wheel_lines_and_pixels_map_to_the_same_bounded_scroll() {
        assert_eq!(
            wheel_delta_pixels(MouseScrollUnit::Line, 2.0, WHEEL_LINE_PIXELS),
            84.0
        );
        assert_eq!(
            wheel_delta_pixels(MouseScrollUnit::Pixel, 2.0, WHEEL_LINE_PIXELS),
            2.0
        );
        // Wheel up (positive y) moves toward the top; wheel down moves toward the bottom.
        assert_eq!(
            scroll_after_wheel(
                100.0,
                1.0,
                MouseScrollUnit::Line,
                400.0,
                900.0,
                WHEEL_LINE_PIXELS
            ),
            58.0
        );
        assert_eq!(
            scroll_after_wheel(
                100.0,
                -2.0,
                MouseScrollUnit::Line,
                400.0,
                900.0,
                WHEEL_LINE_PIXELS
            ),
            184.0
        );
        assert_eq!(
            scroll_after_wheel(
                100.0,
                -10.0,
                MouseScrollUnit::Line,
                400.0,
                900.0,
                WHEEL_LINE_PIXELS
            ),
            500.0
        );
        assert_eq!(
            scroll_after_wheel(
                100.0,
                10.0,
                MouseScrollUnit::Line,
                400.0,
                900.0,
                WHEEL_LINE_PIXELS
            ),
            0.0
        );
        // Content that fits stays pinned to the top regardless of wheel input.
        assert_eq!(
            scroll_after_wheel(
                100.0,
                -10.0,
                MouseScrollUnit::Line,
                400.0,
                300.0,
                WHEEL_LINE_PIXELS
            ),
            0.0
        );
    }

    #[test]
    fn thumb_ratio_position_and_hidden_state_follow_overflow() {
        assert!(thumb_metrics(0.0, 400.0, 400.0, 300.0, 24.0).is_none());
        assert!(thumb_metrics(0.0, 400.0, 300.0, 300.0, 24.0).is_none());
        assert!(thumb_metrics(0.0, 0.0, 500.0, 300.0, 24.0).is_none());

        let top = thumb_metrics(0.0, 400.0, 800.0, 300.0, 24.0).unwrap();
        assert!((top.length - 150.0).abs() < 1e-4);
        assert!(top.position.abs() < 1e-4);

        let middle = thumb_metrics(200.0, 400.0, 800.0, 300.0, 24.0).unwrap();
        assert!((middle.length - 150.0).abs() < 1e-4);
        assert!((middle.position - 75.0).abs() < 1e-4);

        let bottom = thumb_metrics(400.0, 400.0, 800.0, 300.0, 24.0).unwrap();
        assert!((bottom.position - 150.0).abs() < 1e-4);
        // Oversized offsets clamp to the same bottom thumb position.
        let clamped = thumb_metrics(9999.0, 400.0, 800.0, 300.0, 24.0).unwrap();
        assert!((clamped.position - bottom.position).abs() < 1e-4);

        // Very long content respects the minimum thumb length.
        let long = thumb_metrics(0.0, 100.0, 100_000.0, 300.0, 28.0).unwrap();
        assert!((long.length - 28.0).abs() < 1e-4);
    }

    #[test]
    fn track_clicks_page_up_and_down_and_drag_maps_to_the_full_range() {
        // Thumb covers 0..150 of a 300px track; click below pages down, above pages up.
        assert_eq!(
            track_click_scroll(100.0, 250.0, 50.0, 150.0, 400.0, 800.0),
            400.0
        );
        assert_eq!(
            track_click_scroll(400.0, 10.0, 150.0, 150.0, 400.0, 800.0),
            0.0
        );
        assert_eq!(
            track_click_scroll(100.0, 120.0, 50.0, 150.0, 400.0, 800.0),
            100.0
        );

        // Dragging the thumb exactly its travel (150px) reaches max_scroll.
        assert_eq!(drag_scroll(0.0, 150.0, 400.0, 800.0, 300.0, 24.0), 400.0);
        assert_eq!(drag_scroll(0.0, -20.0, 400.0, 800.0, 300.0, 24.0), 0.0);
        assert_eq!(drag_scroll(400.0, 150.0, 400.0, 800.0, 300.0, 24.0), 400.0);
        // Half travel reaches half of max scroll.
        assert_eq!(drag_scroll(0.0, 75.0, 400.0, 800.0, 300.0, 24.0), 200.0);
        // No overflow means no drag movement.
        assert_eq!(drag_scroll(50.0, 75.0, 400.0, 300.0, 300.0, 24.0), 0.0);
    }

    #[test]
    fn region_heights_use_logical_pixels_and_subtract_scrollbar_gutter() {
        let node = ComputedNode {
            size: Vec2::new(400.0, 600.0),
            content_size: Vec2::new(400.0, 1200.0),
            scrollbar_size: Vec2::new(0.0, 10.0),
            inverse_scale_factor: 0.5,
            ..default()
        };
        let (visible, content) = region_heights(&node);
        assert!((visible - 295.0).abs() < 1e-4);
        assert!((content - 600.0).abs() < 1e-4);
        assert_eq!(max_scroll(visible, content), 305.0);
    }

    fn headless_app() -> App {
        let mut app = App::new();
        app.add_plugins(MinimalPlugins);
        app.add_plugins(plugin);
        app
    }

    #[test]
    fn headless_sync_hides_fitting_scrollbar_and_clamps_overflow() {
        let mut app = headless_app();
        let region_node = ComputedNode {
            size: Vec2::new(400.0, 400.0),
            content_size: Vec2::new(400.0, 400.0),
            ..default()
        };
        let region_entity = app
            .world_mut()
            .spawn((region(Node::default()), region_node))
            .id();
        app.world_mut()
            .entity_mut(region_entity)
            .get_mut::<ScrollPosition>()
            .unwrap()
            .y = 250.0;
        let track = app
            .world_mut()
            .spawn((ChildOf(region_entity), scrollbar()))
            .id();
        let track_computed = ComputedNode {
            size: Vec2::new(8.0, 300.0),
            ..default()
        };
        app.world_mut().entity_mut(track).insert(track_computed);

        app.update();
        assert_eq!(
            *app.world().entity(track).get::<Visibility>().unwrap(),
            Visibility::Hidden,
            "a fitting scrollbar must hide"
        );
        assert_eq!(
            app.world()
                .entity(region_entity)
                .get::<ScrollPosition>()
                .unwrap()
                .y,
            0.0,
            "an offset past the range is pulled back to zero"
        );

        // Growing content past the viewport shows the track and places the thumb.
        let taller = ComputedNode {
            size: Vec2::new(400.0, 400.0),
            content_size: Vec2::new(400.0, 1200.0),
            ..default()
        };
        app.world_mut().entity_mut(region_entity).insert(taller);
        app.world_mut()
            .entity_mut(region_entity)
            .get_mut::<ScrollPosition>()
            .unwrap()
            .y = 9999.0;
        app.update();
        assert_eq!(
            *app.world().entity(track).get::<Visibility>().unwrap(),
            Visibility::Visible
        );
        let thumb = {
            let world = app.world();
            world
                .entity(track)
                .get::<Children>()
                .expect("track children")
                .iter()
                .find(|child| world.get::<ScrollbarThumb>(*child).is_some())
                .expect("thumb")
        };
        let thumb_node = app.world().entity(thumb).get::<Node>().unwrap();
        // track 300, visible 400, content 1200 -> thumb 100; offset clamped to 800
        // and thumb travels all the way to 200.
        assert_eq!(thumb_node.height, Val::Px(100.0));
        assert_eq!(thumb_node.top, Val::Px(200.0));
    }

    #[test]
    fn headless_scroll_observers_update_position_for_wheel_track_and_drag() {
        use bevy::camera::NormalizedRenderTarget;
        use bevy::input::touch::TouchPhase;
        use bevy::picking::events::Pointer;
        use bevy::picking::pointer::{Location, PointerButton, PointerId};

        fn pointer() -> Pointer {
            Pointer::new(
                PointerId::Mouse,
                Location {
                    target: NormalizedRenderTarget::None {
                        width: 800,
                        height: 600,
                    },
                    position: Vec2::ZERO,
                },
            )
        }

        let mut app = headless_app();
        let region_entity = app
            .world_mut()
            .spawn((
                region(Node::default()),
                ComputedNode {
                    size: Vec2::new(400.0, 400.0),
                    content_size: Vec2::new(400.0, 1200.0),
                    ..default()
                },
            ))
            .id();
        let track = app
            .world_mut()
            .spawn((ChildOf(region_entity), scrollbar()))
            .id();
        let thumb = {
            let world = app.world();
            world
                .entity(track)
                .get::<Children>()
                .unwrap()
                .iter()
                .find(|child| world.get::<ScrollbarThumb>(*child).is_some())
                .unwrap()
        };
        app.world_mut().entity_mut(track).insert(ComputedNode {
            size: Vec2::new(8.0, 300.0),
            ..default()
        });
        app.update();

        // Wheel scroll: 2 lines down -> 84 px.
        app.world_mut().trigger(PointerScroll {
            entity: region_entity,
            pointer: pointer(),
            unit: MouseScrollUnit::Line,
            x: 0.0,
            y: -2.0,
            hit: HitData::new(entity_placeholder(), 0.0, None, None),
            phase: TouchPhase::Moved,
        });
        assert_eq!(
            app.world()
                .entity(region_entity)
                .get::<ScrollPosition>()
                .unwrap()
                .y,
            84.0
        );

        // Track click below the thumb pages down by one viewport.
        let hit_below = HitData::new(
            entity_placeholder(),
            0.0,
            Some(Vec3::new(0.0, 0.4, 0.0)),
            None,
        );
        app.world_mut().trigger(PointerClick {
            entity: track,
            pointer: pointer(),
            button: PointerButton::Primary,
            hit: hit_below,
            duration: std::time::Duration::from_millis(10),
            count: 1,
        });
        assert_eq!(
            app.world()
                .entity(region_entity)
                .get::<ScrollPosition>()
                .unwrap()
                .y,
            484.0
        );

        // Dragging the thumb down by half of its travel adds half of max_scroll.
        app.world_mut().trigger(PointerDragStart {
            entity: thumb,
            pointer: pointer(),
            button: PointerButton::Primary,
            hit: HitData::new(entity_placeholder(), 0.0, None, None),
        });
        assert!(
            app.world()
                .entity(thumb)
                .get::<ScrollbarThumb>()
                .unwrap()
                .dragging
        );
        app.world_mut().trigger(PointerDrag {
            entity: thumb,
            pointer: pointer(),
            button: PointerButton::Primary,
            distance: Vec2::new(0.0, 100.0),
            delta: Vec2::new(0.0, 100.0),
        });
        assert_eq!(
            app.world()
                .entity(region_entity)
                .get::<ScrollPosition>()
                .unwrap()
                .y,
            800.0
        );
        app.world_mut().trigger(PointerDragEnd {
            entity: thumb,
            pointer: pointer(),
            button: PointerButton::Primary,
            distance: Vec2::new(0.0, 100.0),
        });
        assert!(
            !app.world()
                .entity(thumb)
                .get::<ScrollbarThumb>()
                .unwrap()
                .dragging
        );
    }

    fn entity_placeholder() -> Entity {
        Entity::PLACEHOLDER
    }

    #[test]
    fn region_bundle_sets_vertical_scroll_and_marks_the_region() {
        let mut app = App::new();
        let entity = app.world_mut().spawn(region(Node::default())).id();
        let node = app.world().entity(entity).get::<Node>().unwrap();
        assert_eq!(node.overflow.x, OverflowAxis::Visible);
        assert_eq!(node.overflow.y, OverflowAxis::Scroll);
        assert!(app.world().entity(entity).get::<ScrollRegion>().is_some());
        assert!(app.world().entity(entity).get::<ScrollPosition>().is_some());
    }

    #[test]
    fn scrollbar_bundle_is_pinned_overlay_with_thumb_child() {
        let mut app = App::new();
        let track = app.world_mut().spawn(scrollbar()).id();
        let node = app.world().entity(track).get::<Node>().unwrap();
        assert_eq!(node.position_type, PositionType::Absolute);
        assert_eq!(node.width, Val::Px(SCROLLBAR_WIDTH));
        assert!(app.world().entity(track).get::<IgnoreScroll>().is_some());
        let children = app.world().entity(track).get::<Children>().unwrap();
        assert!(
            children
                .iter()
                .any(|child| app.world().get::<ScrollbarThumb>(child).is_some()),
            "scrollbar must carry a thumb"
        );
    }
}
