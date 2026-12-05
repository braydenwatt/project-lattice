use slint::{Image, Rgba8Pixel, SharedPixelBuffer};
use std::path::Path;

pub fn load(path: &Path) -> anyhow::Result<Image> {
    // The supplied .png paths contain JPEG bytes. Detect the format by signature.
    let rgba = image::load_from_memory(&std::fs::read(path)?)?.into_rgba8();
    let pixels = SharedPixelBuffer::<Rgba8Pixel>::clone_from_slice(
        rgba.as_raw(),
        rgba.width(),
        rgba.height(),
    );
    Ok(Image::from_rgba8(pixels))
}
