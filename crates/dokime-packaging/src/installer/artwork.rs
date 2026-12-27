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
use image::{DynamicImage, ImageFormat, Rgb, RgbImage, imageops::FilterType};

// Local Imports
use super::Error;

/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

pub(super) fn sidebar(pack: &super::pack::ResolvedPack, path: &Path) -> Result<(), Error> {
    let color = pack.installer_sidebar_color().map_err(Error::Invalid)?;
    let bitmap = match pack.installer_sidebar_image() {
        Some((_, bytes)) => {
            let image = image::load_from_memory_with_format(bytes, ImageFormat::Png).map_err(image_error)?;
            let pixels = RgbImage::from_pixel(164, 314, Rgb(color));
            let mut background = DynamicImage::ImageRgb8(pixels);
            let image = image.resize_exact(164, 314, FilterType::Lanczos3);
            image::imageops::overlay(&mut background, &image, 0, 0);
            background.to_rgb8()
        }
        None => RgbImage::from_pixel(164, 314, Rgb(color)),
    };
    bitmap.save_with_format(path, ImageFormat::Bmp).map_err(image_error)
}

/* === Private Functions === */

fn image_error(error: image::ImageError) -> Error {
    Error::Invalid(error.to_string())
}

/* === Tests === */

#[cfg(all(test, target_os = "windows"))]
mod tests {
    use super::*;
    use crate::installer::windows::icon;
    use crate::organization::{ICON_SIZES, IconArtwork};

    #[test]
    fn application_icon_sizes() {
        let full = RgbImage::from_pixel(32, 32, Rgb([12, 34, 56]));
        let small = RgbImage::from_pixel(32, 32, Rgb([65, 43, 21]));
        let icon = icon(&IconArtwork {
            full: full.into(),
            small: Some(small.into()),
        })
        .unwrap();
        assert_eq!(icon.frames.len(), ICON_SIZES.len());
        assert_eq!(icon.group.len(), 6 + 14 * ICON_SIZES.len());
        for (index, (bytes, size)) in icon.frames.iter().zip(ICON_SIZES).enumerate() {
            let decoded = image::load_from_memory(bytes).unwrap();
            assert_eq!(decoded.color(), image::ColorType::Rgba8);
            let decoded = decoded.to_rgb8();
            assert_eq!(decoded.dimensions(), (size, size));
            let expected = if size <= 48 { [65, 43, 21] } else { [12, 34, 56] };
            assert!(decoded.pixels().all(|pixel| pixel.0 == expected));
            let entry = &icon.group[6 + index * 14..6 + (index + 1) * 14];
            assert_eq!(entry[0], size as u8);
            assert_eq!(u16::from_le_bytes(entry[12..14].try_into().unwrap()), (index + 1) as u16);
        }
    }
}
