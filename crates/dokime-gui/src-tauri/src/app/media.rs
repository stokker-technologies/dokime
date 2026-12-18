/* ***
 *
 * Dokime
 *
 * SPDX-License-Identifier: Apache-2.0
 *
 * ***
 */

/* === Modules === */

/* === Re-Exports === */

/* === Imports === */

// Standard Library Imports
use std::path::Path;

// Third Party Imports
use tauri::{AppHandle, Manager, State, WebviewWindow};

// Local Imports
use super::content;
use super::desktop::{ArtifactSource, ensure_generation_token, ensure_main_window, ensure_private_directory};
use crate::connection::ConnectionSession;
use crate::rpc::protocol::FRAME_BYTES as DESKTOP_FRAME_BYTES;

/* === Constants === */

// Even an Incompressible RGBA PNG at This Edge Stays a Bounded IPC Reply.
const IMAGE_PREVIEW_EDGE: u32 = 960;
const IMAGE_DECODE_BYTES: u64 = 128 * 1024 * 1024;

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/// Download One Verified Image Artifact and Reply With Its PNG Thumbnail; Audio and Video Open in the System Player.
pub async fn desktop_media_thumbnail(
    window: WebviewWindow, state: State<'_, ConnectionSession>, app: AppHandle, generation: String, source: ArtifactSource,
) -> Result<tauri::ipc::Response, String> {
    ensure_main_window(&window)?;
    ensure_generation_token(&generation)?;
    if !matches!(source, ArtifactSource::Artifact { .. }) {
        return Err("Preview Media: Only Artifacts Have Thumbnails; Save or Open Reports and Evidence".into());
    }
    let lease = state.inner().lease(&generation).map_err(|error| format!("Native media preview lost its owning connection: {error:?}"))?;
    let directory = app.state::<crate::paths::ApplicationPaths>().cache().join("media");
    let private = directory.clone();
    tauri::async_runtime::spawn_blocking(move || ensure_private_directory(&private)).await.map_err(|error| error.to_string())??;
    // The Staged Original Leaves With This Folder When the Reply Is Built.
    let staging = tempfile::Builder::new().prefix("thumbnail-").tempdir_in(&directory).map_err(|error| error.to_string())?;
    let verified = content::fetch_verified(&lease, &source, &staging.path().join("source"), DESKTOP_FRAME_BYTES as usize)
        .await
        .map_err(|error| error.to_string())?;
    let png = tauri::async_runtime::spawn_blocking(move || thumbnail(&verified.path)).await.map_err(|error| error.to_string())??;
    Ok(tauri::ipc::Response::new(png))
}

#[cfg(feature = "testing")]
pub fn image_thumbnail(path: &Path) -> Result<Vec<u8>, String> {
    thumbnail(path)
}

/* === Private Functions === */

/// A PNG Within the Preview Edge, Decoded Under Fixed Limits; Files That Are Not Images Are Refused.
fn thumbnail(path: &Path) -> Result<Vec<u8>, String> {
    let mut reader =
        image::ImageReader::open(path).map_err(|error| error.to_string())?.with_guessed_format().map_err(|error| error.to_string())?;
    if reader.format().is_none() {
        return Err("Preview Media: Not an Image; Open It in the System Player".into());
    }
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(32_768);
    limits.max_image_height = Some(32_768);
    limits.max_alloc = Some(IMAGE_DECODE_BYTES);
    reader.limits(limits);
    let preview = reader.decode().map_err(|error| error.to_string())?.thumbnail(IMAGE_PREVIEW_EDGE, IMAGE_PREVIEW_EDGE);
    let mut png = std::io::Cursor::new(Vec::new());
    preview.write_to(&mut png, image::ImageFormat::Png).map_err(|error| error.to_string())?;
    Ok(png.into_inner())
}

/* === Entry Point === */
