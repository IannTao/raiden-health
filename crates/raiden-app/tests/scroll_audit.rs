//! Regression audit for #82: every form/card/list page must opt into the shared
//! vertical scroll container with a visible scrollbar, while pages with fixed
//! viewports or headers keep those controls outside the scroll region.

use std::fs;
use std::path::Path;

fn source(relative: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(relative);
    fs::read_to_string(&path)
        .unwrap_or_else(|error| panic!("cannot read {}: {error}", path.display()))
}

#[test]
fn shell_pages_share_one_scroll_region_with_a_scrollbar() {
    let shell = source("src/screens/shell.rs");
    assert!(
        shell.contains("scroll::spawn_region"),
        "the shell must mount the shared scroll container for home/plan/history/settings"
    );
    assert!(
        shell.contains("width: vw(100)") && shell.contains("height: vh(100)"),
        "the shell root must be pinned to the viewport so the inner scroll region stays constrained"
    );
    assert!(
        !shell.contains("ScrollableRoot"),
        "the old uncontrolled scroll root must be retired"
    );
    // Home, plan, history and settings all build through shell::spawn_page.
    for page in [
        "src/screens/home.rs",
        "src/screens/plan.rs",
        "src/screens/history.rs",
        "src/screens/settings.rs",
    ] {
        let text = source(page);
        assert!(
            text.contains("shell::spawn_page"),
            "{page} must be hosted inside the shell scroll region"
        );
    }
}

#[test]
fn every_main_page_mounts_a_scrollbar_overlay() {
    let cases: [(&str, &[&str]); 8] = [
        // Settings groups including every subsection are children of the shell region.
        (
            "src/screens/settings.rs",
            &[
                "shell::spawn_page",
                "SettingsSection::Training",
                "SettingsSection::Safety",
            ],
        ),
        // Action list lives on the plan page; detail right panel scrolls independently.
        (
            "src/screens/exercise_detail.rs",
            &["scroll::spawn_region", "spawn_read_panel"],
        ),
        (
            "src/screens/onboarding.rs",
            &["scroll::region", "scroll::spawn_scrollbar"],
        ),
        (
            "src/screens/safety_gate.rs",
            &["ui::scrollable_screen_root", "scroll::spawn_scrollbar"],
        ),
        (
            "src/screens/summary.rs",
            &["ui::scrollable_screen_root", "scroll::spawn_scrollbar"],
        ),
        (
            "src/screens/station_check.rs",
            &[
                "ui::frame_screen_root",
                "scroll::region",
                "scroll::spawn_scrollbar",
            ],
        ),
        (
            "src/screens/rest.rs",
            &[
                "ui::frame_screen_root",
                "scroll::region",
                "scroll::spawn_scrollbar",
            ],
        ),
        (
            "src/screens/transition.rs",
            &[
                "ui::frame_screen_root",
                "scroll::region",
                "scroll::spawn_scrollbar",
            ],
        ),
    ];
    for (page, markers) in cases {
        let text = source(page);
        for marker in markers {
            assert!(text.contains(marker), "{page} must contain {marker}");
        }
        assert!(
            text.contains("scroll::spawn_scrollbar")
                || text.contains("scroll::spawn_region")
                || text.contains("shell::spawn_page"),
            "{page} must mount the shared visible scrollbar"
        );
    }
}

#[test]
fn exercise_detail_pins_root_and_scrolls_only_the_right_panel() {
    let text = source("src/screens/exercise_detail.rs");
    assert!(text.contains("scroll::spawn_region"));
    // The 3D detail page pins its root to the viewport, keeping the top bar and
    // the 3D stage fixed while the right reading panel scrolls.
    assert!(text.contains("width: vw(100)") && text.contains("height: vh(100)"));
}

#[test]
fn workout_page_scrolls_both_fixed_panels_independently() {
    let text = source("src/screens/workout_preview.rs");
    assert!(text.contains("ui::frame_screen_root"));
    assert!(text.contains("scroll::region"));
    // Left column (camera preview + companion) and right live panel both mount
    // their own scrollbar, while the header with mute and pause overlay stay fixed.
    assert_eq!(
        text.matches("scroll::spawn_scrollbar").count(),
        2,
        "left column and live panel each need a scrollbar"
    );
}

#[test]
fn video_import_page_mounts_scroll_regions_and_pins_the_viewport() {
    let text = source("src/screens/video_import.rs");
    assert!(
        text.contains("scroll::spawn_region"),
        "the video import steps must use the shared vertical scroll region"
    );
    assert!(
        text.contains("width: vw(100)") && text.contains("height: vh(100)"),
        "the import page root must be pinned to the viewport"
    );
    assert!(
        text.contains("DespawnOnExit(Screen::VideoImport)"),
        "the import page must release every entity on exit"
    );
}

#[test]
fn no_screen_uses_the_global_multi_root_wheel_system() {
    for file in [
        "src/ui.rs",
        "src/scroll.rs",
        "src/screens/shell.rs",
        "src/screens/onboarding.rs",
        "src/screens/exercise_detail.rs",
    ] {
        let text = source(file);
        assert!(
            !text.contains("ScrollableRoot"),
            "{file} still references the old ScrollableRoot"
        );
    }
}
