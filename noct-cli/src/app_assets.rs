use image::codecs::png::{CompressionType, FilterType as PngFilterType, PngEncoder};
use image::imageops::{self, FilterType};
use image::{DynamicImage, ImageEncoder, ImageFormat, RgbaImage};
use std::io::Cursor;
use std::path::{Component, Path};

const DEFAULT_ICON: &[u8] = include_bytes!("../assets/app-icons/noctivue.png");
const DEFAULT_ASSETS: &[(&str, &[u8])] = &[
    (
        "app-icons/noctivue.png",
        include_bytes!("../assets/app-icons/noctivue.png"),
    ),
    (
        "app-icons/android/res/mipmap-anydpi-v26/ic_launcher.xml",
        include_bytes!("../assets/app-icons/android/res/mipmap-anydpi-v26/ic_launcher.xml"),
    ),
    (
        "app-icons/android/res/mipmap-anydpi-v26/ic_launcher_round.xml",
        include_bytes!("../assets/app-icons/android/res/mipmap-anydpi-v26/ic_launcher_round.xml"),
    ),
    (
        "app-icons/android/res/values/colors.xml",
        include_bytes!("../assets/app-icons/android/res/values/colors.xml"),
    ),
    (
        "app-icons/android/res/mipmap-ldpi/ic_launcher.png",
        include_bytes!("../assets/app-icons/android/res/mipmap-ldpi/ic_launcher.png"),
    ),
    (
        "app-icons/android/res/mipmap-ldpi/ic_launcher_round.png",
        include_bytes!("../assets/app-icons/android/res/mipmap-ldpi/ic_launcher_round.png"),
    ),
    (
        "app-icons/android/res/mipmap-ldpi/ic_launcher_foreground.png",
        include_bytes!("../assets/app-icons/android/res/mipmap-ldpi/ic_launcher_foreground.png"),
    ),
    (
        "app-icons/android/res/mipmap-mdpi/ic_launcher.png",
        include_bytes!("../assets/app-icons/android/res/mipmap-mdpi/ic_launcher.png"),
    ),
    (
        "app-icons/android/res/mipmap-mdpi/ic_launcher_round.png",
        include_bytes!("../assets/app-icons/android/res/mipmap-mdpi/ic_launcher_round.png"),
    ),
    (
        "app-icons/android/res/mipmap-mdpi/ic_launcher_foreground.png",
        include_bytes!("../assets/app-icons/android/res/mipmap-mdpi/ic_launcher_foreground.png"),
    ),
    (
        "app-icons/android/res/mipmap-hdpi/ic_launcher.png",
        include_bytes!("../assets/app-icons/android/res/mipmap-hdpi/ic_launcher.png"),
    ),
    (
        "app-icons/android/res/mipmap-hdpi/ic_launcher_round.png",
        include_bytes!("../assets/app-icons/android/res/mipmap-hdpi/ic_launcher_round.png"),
    ),
    (
        "app-icons/android/res/mipmap-hdpi/ic_launcher_foreground.png",
        include_bytes!("../assets/app-icons/android/res/mipmap-hdpi/ic_launcher_foreground.png"),
    ),
    (
        "app-icons/android/res/mipmap-xhdpi/ic_launcher.png",
        include_bytes!("../assets/app-icons/android/res/mipmap-xhdpi/ic_launcher.png"),
    ),
    (
        "app-icons/android/res/mipmap-xhdpi/ic_launcher_round.png",
        include_bytes!("../assets/app-icons/android/res/mipmap-xhdpi/ic_launcher_round.png"),
    ),
    (
        "app-icons/android/res/mipmap-xhdpi/ic_launcher_foreground.png",
        include_bytes!("../assets/app-icons/android/res/mipmap-xhdpi/ic_launcher_foreground.png"),
    ),
    (
        "app-icons/android/res/mipmap-xxhdpi/ic_launcher.png",
        include_bytes!("../assets/app-icons/android/res/mipmap-xxhdpi/ic_launcher.png"),
    ),
    (
        "app-icons/android/res/mipmap-xxhdpi/ic_launcher_round.png",
        include_bytes!("../assets/app-icons/android/res/mipmap-xxhdpi/ic_launcher_round.png"),
    ),
    (
        "app-icons/android/res/mipmap-xxhdpi/ic_launcher_foreground.png",
        include_bytes!("../assets/app-icons/android/res/mipmap-xxhdpi/ic_launcher_foreground.png"),
    ),
    (
        "app-icons/android/res/mipmap-xxxhdpi/ic_launcher.png",
        include_bytes!("../assets/app-icons/android/res/mipmap-xxxhdpi/ic_launcher.png"),
    ),
    (
        "app-icons/android/res/mipmap-xxxhdpi/ic_launcher_round.png",
        include_bytes!("../assets/app-icons/android/res/mipmap-xxxhdpi/ic_launcher_round.png"),
    ),
    (
        "app-icons/android/res/mipmap-xxxhdpi/ic_launcher_foreground.png",
        include_bytes!("../assets/app-icons/android/res/mipmap-xxxhdpi/ic_launcher_foreground.png"),
    ),
    (
        "app-icons/web/favicon-16x16.png",
        include_bytes!("../assets/app-icons/web/favicon-16x16.png"),
    ),
    (
        "app-icons/web/favicon-32x32.png",
        include_bytes!("../assets/app-icons/web/favicon-32x32.png"),
    ),
    (
        "app-icons/web/favicon-48x48.png",
        include_bytes!("../assets/app-icons/web/favicon-48x48.png"),
    ),
    (
        "app-icons/web/apple-touch-icon.png",
        include_bytes!("../assets/app-icons/web/apple-touch-icon.png"),
    ),
    (
        "app-icons/web/icons/icon-192.png",
        include_bytes!("../assets/app-icons/web/icons/icon-192.png"),
    ),
    (
        "app-icons/web/icons/icon-512.png",
        include_bytes!("../assets/app-icons/web/icons/icon-512.png"),
    ),
    (
        "app-icons/web/favicon.ico",
        include_bytes!("../assets/app-icons/web/favicon.ico"),
    ),
    (
        "app-icons/web/manifest.webmanifest",
        include_bytes!("../assets/app-icons/web/manifest.webmanifest"),
    ),
    (
        "app-icons/windows/noctivue.ico",
        include_bytes!("../assets/app-icons/windows/noctivue.ico"),
    ),
];
const WEB_MANIFEST: &str = r##"{
  "name": "Noctivue",
  "short_name": "Noctivue",
  "start_url": ".",
  "display": "standalone",
  "background_color": "#20252e",
  "theme_color": "#20252e",
  "icons": [
    { "src": "icons/icon-192.png", "sizes": "192x192", "type": "image/png" },
    { "src": "icons/icon-512.png", "sizes": "512x512", "type": "image/png" }
  ]
}
"##;
const DEFAULT_GUI_FONT: &[u8] =
    include_bytes!("../../assets/gui/fonts/built-in/inter/Inter[opsz,wght].ttf");
const DEFAULT_GUI_FONT_PATH: &str = "gui/fonts/built-in/inter/Inter[opsz,wght].ttf";

const ANDROID_ADAPTIVE_ICON: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<adaptive-icon xmlns:android="http://schemas.android.com/apk/res/android">
    <background android:drawable="@color/noctivue_launcher_background" />
    <foreground android:drawable="@mipmap/ic_launcher_foreground" />
</adaptive-icon>
"#;

const ANDROID_COLORS: &str = r#"<?xml version="1.0" encoding="utf-8"?>
<resources>
    <color name="noctivue_launcher_background">#20252E</color>
</resources>
"#;

const DENSITIES: [(&str, u32, u32, u32); 6] = [
    ("ldpi", 36, 81, 54),
    ("mdpi", 48, 108, 72),
    ("hdpi", 72, 162, 108),
    ("xhdpi", 96, 216, 144),
    ("xxhdpi", 144, 324, 216),
    ("xxxhdpi", 192, 432, 288),
];

pub fn generate_icon_assets(project_root: &Path, output_assets: &Path) -> Result<usize, String> {
    let source = read_project_icon(project_root)?;
    if source.as_slice() == DEFAULT_ICON {
        let mut written = 0;
        for (path, contents) in DEFAULT_ASSETS {
            written += write_asset(output_assets, path, contents)?;
        }
        return Ok(written);
    }
    let decoded = image::load_from_memory_with_format(&source, ImageFormat::Png)
        .map_err(|error| format!("cannot decode the Noctivue app icon PNG: {error}"))?
        .to_rgba8();
    let (width, height) = decoded.dimensions();
    if width == 0 || height == 0 || width > 4096 || height > 4096 {
        return Err(format!(
            "app icon dimensions {width}x{height} are invalid; expected 1–4096 pixels per side"
        ));
    }

    let mut written = 0;
    written += write_asset(output_assets, "app-icons/noctivue.png", &source)?;

    for (density, legacy_size, adaptive_size, logo_size) in DENSITIES {
        let directory = format!("app-icons/android/res/mipmap-{density}");
        let launcher = resize_to_fill(&decoded, legacy_size, legacy_size);
        written += write_png(
            output_assets,
            &format!("{directory}/ic_launcher.png"),
            &launcher,
        )?;
        written += write_png(
            output_assets,
            &format!("{directory}/ic_launcher_round.png"),
            &launcher,
        )?;

        let mut foreground = RgbaImage::new(adaptive_size, adaptive_size);
        let logo = resize_to_fill(&decoded, logo_size, logo_size);
        let offset = i64::from(adaptive_size - logo_size) / 2;
        imageops::overlay(&mut foreground, &logo, offset, offset);
        written += write_png(
            output_assets,
            &format!("{directory}/ic_launcher_foreground.png"),
            &foreground,
        )?;
    }

    written += write_asset(
        output_assets,
        "app-icons/android/res/mipmap-anydpi-v26/ic_launcher.xml",
        ANDROID_ADAPTIVE_ICON.as_bytes(),
    )?;
    written += write_asset(
        output_assets,
        "app-icons/android/res/mipmap-anydpi-v26/ic_launcher_round.xml",
        ANDROID_ADAPTIVE_ICON.as_bytes(),
    )?;
    written += write_asset(
        output_assets,
        "app-icons/android/res/values/colors.xml",
        ANDROID_COLORS.as_bytes(),
    )?;

    for size in [16, 32, 48] {
        let icon = resize_to_fill(&decoded, size, size);
        written += write_png(
            output_assets,
            &format!("app-icons/web/favicon-{size}x{size}.png"),
            &icon,
        )?;
    }

    for (size, filename) in [
        (180, "apple-touch-icon.png"),
        (192, "icons/icon-192.png"),
        (512, "icons/icon-512.png"),
    ] {
        let mut canvas = RgbaImage::from_pixel(size, size, image::Rgba([32, 37, 46, 255]));
        let logo_size = (size as f32 * 0.78).round() as u32;
        let logo = resize_to_fill(&decoded, logo_size, logo_size);
        let offset = i64::from(size - logo_size) / 2;
        imageops::overlay(&mut canvas, &logo, offset, offset);
        written += write_png(output_assets, &format!("app-icons/web/{filename}"), &canvas)?;
    }

    let ico = encode_ico(&decoded, &[16, 24, 32, 48, 64, 128, 256])?;
    written += write_asset(output_assets, "app-icons/web/favicon.ico", &ico)?;
    written += write_asset(
        output_assets,
        "app-icons/web/manifest.webmanifest",
        WEB_MANIFEST.as_bytes(),
    )?;
    written += write_asset(output_assets, "app-icons/windows/noctivue.ico", &ico)?;
    Ok(written)
}

pub fn generate_android_runtime_assets(
    project_root: &Path,
    output_assets: &Path,
) -> Result<usize, String> {
    let project_font = project_root.join("assets").join(DEFAULT_GUI_FONT_PATH);
    if project_font.is_file() {
        return Ok(0);
    }
    write_asset(output_assets, DEFAULT_GUI_FONT_PATH, DEFAULT_GUI_FONT)
}

fn read_project_icon(project_root: &Path) -> Result<Vec<u8>, String> {
    let assets = project_root.join("assets");
    let icon_dir = assets.join("app-icons");
    let icon = icon_dir.join("noctivue.png");
    for (path, description) in [
        (assets.as_path(), "assets directory"),
        (icon_dir.as_path(), "app icon directory"),
    ] {
        match std::fs::symlink_metadata(path) {
            Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_dir() => {
                return Err(format!(
                    "{description} {} must be a real directory",
                    path.display()
                ));
            }
            Ok(_) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                return Ok(DEFAULT_ICON.to_vec());
            }
            Err(error) => {
                return Err(format!("cannot inspect {}: {error}", path.display()));
            }
        }
    }
    match std::fs::symlink_metadata(&icon) {
        Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_file() => Err(format!(
            "app icon {} must be a regular PNG file",
            icon.display()
        )),
        Ok(_) => std::fs::read(&icon)
            .map_err(|error| format!("cannot read app icon {}: {error}", icon.display())),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(DEFAULT_ICON.to_vec()),
        Err(error) => Err(format!(
            "cannot inspect app icon {}: {error}",
            icon.display()
        )),
    }
}

fn write_png(root: &Path, relative: &str, image: &RgbaImage) -> Result<usize, String> {
    let mut output = Cursor::new(Vec::new());
    PngEncoder::new_with_quality(&mut output, CompressionType::Fast, PngFilterType::Sub)
        .write_image(
            image.as_raw(),
            image.width(),
            image.height(),
            image::ExtendedColorType::Rgba8,
        )
        .map_err(|error| format!("cannot encode app icon `{relative}`: {error}"))?;
    write_asset(root, relative, &output.into_inner())
}

fn resize_to_fill(source: &RgbaImage, width: u32, height: u32) -> RgbaImage {
    DynamicImage::ImageRgba8(source.clone())
        .resize_to_fill(width, height, FilterType::Triangle)
        .to_rgba8()
}

fn write_asset(root: &Path, relative: &str, contents: &[u8]) -> Result<usize, String> {
    let relative_path = Path::new(relative);
    if relative_path
        .components()
        .any(|component| !matches!(component, Component::Normal(_)))
    {
        return Err(format!("invalid generated app asset path `{relative}`"));
    }
    ensure_directory(root)?;
    let mut directory = root.to_path_buf();
    for component in relative_path
        .parent()
        .into_iter()
        .flat_map(Path::components)
    {
        directory.push(component);
        ensure_directory(&directory)?;
    }
    let path = root.join(relative_path);
    match std::fs::symlink_metadata(&path) {
        Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_file() => {
            return Err(format!(
                "generated app asset destination {} must be a regular file",
                path.display()
            ));
        }
        Ok(_) => {}
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
        Err(error) => {
            return Err(format!(
                "cannot inspect app asset {}: {error}",
                path.display()
            ))
        }
    }
    std::fs::write(&path, contents)
        .map_err(|error| format!("cannot write app asset {}: {error}", path.display()))?;
    Ok(1)
}

fn ensure_directory(path: &Path) -> Result<(), String> {
    match std::fs::symlink_metadata(path) {
        Ok(metadata) if metadata.file_type().is_symlink() || !metadata.is_dir() => Err(format!(
            "app asset output directory {} must be a real directory",
            path.display()
        )),
        Ok(_) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
            if let Some(parent) = path.parent() {
                ensure_directory(parent)?;
            }
            std::fs::create_dir(path).map_err(|error| {
                format!(
                    "cannot create app asset directory {}: {error}",
                    path.display()
                )
            })
        }
        Err(error) => Err(format!(
            "cannot inspect app asset directory {}: {error}",
            path.display()
        )),
    }
}

fn encode_ico(source: &RgbaImage, sizes: &[u32]) -> Result<Vec<u8>, String> {
    let mut images = Vec::with_capacity(sizes.len());
    for size in sizes {
        let resized = resize_to_fill(source, *size, *size);
        let mut png = Cursor::new(Vec::new());
        PngEncoder::new_with_quality(&mut png, CompressionType::Fast, PngFilterType::Sub)
            .write_image(
                resized.as_raw(),
                resized.width(),
                resized.height(),
                image::ExtendedColorType::Rgba8,
            )
            .map_err(|error| format!("cannot encode {size}px Windows icon: {error}"))?;
        images.push((*size, png.into_inner()));
    }

    let mut ico = Vec::new();
    ico.extend_from_slice(&0u16.to_le_bytes());
    ico.extend_from_slice(&1u16.to_le_bytes());
    ico.extend_from_slice(&(images.len() as u16).to_le_bytes());
    let mut offset = 6 + images.len() * 16;
    for (size, png) in &images {
        ico.push(if *size == 256 { 0 } else { *size as u8 });
        ico.push(if *size == 256 { 0 } else { *size as u8 });
        ico.extend_from_slice(&[0, 0]);
        ico.extend_from_slice(&1u16.to_le_bytes());
        ico.extend_from_slice(&32u16.to_le_bytes());
        ico.extend_from_slice(&(png.len() as u32).to_le_bytes());
        ico.extend_from_slice(&(offset as u32).to_le_bytes());
        offset += png.len();
    }
    for (_, png) in images {
        ico.extend_from_slice(&png);
    }
    Ok(ico)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static NEXT_ID: AtomicU64 = AtomicU64::new(0);

    #[test]
    fn generates_default_icon_variants_for_supported_targets() {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let root =
            std::env::temp_dir().join(format!("noctivue-app-icons-{}-{id}", std::process::id()));
        let assets = root.join("assets");
        let count = generate_icon_assets(&root, &assets).expect("generate app icons");
        assert_eq!(count, 31);
        assert_eq!(DEFAULT_ASSETS[0].1, DEFAULT_ICON);

        for (relative, size) in [
            ("app-icons/android/res/mipmap-mdpi/ic_launcher.png", 48),
            ("app-icons/android/res/mipmap-xxxhdpi/ic_launcher.png", 192),
            (
                "app-icons/android/res/mipmap-mdpi/ic_launcher_foreground.png",
                108,
            ),
            ("app-icons/web/favicon-32x32.png", 32),
            ("app-icons/web/apple-touch-icon.png", 180),
            ("app-icons/web/icons/icon-512.png", 512),
        ] {
            assert_eq!(
                image::image_dimensions(assets.join(relative)).unwrap(),
                (size, size),
                "incorrect generated dimensions for {relative}"
            );
        }
        let ico = std::fs::read(assets.join("app-icons/windows/noctivue.ico")).unwrap();
        assert_eq!(&ico[..4], &[0, 0, 1, 0]);
        assert_eq!(u16::from_le_bytes([ico[4], ico[5]]), 7);
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn uses_a_project_icon_source_when_present() {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "noctivue-custom-app-icon-{}-{id}",
            std::process::id()
        ));
        let icon_dir = root.join("assets").join("app-icons");
        std::fs::create_dir_all(&icon_dir).unwrap();
        let custom = RgbaImage::from_pixel(32, 32, image::Rgba([10, 20, 30, 255]));
        DynamicImage::ImageRgba8(custom)
            .save_with_format(icon_dir.join("noctivue.png"), ImageFormat::Png)
            .unwrap();
        let output = root.join("dist").join("assets");
        generate_icon_assets(&root, &output).expect("generate custom app icons");
        let generated = image::open(output.join("app-icons/noctivue.png"))
            .unwrap()
            .to_rgba8();
        assert_eq!(generated.get_pixel(10, 10), &image::Rgba([10, 20, 30, 255]));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn packages_default_gui_font_unless_project_provides_one() {
        let id = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "noctivue-android-runtime-assets-{}-{id}",
            std::process::id()
        ));
        let output = root.join("generated");
        assert_eq!(generate_android_runtime_assets(&root, &output).unwrap(), 1);
        assert_eq!(
            std::fs::read(output.join(DEFAULT_GUI_FONT_PATH)).unwrap(),
            DEFAULT_GUI_FONT
        );

        let custom_font = root.join("assets").join(DEFAULT_GUI_FONT_PATH);
        std::fs::create_dir_all(custom_font.parent().unwrap()).unwrap();
        std::fs::write(&custom_font, b"project font").unwrap();
        assert_eq!(generate_android_runtime_assets(&root, &output).unwrap(), 0);
        std::fs::remove_dir_all(root).unwrap();
    }
}
