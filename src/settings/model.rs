//! What the Settings window shows: pages of rows, each bound to one config
//! key. Pure data plus the small maths the window needs.

use crate::config::{BarApps, BarEdge, BarHide, BarMonitors, BarShape, BarSpeed, Config, Dodge, FollowMode, Idle, PANELS, Shape, SortBy, with_panel};
use crate::layout::OPEN_WIDTH_MIN;
use crate::panels::PanelId;
use crate::window::hotkeys::Hotkey;

/// What to say about a tab besides its name.
fn panel_words(id: PanelId) -> &'static str {
    match id {
        PanelId::ScreenTime => "Off: nothing is counted. It never leaves your PC.",
        _ => "",
    }
}

const SEARCH_KEYS: &[(&str, &str)] = &[("alt+space", "Alt+Space"), ("ctrl+space", "Ctrl+Space"), ("off", "Off")];
const SHOT_KEYS: &[(&str, &str)] = &[("ctrl+printscreen", "Ctrl+Print Screen"), ("ctrl+shift+s", "Ctrl+Shift+S"), ("off", "Off")];

/// Which of `options` is in use; none when config.toml has other keys.
fn chosen_key(options: &'static [(&'static str, &'static str)], key: Hotkey) -> &'static str {
    options.iter().find(|(v, _)| key.is(v)).map_or("", |(v, _)| v)
}

pub enum Control {
    Toggle {
        table: &'static str,
        key: &'static str,
        get: fn(&Config) -> bool,
    },
    Choice {
        table: &'static str,
        key: &'static str,
        options: &'static [(&'static str, &'static str)],
        get: fn(&Config) -> &'static str,
    },
    Slider {
        table: &'static str,
        key: &'static str,
        min: f32,
        max: f32,
        step: f32,
        unit: &'static str,
        get: fn(&Config) -> f32,
    },
    /// One tab on or off (the top-level `panels` list).
    Panel(&'static str),
    /// Theme cards with colour swatches (top-level `theme`).
    Themes,
    /// Muted apps as chips; × unmutes.
    Muted,
    /// Data folder path and buttons.
    DataFolder,
    /// The version, whether there is a newer one, and a button.
    Updates,
    /// Calendars followed by their link, and how to add one.
    Calendars,
}

pub struct Row {
    pub label: &'static str,
    pub desc: &'static str,
    pub control: Control,
}

pub struct Page {
    pub title: &'static str,
    pub glyph: char,
    pub rows: Vec<Row>,
}

fn row(label: &'static str, desc: &'static str, control: Control) -> Row {
    Row { label, desc, control }
}

fn toggle(table: &'static str, key: &'static str, get: fn(&Config) -> bool) -> Control {
    Control::Toggle { table, key, get }
}

#[allow(clippy::too_many_arguments)]
fn slider(table: &'static str, key: &'static str, min: f32, max: f32, step: f32, unit: &'static str, get: fn(&Config) -> f32) -> Control {
    Control::Slider { table, key, min, max, step, unit, get }
}

pub fn pages() -> Vec<Page> {
    vec![
        Page {
            title: "General",
            glyph: '\u{E713}',
            rows: vec![
                row("Start with Windows", "Open PixelPerch when you sign in", toggle("general", "start_with_windows", |c| c.general.start_with_windows)),
                row("Look for updates", "On GitHub, every 10 minutes; they are installed when you say so", toggle("general", "updates", |c| c.general.updates)),
                row(
                    "Screen",
                    "Which monitor shows the island",
                    Control::Choice {
                        table: "general",
                        key: "follow",
                        options: &[("follow", "Follow mouse"), ("primary", "Main screen")],
                        get: |c| match c.general.follow {
                            FollowMode::Primary => "primary",
                            _ => "follow",
                        },
                    },
                ),
                row("Hide in fullscreen", "Games and videos get the whole screen", toggle("island", "hide_in_fullscreen", |c| c.island.hide_in_fullscreen)),
                row(
                    "Over maximised windows",
                    "Shrink to a thin line so it never covers tabs",
                    Control::Choice {
                        table: "island",
                        key: "dodge",
                        options: &[("slim", "Thin line"), ("off", "Keep pill")],
                        get: |c| if c.island.dodge == Dodge::Slim { "slim" } else { "off" },
                    },
                ),
                row(
                    "When nothing is playing",
                    "What the closed island shows",
                    Control::Choice {
                        table: "island",
                        key: "idle",
                        options: &[("clock", "Clock"), ("line", "Thin line"), ("pill", "Empty pill")],
                        get: |c| match c.island.idle {
                            Idle::Clock => "clock",
                            Idle::Line => "line",
                            Idle::Pill => "pill",
                        },
                    },
                ),
            ],
        },
        Page {
            title: "Appearance",
            glyph: '\u{E790}',
            rows: vec![
                row("Theme", "Colours of the island", Control::Themes),
                row(
                    "Shape",
                    "Hanging joins the top edge like a laptop notch",
                    Control::Choice {
                        table: "island",
                        key: "shape",
                        options: &[("hanging", "Hanging"), ("floating", "Floating")],
                        get: |c| if c.island.shape == Shape::Hanging { "hanging" } else { "floating" },
                    },
                ),
                row("Closed width", "", slider("island", "collapsed_w", 140.0, 320.0, 2.0, "", |c| c.island.collapsed_w)),
                row("Closed height", "", slider("island", "collapsed_h", 26.0, 44.0, 1.0, "", |c| c.island.collapsed_h)),
                row("Open width", "", slider("island", "expanded_w", OPEN_WIDTH_MIN, 800.0, 10.0, "", |c| c.island.expanded_w)),
                row("Open height", "", slider("island", "expanded_h", 200.0, 400.0, 10.0, "", |c| c.island.expanded_h)),
                row("Closed corners", "", slider("island", "radius_collapsed", 4.0, 22.0, 1.0, "", |c| c.island.radius_collapsed)),
                row("Open corners", "", slider("island", "radius_expanded", 12.0, 40.0, 1.0, "", |c| c.island.radius_expanded)),
                row("Gap from top", "Floating shape only", slider("island", "top_offset", 0.0, 24.0, 1.0, "", |c| c.island.top_offset)),
            ],
        },
        Page {
            title: "Behaviour",
            glyph: '\u{E916}',
            rows: vec![
                row(
                    "Open after hovering",
                    "How long the pointer rests before it opens",
                    slider("island", "hover_delay_ms", 0.0, 1000.0, 50.0, " ms", |c| c.island.hover_delay_ms as f32),
                ),
                row("Close after leaving", "", slider("island", "collapse_delay_ms", 100.0, 1500.0, 50.0, " ms", |c| c.island.collapse_delay_ms as f32)),
                row("Popup time", "How long volume, caps lock… popups stay", slider("popups", "duration_ms", 800.0, 5000.0, 100.0, " ms", |c| c.popups.duration_ms as f32)),
            ],
        },
        Page {
            title: "Popups",
            glyph: '\u{E7E7}',
            rows: vec![
                row("Volume", "", toggle("popups", "volume", |c| c.popups.volume)),
                row("Microphone mute", "", toggle("popups", "mic", |c| c.popups.mic)),
                row("Caps Lock", "", toggle("popups", "caps_lock", |c| c.popups.caps_lock)),
                row("Brightness", "", toggle("popups", "brightness", |c| c.popups.brightness)),
                row("Bluetooth devices", "", toggle("popups", "bluetooth", |c| c.popups.bluetooth)),
                row("Notifications", "New notifications drop down from the island", toggle("popups", "notifications", |c| c.popups.notifications)),
            ],
        },
        Page {
            title: "Taskbar",
            glyph: '\u{E75B}',
            rows: vec![
                row(
                    "Use PixelPerch's taskbar",
                    "Hides Windows' taskbar while on. Right-click the dock for Show Windows taskbar.",
                    toggle("taskbar", "enabled", |c| c.taskbar.enabled),
                ),
                row(
                    "Shape",
                    "Hang from the edge like the notch, or float above it",
                    Control::Choice {
                        table: "taskbar",
                        key: "shape",
                        options: &[("notch", "Notch"), ("island", "Island")],
                        get: |c| match c.taskbar.shape {
                            BarShape::Notch => "notch",
                            BarShape::Island => "island",
                        },
                    },
                ),
                row(
                    "Side",
                    "The dock sits in the middle of this edge",
                    Control::Choice {
                        table: "taskbar",
                        key: "edge",
                        options: &[("auto", "Same as Windows"), ("bottom", "Bottom"), ("left", "Left"), ("right", "Right"), ("top", "Top")],
                        get: |c| match c.taskbar.edge {
                            BarEdge::Auto => "auto",
                            BarEdge::Bottom => "bottom",
                            BarEdge::Left => "left",
                            BarEdge::Right => "right",
                            BarEdge::Top => "top",
                        },
                    },
                ),
                row("Auto-hide", "Push the pointer against the edge to bring the dock back", toggle("taskbar", "autohide", |c| c.taskbar.hiding() != BarHide::Off)),
                row(
                    "Hide the dock",
                    "With Auto-hide on",
                    Control::Choice {
                        table: "taskbar",
                        key: "hide",
                        options: &[("maximized", "Over maximised windows"), ("always", "Always")],
                        get: |c| match c.taskbar.hide {
                            BarHide::Always => "always",
                            BarHide::Maximized | BarHide::Off => "maximized",
                        },
                    },
                ),
                row(
                    "Screens",
                    "",
                    Control::Choice {
                        table: "taskbar",
                        key: "monitors",
                        options: &[("all", "Every screen"), ("primary", "Main screen")],
                        get: |c| match c.taskbar.monitors {
                            BarMonitors::All => "all",
                            BarMonitors::Primary => "primary",
                        },
                    },
                ),
                row(
                    "Apps on each screen",
                    "With more than one screen",
                    Control::Choice {
                        table: "taskbar",
                        key: "apps",
                        options: &[("all", "All apps"), ("screen", "Only that screen's")],
                        get: |c| match c.taskbar.apps {
                            BarApps::All => "all",
                            BarApps::Screen => "screen",
                        },
                    },
                ),
                row("Unread badges", "Counts an app's new notifications on its icon", toggle("taskbar", "badges", |c| c.taskbar.badges)),
                row(
                    "Own Start menu",
                    "From the Start button and the Windows key unless another app takes it; off opens Windows' own",
                    toggle("taskbar", "start_menu", |c| c.taskbar.start_menu),
                ),
                row("Microphone on the dock", "Shows when it's muted or in use; a click opens its settings", toggle("taskbar", "mic", |c| c.taskbar.mic)),
                row("Wi-Fi on the dock", "Shows network status; click opens Quick Settings", toggle("taskbar", "wifi", |c| c.taskbar.wifi)),
                row("Sound on the dock", "Shows volume; click opens Quick Settings, scroll adjusts volume", toggle("taskbar", "sound", |c| c.taskbar.sound)),
                row("Clock on the dock", "Shows time and date; click opens the calendar", toggle("taskbar", "clock", |c| c.taskbar.clock)),
                row("Show desktop", "A thin strip at the end of the dock", toggle("taskbar", "desktop", |c| c.taskbar.desktop)),
                row("Icon zoom", "Icons grow under the pointer", toggle("taskbar", "zoom", |c| c.taskbar.zoom)),
                row(
                    "Animation speed",
                    "How fast the dock moves",
                    Control::Choice {
                        table: "taskbar",
                        key: "speed",
                        options: &[("calm", "Calm"), ("normal", "Normal"), ("quick", "Quick")],
                        get: |c| match c.taskbar.speed {
                            BarSpeed::Calm => "calm",
                            BarSpeed::Normal => "normal",
                            BarSpeed::Quick => "quick",
                        },
                    },
                ),
                row("Size", "How thick the dock is", slider("taskbar", "height", 32.0, 72.0, 2.0, "", |c| c.taskbar.height_dip())),
                row("Icon size", "How large the app icons are", slider("taskbar", "icons", 100.0, 150.0, 10.0, "%", |c| c.taskbar.icons.clamp(100.0, 150.0))),
                row("Gap from edge", "Space between an island dock and the screen edge", slider("taskbar", "gap", 0.0, 24.0, 1.0, "", |c| c.taskbar.gap.clamp(0.0, 24.0))),
            ],
        },
        Page {
            title: "Tabs",
            glyph: '\u{E8A9}',
            rows: PANELS
                .iter()
                .filter_map(|name| PanelId::from_config_name(name).map(|id| row(id.title(), panel_words(id), Control::Panel(name))))
                .chain([
                    row(
                        "Search key",
                        "Opens the Search tab from any app",
                        Control::Choice { table: "search", key: "key", options: SEARCH_KEYS, get: |c| chosen_key(SEARCH_KEYS, c.search.key) },
                    ),
                    row(
                        "Screenshot key",
                        "Pick an area or a window, from any app",
                        Control::Choice { table: "screenshots", key: "key", options: SHOT_KEYS, get: |c| chosen_key(SHOT_KEYS, c.screenshots.key) },
                    ),
                    row("Copy screenshots", "Ready to paste; each one is kept in the data folder too", toggle("screenshots", "copy", |c| c.screenshots.copy)),
                    row("Preview files with Space", "In Explorer and on the desktop; arrow keys go on, Space or Esc closes", toggle("preview", "enabled", |c| c.preview.enabled)),
                    row("New wallpaper every day", "From the section you switch \"Daily\" on for in the Wallpapers tab", toggle("wallpapers", "daily", |c| c.wallpapers.daily)),
                    row(
                        "Temperature",
                        "For the weather in the Widgets tab",
                        Control::Choice {
                            table: "widgets", key: "units", options: &[("auto", "Auto"), ("celsius", "°C"), ("fahrenheit", "°F")], get: |c| c.widgets.units.name()
                        },
                    ),
                    row("Task Manager rows", "Apps listed in the Task Manager tab", slider("taskmgr", "rows", 4.0, 12.0, 1.0, "", |c| c.taskmgr.rows as f32)),
                    row(
                        "Task Manager order",
                        "",
                        Control::Choice {
                            table: "taskmgr",
                            key: "sort",
                            options: &[("cpu", "CPU"), ("memory", "Memory")],
                            get: |c| if c.taskmgr.sort == SortBy::Memory { "memory" } else { "cpu" },
                        },
                    ),
                ])
                .collect(),
        },
        Page {
            title: "Music",
            glyph: '\u{E8D6}',
            rows: vec![
                row("Synced lyrics", "Fetched from LRCLIB using only the song title and artist", toggle("music", "lyrics", |c| c.music.lyrics)),
                row("Island in the music's colour", "While something plays", toggle("music", "tint", |c| c.music.tint)),
            ],
        },
        Page {
            title: "Calendar",
            glyph: '\u{E787}',
            rows: vec![
                row("Your calendars", "Google Calendar, Outlook or Todoist, by their secret link", Control::Calendars),
                row("A note before events", "On the island, 10 minutes before each one starts", toggle("calendar", "notes", |c| c.calendar.notes)),
            ],
        },
        Page {
            title: "Clipboard",
            glyph: '\u{E77F}',
            rows: vec![
                row("Clipboard history", "Keep what you copy", toggle("clipboard", "enabled", |c| c.clipboard.enabled)),
                row("Paste on click", "Clicking an item also pastes it where you were typing", toggle("clipboard", "paste_on_click", |c| c.clipboard.paste_on_click)),
                row("Keep password copies", "Hidden on screen and encrypted for your Windows account", toggle("clipboard", "capture_private", |c| c.clipboard.capture_private)),
                row("Items to keep", "Pinned items are always kept", slider("clipboard", "max_items", 20.0, 500.0, 10.0, "", |c| c.clipboard.max_items as f32)),
            ],
        },
        Page {
            title: "Notifications",
            glyph: '\u{EA8F}',
            rows: vec![
                row("Show notifications", "Mirror Windows notifications in the island", toggle("notifications", "enabled", |c| c.notifications.enabled)),
                row("Muted apps", "These never pop up", Control::Muted),
            ],
        },
        Page {
            title: "Data & about",
            glyph: '\u{E946}',
            rows: vec![row("Data folder", "Settings and clipboard history live here", Control::DataFolder), row("Updates", "", Control::Updates)],
        },
    ]
}

/// The `panels` list after switching `name` on or off; switched-on tabs go
/// back to their usual place relative to the others.
pub fn toggle_panel(current: &[String], name: &str, on: bool) -> Vec<String> {
    if on { with_panel(current, name) } else { current.iter().filter(|p| p.as_str() != name).cloned().collect() }
}

/// The slider value under `frac` (0..=1 along the track), snapped to `step`.
pub fn slider_value(frac: f32, min: f32, max: f32, step: f32) -> f32 {
    let v = min + frac.clamp(0.0, 1.0) * (max - min);
    ((v - min) / step).round() * step + min
}

/// A slider value as TOML: whole numbers without a decimal point where the
/// config field is an integer.
pub fn slider_toml(v: f32, step: f32) -> String {
    if step >= 1.0 && v.fract() == 0.0 { format!("{}", v as i64) } else { format!("{v:.1}") }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::settings::edit::{set_value, toml_string};

    #[test]
    fn every_row_writes_a_key_the_config_accepts() {
        let c = Config::default();
        for page in pages() {
            for r in page.rows {
                let (table, key, value) = match r.control {
                    Control::Toggle { table, key, get } => (table, key, get(&c).to_string()),
                    Control::Choice { table, key, get, .. } => (table, key, toml_string(get(&c))),
                    Control::Slider { table, key, step, get, .. } => (table, key, slider_toml(get(&c), step)),
                    _ => continue,
                };
                let text = set_value("", table, key, &value);
                let parsed = crate::config::parse(&text);
                assert!(parsed.is_ok(), "{table}.{key} = {value}: {:?}", parsed.err());
                assert_eq!(parsed.unwrap(), c, "{table}.{key} default must round-trip");
            }
        }
    }

    #[test]
    fn taskbar_page_edits_the_taskbar_section() {
        let page = pages().into_iter().find(|p| p.title == "Taskbar").expect("Taskbar page");
        let keys: Vec<&str> = page
            .rows
            .iter()
            .filter_map(|r| match r.control {
                Control::Toggle { table: "taskbar", key, .. } | Control::Choice { table: "taskbar", key, .. } | Control::Slider { table: "taskbar", key, .. } => Some(key),
                _ => None,
            })
            .collect();
        assert_eq!(
            keys,
            [
                "enabled",
                "shape",
                "edge",
                "autohide",
                "hide",
                "monitors",
                "apps",
                "badges",
                "start_menu",
                "mic",
                "wifi",
                "sound",
                "clock",
                "desktop",
                "zoom",
                "speed",
                "height",
                "icons",
                "gap"
            ]
        );
    }

    #[test]
    fn choice_options_are_valid_values() {
        for page in pages() {
            for r in page.rows {
                if let Control::Choice { table, key, options, .. } = r.control {
                    for (v, _) in options {
                        assert!(crate::config::parse(&set_value("", table, key, &toml_string(v))).is_ok(), "{table}.{key} = {v}");
                    }
                }
            }
        }
    }

    #[test]
    fn panels_switch_back_on_in_their_usual_place() {
        let cur = ["music", "clipboard"].map(String::from);
        assert_eq!(toggle_panel(&cur, "taskmgr", true), ["music", "taskmgr", "clipboard"]);
        assert_eq!(toggle_panel(&cur, "music", false), ["clipboard"]);
        assert_eq!(toggle_panel(&cur, "music", true), ["music", "clipboard"]);
    }

    #[test]
    fn slider_snaps_to_its_step() {
        assert_eq!(slider_value(0.0, 0.0, 1000.0, 50.0), 0.0);
        assert_eq!(slider_value(0.26, 0.0, 1000.0, 50.0), 250.0);
        assert_eq!(slider_value(2.0, 4.0, 12.0, 1.0), 12.0);
        assert_eq!(slider_toml(250.0, 50.0), "250");
    }
}
