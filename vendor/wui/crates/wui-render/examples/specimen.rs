//! Draws a text specimen for comparison with other renderers, and measures how long a full screen of code takes.
//!
//! `cargo run --release -p wui-render --example specimen -- <directory>`

#![expect(clippy::print_stdout, reason = "a command line tool that reports measurements")]

use std::fs::File;
use std::time::{Duration, Instant};

use wui_render::{Gpu, Renderer};
use wui_scene::{Color, Point, ScaleFactor, Scene, Size};
use wui_text::{FontFamily, TextStyle, TextSystem};

const LINES: [&str; 6] = [
    "fn main() -> Result<(), Error> {",
    "    let quick = brown.fox(\"jumps\", 0x1F4A9);",
    "    if quick != lazy && dog >= 42 { return; }",
    "    // Zażółć gęślą jaźń — iIlL1| oO0 {}[]()",
    "    illicit.fill(WWWWmmmm).iter().map(|x| x * 2)",
    "}",
];

fn specimen(text: &mut TextSystem, scale: f32, (background, foreground): (Color, Color), family: &FontFamily) -> Scene {
    let mut scene = Scene::new(Size::new(420.0, 124.0), ScaleFactor(scale), background);
    let style = TextStyle {
        family: family.clone(),
        size: 13.0,
        ..TextStyle::default()
    };
    for (number, line) in LINES.iter().enumerate() {
        let line = text.shape(line, &style, &[]);
        line.paint(
            &mut scene,
            Point::new(8.0, 8.0 + number as f32 * 18.0),
            18.0,
            foreground,
            &[],
        );
    }
    scene
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let directory = std::env::args().nth(1).ok_or("missing directory")?;
    let gpu = Gpu::headless()?;
    let mut renderer = Renderer::new(&gpu, wgpu::TextureFormat::Bgra8Unorm);
    let mut text = TextSystem::new();
    let dark = (Color::hex(0x16181d), Color::hex(0xe6e6e6));
    let light = (Color::hex(0xffffff), Color::hex(0x1b1b1f));
    for (family_name, family) in [("mono", FontFamily::Mono), ("ui", FontFamily::Ui)] {
        for (theme_name, theme) in [("dark", dark), ("light", light)] {
            for scale in [1.0, 2.0] {
                let scene = specimen(&mut text, scale, theme, &family);
                let file = File::create(format!("{directory}/{family_name}-{theme_name}-{scale}x.png"))?;
                renderer.snapshot(&gpu, &scene)?.write_png(file)?;
            }
        }
    }

    println!("{}", gpu.adapter_name());
    let style = TextStyle {
        family: FontFamily::Mono,
        ..TextStyle::default()
    };
    // Empty frame, a laptop screen of ordinary code, and a large screen without a single blank.
    for (name, size, rows, columns) in [
        ("empty", Size::new(1512.0, 982.0), 0, 0),
        ("laptop", Size::new(1512.0, 982.0), 54, 60),
        ("packed", Size::new(1920.0, 1200.0), 66, 240),
    ] {
        let content: Vec<String> = (0..rows)
            .map(|number| LINES[number % 5].trim().repeat(8).chars().take(columns).collect())
            .collect();
        let (mut build, mut total) = (Vec::new(), Vec::new());
        let mut glyphs = 0;
        for frame in 0..120 {
            let started = Instant::now();
            let mut scene = Scene::new(size, ScaleFactor(2.0), dark.0);
            for (number, line) in content.iter().enumerate() {
                let line = text.shape(line, &style, &[]);
                line.paint(&mut scene, Point::new(0.0, number as f32 * 18.0), 18.0, dark.1, &[]);
            }
            text.end_frame();
            glyphs = scene.primitives().len();
            let built = started.elapsed();
            renderer.draw_offscreen(&gpu, &scene);
            gpu.wait();
            if frame > 20 {
                build.push(built);
                total.push(started.elapsed());
            }
        }
        let median = |times: &mut Vec<Duration>| {
            times.sort_unstable();
            times[times.len() / 2]
        };
        println!(
            "{name}: {glyphs} glyphs, scene {:?}, whole frame including GPU {:?}",
            median(&mut build),
            median(&mut total)
        );
    }
    Ok(())
}
