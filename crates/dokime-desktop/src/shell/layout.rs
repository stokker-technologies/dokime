// ***
//
// Dokime
//
// SPDX-License-Identifier: Apache-2.0
//
// ***

use crate::paths::ApplicationPaths;
use gpui_kit::*;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Layout {
    pub sidebar: f32,
    pub collapsed: bool,
    rect: Option<[f32; 4]>,
    maximized: bool,
}

impl Default for Layout {
    fn default() -> Self {
        Self {
            sidebar: 256.,
            collapsed: false,
            rect: None,
            maximized: false,
        }
    }
}
impl Layout {
    pub fn bounds(&self, cx: &App) -> WindowBounds {
        let bounds = self
            .rect
            .map(|[x, y, w, h]| Bounds::new(point(px(x), px(y)), size(px(w), px(h))))
            .filter(|bounds| cx.displays().iter().any(|display| display.bounds().intersects(bounds)))
            .unwrap_or_else(|| Bounds::centered(None, size(px(1200.), px(800.)), cx));
        // The app always opens maximized; the saved bounds are where it restores to.
        WindowBounds::Maximized(bounds)
    }

    pub fn save(&mut self, paths: &ApplicationPaths, window: &Window) {
        let bounds = window.window_bounds().get_bounds();
        self.rect = Some([bounds.origin.x.into(), bounds.origin.y.into(), bounds.size.width.into(), bounds.size.height.into()]);
        self.maximized = window.is_maximized();
        if let Err(error) = crate::settings_page::file::save(&paths.root, |s| s.window = self.clone()) {
            tracing::warn!(%error,"Save window position");
        }
    }
}
