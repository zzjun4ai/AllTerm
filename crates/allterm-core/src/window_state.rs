use crate::store::{write_atomic, Result};
use serde::{Deserialize, Serialize};
use std::path::Path;

/// Persisted window geometry in `state/window.json` (never synced to WebDAV).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct WindowState {
    pub schema_version: u32,
    pub x: Option<f32>,
    pub y: Option<f32>,
    pub width: f32,
    pub height: f32,
    pub maximized: bool,
}

impl Default for WindowState {
    fn default() -> Self {
        Self {
            schema_version: 1,
            x: None,
            y: None,
            width: 1360.0,
            height: 860.0,
            maximized: false,
        }
    }
}

impl WindowState {
    pub fn clamped(mut self) -> Self {
        self.width = self.width.clamp(800.0, 4096.0);
        self.height = self.height.clamp(560.0, 2560.0);
        if let Some(x) = self.x {
            if !x.is_finite() || !(-4096.0..=8192.0).contains(&x) {
                self.x = None;
            }
        }
        if let Some(y) = self.y {
            if !y.is_finite() || !(-2160.0..=4320.0).contains(&y) {
                self.y = None;
            }
        }
        self
    }

    pub fn load(path: &Path) -> Self {
        std::fs::read(path)
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Self>(&bytes).ok())
            .map(Self::clamped)
            .unwrap_or_default()
    }

    pub fn save(&self, path: &Path) -> Result<()> {
        let clean = self.clone().clamped();
        let bytes = serde_json::to_vec_pretty(&clean).map_err(|e| e.to_string())?;
        write_atomic(path, &bytes)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn window_state_roundtrips_and_clamps() {
        let tmp = tempfile::tempdir().unwrap();
        let path = tmp.path().join("window.json");
        let st = WindowState {
            schema_version: 1,
            x: Some(120.0),
            y: Some(80.0),
            width: 1440.0,
            height: 900.0,
            maximized: true,
        };
        st.save(&path).unwrap();
        let loaded = WindowState::load(&path);
        assert_eq!(loaded, st);

        let crazy = WindowState {
            width: 100.0,
            height: 99999.0,
            x: Some(f32::NAN),
            ..Default::default()
        }
        .clamped();
        assert_eq!(crazy.width, 800.0);
        assert_eq!(crazy.height, 2560.0);
        assert_eq!(crazy.x, None);
    }
}
