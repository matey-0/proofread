use std::fs;
use std::path::Path;

use serde::{Deserialize, Serialize};

pub const WINDOW_STATE_FILE: &str = "window.json";
pub const MIN_WINDOW_WIDTH: f64 = 800.0;
pub const MIN_WINDOW_HEIGHT: f64 = 500.0;
pub const DEFAULT_WINDOW_WIDTH: f64 = 1200.0;
pub const DEFAULT_WINDOW_HEIGHT: f64 = 800.0;

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct WindowBounds {
    pub width: f64,
    pub height: f64,
}

impl Default for WindowBounds {
    fn default() -> Self {
        Self {
            width: DEFAULT_WINDOW_WIDTH,
            height: DEFAULT_WINDOW_HEIGHT,
        }
    }
}

/// Clamp restored window bounds into `[MIN, monitor_max]` so the window can
/// never open off-screen, larger than the display, or smaller than the minimum.
pub fn clamp_window_bounds(
    bounds: WindowBounds,
    max_width: Option<f64>,
    max_height: Option<f64>,
) -> WindowBounds {
    let raw_w = if bounds.width.is_finite() {
        bounds.width
    } else {
        DEFAULT_WINDOW_WIDTH
    };
    let raw_h = if bounds.height.is_finite() {
        bounds.height
    } else {
        DEFAULT_WINDOW_HEIGHT
    };
    let upper_w = max_width
        .filter(|value| value.is_finite() && *value >= MIN_WINDOW_WIDTH)
        .unwrap_or(f64::INFINITY);
    let upper_h = max_height
        .filter(|value| value.is_finite() && *value >= MIN_WINDOW_HEIGHT)
        .unwrap_or(f64::INFINITY);
    WindowBounds {
        width: raw_w.clamp(MIN_WINDOW_WIDTH, upper_w).round(),
        height: raw_h.clamp(MIN_WINDOW_HEIGHT, upper_h).round(),
    }
}

pub fn load_window_bounds(config_dir: &Path) -> Option<WindowBounds> {
    let path = config_dir.join(WINDOW_STATE_FILE);
    let text = fs::read_to_string(path).ok()?;
    let bounds: WindowBounds = serde_json::from_str(&text).ok()?;
    if bounds.width.is_finite()
        && bounds.height.is_finite()
        && bounds.width >= MIN_WINDOW_WIDTH
        && bounds.height >= MIN_WINDOW_HEIGHT
    {
        Some(bounds)
    } else {
        None
    }
}

pub fn save_window_bounds(config_dir: &Path, bounds: WindowBounds) -> Result<(), String> {
    let clamped = clamp_window_bounds(bounds, None, None);
    fs::create_dir_all(config_dir)
        .map_err(|error| format!("failed to create {}: {error}", config_dir.display()))?;
    let path = config_dir.join(WINDOW_STATE_FILE);
    let mut json = serde_json::to_string_pretty(&clamped)
        .map_err(|error| format!("failed to serialise window bounds: {error}"))?;
    json.push('\n');
    fs::write(&path, json).map_err(|error| format!("failed to write {}: {error}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_temp_dir;

    #[test]
    fn clamps_to_minimum_and_monitor_bounds() {
        let tiny = clamp_window_bounds(
            WindowBounds {
                width: 300.0,
                height: 200.0,
            },
            Some(1920.0),
            Some(1080.0),
        );
        assert_eq!(
            tiny,
            WindowBounds {
                width: MIN_WINDOW_WIDTH,
                height: MIN_WINDOW_HEIGHT,
            }
        );

        let huge = clamp_window_bounds(
            WindowBounds {
                width: 4000.0,
                height: 3000.0,
            },
            Some(1920.0),
            Some(1080.0),
        );
        assert_eq!(
            huge,
            WindowBounds {
                width: 1920.0,
                height: 1080.0,
            }
        );

        let nan = clamp_window_bounds(
            WindowBounds {
                width: f64::NAN,
                height: f64::INFINITY,
            },
            Some(1920.0),
            Some(1080.0),
        );
        assert_eq!(nan, WindowBounds::default());
    }

    #[test]
    fn save_and_load_roundtrip() {
        let dir = test_temp_dir("window-state");
        assert_eq!(load_window_bounds(&dir), None);

        let saved = WindowBounds {
            width: 1440.0,
            height: 920.0,
        };
        save_window_bounds(&dir, saved).unwrap();
        assert_eq!(load_window_bounds(&dir), Some(saved));
    }
}
