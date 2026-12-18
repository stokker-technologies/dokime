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

// Third Party Imports

// Local Imports

use dokime_gui::testing::image_thumbnail;
/* === Constants === */

/* === Macros === */

/* === Type Aliases === */

/* === Structs === */

/* === Enums === */

/* === Traits === */

/* === Implementations === */

/* === Public Functions === */

/* === Private Functions === */

/* === Tests === */

#[test]
fn image_thumbnail_is_bounded_and_decodable() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("preview");
    image::RgbImage::new(2400, 1600).save_with_format(&path, image::ImageFormat::Png).unwrap();
    let image = image::load_from_memory_with_format(&image_thumbnail(&path).unwrap(), image::ImageFormat::Png).unwrap();
    assert_eq!((image.width(), image.height()), (960, 640));

    // Oversized Header Refuses Decode Before Allocating Its Pixel Buffer.
    let huge = image::RgbImage::new(1, 32_769);
    huge.save_with_format(&path, image::ImageFormat::Png).unwrap();
    assert!(image_thumbnail(&path).is_err());

    std::fs::write(&path, b"RIFF\x04\x00\x00\x00WAVE").unwrap();
    assert!(image_thumbnail(&path).is_err());
}
