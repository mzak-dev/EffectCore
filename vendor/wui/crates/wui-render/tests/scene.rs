//! Draws small scenes on the GPU and looks at individual pixels.

use wui_render::{Gpu, Renderer, Snapshot};
use wui_scene::kurbo::BezPath;
use wui_scene::{
    Color, Corners, Edges, FillRule, Gradient, ImageData, ImageDraw, Outline, Point, Primitive, Quad, Rect,
    ScaleFactor, Scene, Shadow, Size, StrokeStyle,
};

/// Draws on a black 40 by 40 canvas; `None` when the machine has no GPU.
fn draw(paint: impl FnOnce(&mut Scene)) -> Option<Snapshot> {
    let gpu = Gpu::headless().ok()?;
    let mut renderer = Renderer::new(&gpu, wgpu::TextureFormat::Bgra8Unorm);
    let mut scene = Scene::new(Size::new(40.0, 40.0), ScaleFactor(1.0), Color::BLACK);
    paint(&mut scene);
    Some(renderer.snapshot(&gpu, &scene).expect("snapshot"))
}

#[test]
fn quads_have_borders_and_round_corners() {
    let Some(image) = draw(|scene| {
        scene.push(Primitive::Quad(Quad {
            rect: Rect::new(5.0, 5.0, 30.0, 30.0),
            background: Color::hex(0xff0000),
            border_color: Color::hex(0x00ff00),
            border: Edges::all(2.0),
            radii: Corners::all(8.0),
        }));
    }) else {
        return;
    };
    assert_eq!(image.pixel(20, 20), [255, 0, 0, 255]);
    assert_eq!(image.pixel(20, 5), [0, 255, 0, 255]);
    assert_eq!(image.pixel(20, 6), [0, 255, 0, 255]);
    assert_eq!(image.pixel(20, 7), [255, 0, 0, 255]);
    assert_eq!(image.pixel(5, 5), [0, 0, 0, 255]);
}

#[test]
fn outlines_cover_exact_areas() {
    let square = |path: &str, rule| {
        let path = BezPath::from_svg(path).expect("valid path");
        Outline::from_path(&path, rule).expect("not empty")
    };
    let Some(image) = draw(|scene| {
        // Half a pixel wider than whole pixels on the right.
        let outline = square("M0 0H10.5V10H0Z", FillRule::NonZero);
        scene.shape(&outline, Point::new(2.0, 2.0), 1.0, Color::WHITE);
        // The hole has the same direction, so only the even-odd rule leaves it empty.
        let ring = "M0 0H12V12H0ZM4 4H8V8H4Z";
        scene.shape(
            &square(ring, FillRule::NonZero),
            Point::new(2.0, 20.0),
            1.0,
            Color::WHITE,
        );
        scene.shape(
            &square(ring, FillRule::EvenOdd),
            Point::new(20.0, 20.0),
            1.0,
            Color::WHITE,
        );
    }) else {
        return;
    };
    assert_eq!(image.pixel(2, 2), [255; 4]);
    assert_eq!(image.pixel(11, 11), [255; 4]);
    assert!((126..=129).contains(&image.pixel(12, 6)[0]), "{:?}", image.pixel(12, 6));
    assert_eq!(image.pixel(13, 6), [0, 0, 0, 255]);
    assert_eq!(image.pixel(8, 26), [255; 4]);
    assert_eq!(image.pixel(26, 26), [0, 0, 0, 255]);
    assert_eq!(image.pixel(22, 22), [255; 4]);
}

#[test]
fn strokes_clips_images_and_shadows() {
    let Some(image) = draw(|scene| {
        let line = BezPath::from_svg("M2 5H38").expect("valid path");
        let outline = Outline::from_stroke(&line, &StrokeStyle::solid(2.0)).expect("not empty");
        scene.push_clip(Rect::new(0.0, 0.0, 20.0, 40.0), 0.0);
        scene.shape(&outline, Point::default(), 1.0, Color::WHITE);
        scene.pop_clip();
        let pixels = [[255, 0, 0, 255], [0, 0, 255, 255]].concat();
        scene.push(Primitive::Image(ImageDraw {
            image: ImageData::from_rgba(2, 1, pixels).expect("valid size"),
            rect: Rect::new(0.0, 10.0, 20.0, 10.0),
            radius: 0.0,
            opacity: 1.0,
        }));
        scene.push(Primitive::Shadow(Shadow {
            rect: Rect::new(25.0, 25.0, 10.0, 10.0),
            radius: 2.0,
            blur: 4.0,
            color: Color::WHITE,
        }));
    }) else {
        return;
    };
    assert_eq!(image.pixel(10, 4), [255; 4]);
    assert_eq!(image.pixel(10, 5), [255; 4]);
    assert_eq!(image.pixel(10, 7), [0, 0, 0, 255]);
    assert_eq!(image.pixel(25, 4), [0, 0, 0, 255]);
    assert_eq!(image.pixel(2, 15), [255, 0, 0, 255]);
    assert_eq!(image.pixel(17, 15), [0, 0, 255, 255]);
    let (middle, edge, outside) = (image.pixel(30, 30)[0], image.pixel(25, 30)[0], image.pixel(22, 30)[0]);
    assert!(
        middle > 240 && (90..200).contains(&edge) && outside < 60,
        "{middle} {edge} {outside}"
    );
}

#[test]
fn gradients_change_along_their_direction() {
    let Some(image) = draw(|scene| {
        let part = |range, colors| {
            Primitive::Gradient(Gradient {
                rect: Rect::new(0.0, 0.0, 40.0, 40.0),
                radii: Corners::all(6.0),
                angle: 90.0,
                range,
                colors,
            })
        };
        let (red, green, blue) = (Color::hex(0xff0000), Color::hex(0x00ff00), Color::hex(0x0000ff));
        scene.push(part([0.0, 0.5], [red, green]));
        scene.push(part([0.5, 1.0], [green, blue]));
    }) else {
        return;
    };
    let [red, green, blue, _] = image.pixel(1, 20);
    assert!(red > 230 && green < 25 && blue == 0);
    let [red, green, blue, _] = image.pixel(20, 20);
    assert!(red < 10 && green > 240 && blue < 10);
    assert!(image.pixel(39, 20)[2] > 240);
    assert_eq!(image.pixel(10, 5), image.pixel(10, 35));
    assert_eq!(image.pixel(0, 0), [0, 0, 0, 255]);
}
