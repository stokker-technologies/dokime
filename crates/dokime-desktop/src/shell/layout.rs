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

#[derive(Serialize, Deserialize)]
pub struct Layout {
    pub sidebar: f32,
    pub collapsed: bool,
    rect: Option<[f32; 4]>,
    maximized: bool,
}

impl Layout {
    pub fn load(paths: &ApplicationPaths) -> Self {
        std::fs::read(paths.root.join("window.json")).ok().and_then(|data| serde_json::from_slice(&data).ok()).unwrap_or(Self {
            sidebar: 256.,
            collapsed: false,
            rect: None,
            maximized: false,
        })
    }

    pub fn bounds(&self, cx: &App) -> WindowBounds {
        let bounds = self
            .rect
            .map(|[x, y, w, h]| Bounds::new(point(px(x), px(y)), size(px(w), px(h))))
            .filter(|bounds| cx.displays().iter().any(|display| display.bounds().intersects(bounds)))
            .unwrap_or_else(|| Bounds::centered(None, size(px(1200.), px(800.)), cx));
        if self.maximized { WindowBounds::Maximized(bounds) } else { WindowBounds::Windowed(bounds) }
    }

    pub fn save(&mut self, paths: &ApplicationPaths, window: &Window) {
        let bounds = window.window_bounds().get_bounds();
        self.rect = Some([bounds.origin.x.into(), bounds.origin.y.into(), bounds.size.width.into(), bounds.size.height.into()]);
        self.maximized = window.is_maximized();
        if let Ok(json) = serde_json::to_vec(self)
            && let Err(error) = std::fs::write(paths.root.join("window.json"), json)
        {
            tracing::warn!(%error,"Save window position");
        }
    }
}
