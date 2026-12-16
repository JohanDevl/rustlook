//! The look of Rustlook: the colors of Outlook, in light and in dark.
//!
//! Outlook's blue for what is selected, unread or pressed, its greys for the panes, and a
//! blue bar at the top of the window. The values follow Microsoft's Fluent 2 palette.

use gpui_kit::component::{Theme, ThemeMode, ThemeRegistry};
use gpui_kit::{App, px};
use rustlook_core::config;

const THEMES: &str = include_str!("../assets/theme.json");
const LIGHT: &str = "Rustlook Light";
const DARK: &str = "Rustlook Dark";

/// Installs the two themes and applies the one the settings ask for.
pub fn apply(theme: config::Theme, font_size: f32, cx: &mut App) {
    if let Err(error) = ThemeRegistry::global_mut(cx).load_themes_from_str(THEMES) {
        tracing::warn!(%error, "the theme of Rustlook could not be read");
    }
    let themes = ThemeRegistry::global(cx).themes();
    let (light, dark) = (themes.get(LIGHT).cloned(), themes.get(DARK).cloned());
    Theme::update(cx, |current| {
        current.font_size = px(font_size);
        // Outlook's corners are barely rounded.
        current.radius = px(4.);
        if let Some(light) = light {
            current.light_theme = light;
        }
        if let Some(dark) = dark {
            current.dark_theme = dark;
        }
    });
    match theme {
        config::Theme::System => Theme::sync_system_appearance(None, cx),
        config::Theme::Dark => Theme::change(ThemeMode::Dark, None, cx),
        config::Theme::Light => Theme::change(ThemeMode::Light, None, cx),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_theme_file_has_a_light_and_a_dark_theme_with_the_same_colors_set() {
        let themes: serde_json::Value = serde_json::from_str(THEMES).unwrap();
        let themes = themes["themes"].as_array().unwrap();
        let names: Vec<&str> = themes
            .iter()
            .map(|theme| theme["name"].as_str().unwrap())
            .collect();
        assert_eq!(names, [LIGHT, DARK]);
        let keys = |theme: &serde_json::Value| -> Vec<String> {
            theme["colors"]
                .as_object()
                .unwrap()
                .keys()
                .cloned()
                .collect()
        };
        assert_eq!(keys(&themes[0]), keys(&themes[1]));
        assert_eq!(themes[0]["mode"], "light");
        assert_eq!(themes[1]["mode"], "dark");
    }
}
