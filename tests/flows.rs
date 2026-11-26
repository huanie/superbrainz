use nsh_engine::{EngineConfig, Root};
use nsh_testing::Headless;

#[test]
fn home_opens_charts_and_returns() -> Result<(), String> {
    let mut app = Headless::start(EngineConfig::new(Root::of::<nsh_app_superbrainz::App>()))
        .map_err(|error| error.to_string())?;
    app.wait_for("Discover")?;
    app.press("Filters")?;
    app.wait_for("Narrow results by")?;
    app.press_key("Escape")?;
    app.press("Charts")?;
    app.wait_for("Charts")?;
    app.back()?;
    app.wait_for("No news available yet.")?;
    app.press("Home")?;
    app.wait_for("Discover")?;
    Ok(())
}

#[test]
fn search_results_have_no_back_button() -> Result<(), String> {
    let mut app = Headless::start(EngineConfig::new(Root::of::<nsh_app_superbrainz::App>()))
        .map_err(|error| error.to_string())?;
    app.wait_for("Discover")?;
    app.type_text("Search artists, releases, tracks", "Radiohead\n")?;
    app.wait_for("Results for “Radiohead”")?;
    app.wait_for_gone("‹ Back", std::time::Duration::from_secs(1))?;
    Ok(())
}

#[test]
fn tabs_open_switch_and_close() -> Result<(), String> {
    let mut config = EngineConfig::new(Root::of::<nsh_app_superbrainz::App>());
    config.viewport = nsh_core::geometry::Size::new(
        nsh_core::geometry::px(1280.0),
        nsh_core::geometry::px(800.0),
    );
    let mut app = Headless::start(config).map_err(|error| error.to_string())?;
    app.wait_for("Discover")?;

    // Navigate active tab to Charts, then open a new Home tab via '+'.
    app.press("Charts")?;
    app.wait_for("Charts")?;
    app.press("New tab")?;
    app.wait_for("Discover")?;

    // Close the new tab; returns to the Charts tab.
    app.press("Close tab >> nth=1")?;
    app.wait_for("Charts")?;

    // Closing the last remaining tab resets it to Home.
    app.press("Close tab")?;
    app.wait_for("Discover")?;
    Ok(())
}

#[test]
fn tab_bar_overflow_shows_scroll_controls_and_tab_picker() -> Result<(), String> {
    let mut config = EngineConfig::new(Root::of::<nsh_app_superbrainz::App>());
    config.viewport = nsh_core::geometry::Size::new(
        nsh_core::geometry::px(1280.0),
        nsh_core::geometry::px(800.0),
    );
    let mut app = Headless::start(config).map_err(|error| error.to_string())?;
    app.wait_for("Discover")?;

    // No overflow controls when only one tab is open.
    app.wait_for_gone("All tabs", std::time::Duration::from_millis(200))?;

    // Navigate the first tab to Charts so we can distinguish it later, then open 6 more tabs
    // (7 * 180px = 1260px > 1004px available bar width).
    app.press("Charts")?;
    app.wait_for("Charts")?;
    for _ in 0..6 {
        app.press("New tab")?;
    }
    app.wait_for("Discover")?;

    // Overflow controls and hidden count indicator appear.
    app.wait_for("All tabs")?;
    app.wait_for("+3")?;
    app.wait_for("Scroll tabs left")?;
    app.wait_for("Scroll tabs right")?;

    // Scroll left button works when scrolled to the newly created rightmost tab.
    app.press("Scroll tabs left")?;

    // Open the all-tabs popover and jump back to the off-screen Charts tab.
    app.press("All tabs")?;
    app.wait_for("Close tab from list")?;
    app.press("Switch to Charts")?;
    app.wait_for("Charts")?;
    app.wait_for_gone("Close tab from list", std::time::Duration::from_secs(1))?;

    // Closing tabs until they fit again hides the overflow controls.
    for _ in 0..4 {
        app.press("Close tab >> nth=0")?;
    }
    app.wait_for_gone("All tabs", std::time::Duration::from_secs(1))?;
    Ok(())
}

#[test]
fn switching_tabs_back_and_forth_keeps_panel_content_visible() -> Result<(), String> {
    let mut config = EngineConfig::new(Root::of::<nsh_app_superbrainz::App>());
    config.viewport = nsh_core::geometry::Size::new(
        nsh_core::geometry::px(1280.0),
        nsh_core::geometry::px(800.0),
    );
    let mut app = Headless::start(config).map_err(|error| error.to_string())?;
    app.wait_for("Discover")?;
    app.wait_for("No news available yet.")?;

    // Open a second tab and navigate it to Charts.
    app.press("New tab")?;
    app.wait_for("Discover")?;
    app.press("Charts")?;
    app.wait_for("Charts")?;

    // Switch back to the first tab (Home) by clicking its tab in the tab bar.
    app.press("Tab: Home")?;
    app.wait_for("No news available yet.")?;

    // Switch to the second tab (Charts) again, then back to Home.
    app.press("Tab: Charts")?;
    app.wait_for("Charts are not available yet")?;
    app.press("Tab: Home")?;
    app.wait_for("No news available yet.")?;
    Ok(())
}

#[test]
fn accounts_popover_shows_services_and_setup_drawers() -> Result<(), String> {
    let mut config = EngineConfig::new(Root::of::<nsh_app_superbrainz::App>());
    config.viewport = nsh_core::geometry::Size::new(
        nsh_core::geometry::px(1280.0),
        nsh_core::geometry::px(800.0),
    );
    let mut app = Headless::start(config).map_err(|error| error.to_string())?;
    app.wait_for("Discover")?;

    app.press("MetaBrainz accounts")?;
    app.wait_for("MetaBrainz Accounts")?;
    app.wait_for("Session only")?;
    app.wait_for("MusicBrainz")?;
    app.wait_for("CritiqueBrainz")?;
    app.wait_for("ListenBrainz")?;

    // MusicBrainz has no in-app credential drawer; clicking Connect reports missing env config when unset.
    app.press("Connect MusicBrainz")?;
    app.wait_for("MusicBrainz OAuth is not configured (set MB_CLIENT_ID and MB_CLIENT_SECRET).")?;

    // Expanding ListenBrainz shows its User Token input.
    app.press("Connect ListenBrainz")?;
    app.wait_for("Validate & connect")?;
    app.wait_for("Get User Token on ListenBrainz ↗")?;

    app.press_key("Escape")?;
    app.wait_for_gone("MetaBrainz Accounts", std::time::Duration::from_secs(1))?;
    Ok(())
}
