//! Properties of the scene catalog's rendering that hold on every platform without a reference
//! image: rendering is repeatable, translating a scene translates its pixels, cached views paint
//! like uncached ones, and filling the sprite atlas doesn't change what is drawn after it.
//!
//! On a mismatch, the two images and a difference image are written to the test's temporary
//! directory, which the failure message names.

use std::path::PathBuf;

use anyhow::Result;
use gpui::{point, px};
use gpui_visual_tests::{
    Backdrop, RenderOptions, ScaleFactor, SceneRenderer, SceneSpec, Variant, ViewCaching,
    atlas_filler, catalog,
    compare::{ChannelTolerance, Comparison, PixelDifference, compare_images},
};
use image::RgbaImage;

/// How much a channel may differ between a scene and the same scene translated. Gradient
/// dithering depends on a pixel's position in the window, and path rasterization on the
/// precision of the path's coordinates, so both change slightly when a scene moves.
const TRANSLATION_TOLERANCE: u8 = 2;

const VARIANT: Variant = Variant {
    scale: ScaleFactor(1.5),
    backdrop: Backdrop::Light,
};

#[test]
fn rendering_a_scene_twice_gives_identical_images() -> Result<()> {
    let mut renderer = SceneRenderer::new()?;
    let mut mismatches = Vec::new();
    for scene in catalog() {
        let first = renderer.render(&scene, VARIANT)?;
        let second = renderer.render(&scene, VARIANT)?;
        for (first, second) in first.iter().zip(&second) {
            mismatches.extend(compare(
                &first.file_stem,
                "again",
                &first.image,
                &second.image,
                0,
            ));
        }
    }
    report(mismatches)
}

#[test]
fn translating_a_scene_translates_its_pixels() -> Result<()> {
    let mut renderer = SceneRenderer::new()?;
    let mut mismatches = Vec::new();
    // Four logical pixels are a whole number of device pixels at every scale factor, so the
    // translation doesn't change how anything is snapped to the pixel grid.
    let offset = point(px(4.), px(4.));
    for scale in [
        ScaleFactor(1.),
        ScaleFactor(1.25),
        ScaleFactor(1.5),
        ScaleFactor(2.),
    ] {
        let variant = Variant {
            scale,
            backdrop: Backdrop::Light,
        };
        let device_offset = (4. * scale.0) as u32;
        for scene in catalog() {
            let placed = renderer.render(&scene, variant)?;
            let translated = renderer.render_with(
                &scene,
                variant,
                RenderOptions {
                    offset,
                    caching: ViewCaching::Uncached,
                },
            )?;
            for (placed, translated) in placed.iter().zip(&translated) {
                let (width, height) = placed.image.dimensions();
                let translated = image::imageops::crop_imm(
                    &translated.image,
                    device_offset,
                    device_offset,
                    width,
                    height,
                )
                .to_image();
                mismatches.extend(compare(
                    &placed.file_stem,
                    "translated",
                    &placed.image,
                    &translated,
                    TRANSLATION_TOLERANCE,
                ));
            }
        }
    }
    report(mismatches)
}

#[test]
fn cached_views_paint_like_uncached_views() -> Result<()> {
    let mut renderer = SceneRenderer::new()?;
    let mut mismatches = Vec::new();
    for scene in catalog() {
        let uncached = renderer.render(&scene, VARIANT)?;
        let cached = renderer.render_with(
            &scene,
            VARIANT,
            RenderOptions {
                offset: point(px(0.), px(0.)),
                caching: ViewCaching::Cached,
            },
        )?;
        for (uncached, cached) in uncached.iter().zip(&cached) {
            mismatches.extend(compare(
                &uncached.file_stem,
                "cached",
                &uncached.image,
                &cached.image,
                0,
            ));
        }
    }
    report(mismatches)
}

#[test]
fn filling_the_atlas_does_not_change_later_frames() -> Result<()> {
    let mut renderer = SceneRenderer::new()?;
    let mut mismatches = Vec::new();
    let scenes = catalog();
    let fillers = [atlas_filler(0), atlas_filler(1), atlas_filler(2)];
    for name in ["sprites", "text_shaping", "kitchen_sink"] {
        let scene = find(&scenes, name);
        let sequence = [scene, &fillers[0], &fillers[1], &fillers[2], scene];
        let images = renderer.render_in_sequence(&sequence, VARIANT)?;
        let (Some(before), Some(after)) = (images.first(), images.last()) else {
            anyhow::bail!("render_in_sequence returned no images for {name}");
        };
        mismatches.extend(compare(name, "after_filling_atlas", before, after, 0));
    }
    report(mismatches)
}

fn find<'a>(scenes: &'a [SceneSpec], name: &str) -> &'a SceneSpec {
    scenes
        .iter()
        .find(|scene| scene.name.as_ref() == name)
        .unwrap_or_else(|| panic!("the catalog has no scene named {name}"))
}

/// How two images that should be identical differ.
struct Mismatch {
    name: String,
    differing_pixels: u64,
    max_channel_difference: u8,
    saved_to: PathBuf,
}

/// Compares `expected` with `actual`, allowing each channel to differ by `tolerance`, and on a
/// larger difference saves both and a difference image.
fn compare(
    name: &str,
    actual_label: &str,
    expected: &RgbaImage,
    actual: &RgbaImage,
    tolerance: u8,
) -> Option<Mismatch> {
    let directory = PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("visual_invariants");
    let saved_to = directory.join(format!("{name}.{actual_label}"));
    if expected.dimensions() != actual.dimensions() {
        save(&saved_to, expected, actual, None);
        return Some(Mismatch {
            name: format!(
                "{name} ({actual_label}): size {:?} instead of {:?}",
                actual.dimensions(),
                expected.dimensions()
            ),
            differing_pixels: u64::MAX,
            max_channel_difference: u8::MAX,
            saved_to,
        });
    }
    let difference = match compare_images(expected, actual, ChannelTolerance(tolerance)) {
        Comparison::DifferentSizes { .. } => unreachable!("the sizes were compared above"),
        Comparison::SameSize(difference) => difference,
    };
    let PixelDifference {
        differing_pixels,
        total_pixels: _,
        max_channel_difference,
        image: difference,
    } = difference;
    if differing_pixels == 0 {
        return None;
    }
    save(&saved_to, expected, actual, Some(&difference));
    Some(Mismatch {
        name: format!("{name} ({actual_label})"),
        differing_pixels,
        max_channel_difference,
        saved_to,
    })
}

fn save(
    stem: &std::path::Path,
    expected: &RgbaImage,
    actual: &RgbaImage,
    difference: Option<&RgbaImage>,
) {
    if let Some(directory) = stem.parent() {
        std::fs::create_dir_all(directory).ok();
    }
    let path = |suffix: &str| {
        let mut path = stem.as_os_str().to_owned();
        path.push(suffix);
        PathBuf::from(path)
    };
    expected.save(path(".expected.png")).ok();
    actual.save(path(".actual.png")).ok();
    if let Some(difference) = difference {
        difference.save(path(".difference.png")).ok();
    }
}

fn report(mismatches: Vec<Mismatch>) -> Result<()> {
    if mismatches.is_empty() {
        return Ok(());
    }
    let lines: Vec<String> = mismatches
        .iter()
        .map(
            |Mismatch {
                 name,
                 differing_pixels,
                 max_channel_difference,
                 saved_to,
             }| {
                format!(
                    "{name}: {differing_pixels} pixels differ, by up to {max_channel_difference}; \
                     see {}.*.png",
                    saved_to.display()
                )
            },
        )
        .collect();
    anyhow::bail!("{} images differ:\n{}", mismatches.len(), lines.join("\n"))
}

#[test]
fn drop_shadow_extends_beyond_surface() -> Result<()> {
    use gpui::{
        AppContext, BoxShadow, Context, IntoElement, Render, Styled, Window, black, div, size,
        white,
    };

    struct ShadowRow;

    impl Render for ShadowRow {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let shadow = BoxShadow::new(px(0.), px(0.), black());
            let blurred = shadow.clone().blur_radius(px(4.));
            let cases = [
                vec![],
                vec![blurred.clone()],
                vec![shadow.spread_radius(px(4.))],
                vec![blurred.inset()],
            ];
            use gpui::ParentElement;
            div().size_full().flex().bg(white()).children(
                cases.map(|shadows| div().m(px(16.)).size(px(32.)).bg(white()).shadow(shadows)),
            )
        }
    }

    let scene = SceneSpec::new(
        "shadow_coverage",
        "Control, blurred, spread and inset shadows on white.",
        size(px(256.), px(64.)),
        |_, _, cx| cx.new(|_| ShadowRow).into(),
    );
    let mut renderer = SceneRenderer::new()?;
    for scale in [1., 2.] {
        let variant = Variant {
            scale: ScaleFactor(scale),
            backdrop: Backdrop::Light,
        };
        let frames = renderer.render(&scene, variant)?;
        let image = &frames[0].image;
        // Average a strip across the top edge, clear of corners and antialiasing.
        let brightness = |column: u32, y: u32| {
            let factor = scale as u32;
            let start = (64 * column + 28) * factor;
            let width = 8 * factor;
            (start..start + width)
                .map(|x| u32::from(image.get_pixel(x, y * factor)[0]))
                .sum::<u32>()
                / width
        };
        let background = brightness(0, 14);
        assert!(
            brightness(1, 14) + 10 < brightness(1, 9),
            "blur must fade at {scale}x"
        );
        assert!(
            brightness(2, 14) + 10 < background,
            "spread must extend outside at {scale}x"
        );
        assert!(
            brightness(3, 14).abs_diff(background) <= 2,
            "inset leaked at {scale}x"
        );
        assert!(
            brightness(3, 17) + 10 < background,
            "missing inset at {scale}x"
        );
    }
    Ok(())
}
