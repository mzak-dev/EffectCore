use std::fs::{self, File};
use std::io::BufReader;
use std::path::Path;
use std::sync::Arc;

use color_eyre::eyre::{Result, eyre};
use effectcore_core::{ExportEffect, ExportEvent, ExportJob, ExportOptions, FlipbookOptions, Project, View};
use wui::scene::{ImageData, ImageDraw, Primitive};
use wui::{
    ClickEvent, Context, Div, InteractiveElement as _, LayoutStyled as _, ParentElement as _, Rect, Role, Styled as _,
    canvas, div, text,
};

use super::export::{Subject, choices, hint, megabytes, named};
use super::{Editor, centered};
use crate::exporter::Exporter;
use crate::theme;

/// Most pixels along the longer side of the sheet that is shown.
const PREVIEW: u32 = 1024;
/// Side of a square of the checkerboard in pixels of the sheet that is shown.
const SQUARE: usize = 8;
const DARK: [u8; 3] = [0x30, 0x34, 0x3b];
const BRIGHT: [u8; 3] = [0x3e, 0x43, 0x4c];
const LINE: [u8; 3] = [0x60, 0x68, 0x75];
/// Bytes of a finished sheet per pixel; most of it is empty.
const BYTES_PER_PIXEL: f32 = 0.7;

/// The settings of flipbooks and the sheet that is shown.
#[derive(Debug, Default)]
pub(super) struct FlipbookView {
    /// `view` is filled in when the export starts.
    pub(super) options: FlipbookOptions,
    /// Whether the columns and rows are chosen one by one.
    has_own_grid: bool,
    /// Whether it is seen as in the viewport instead of straight from the front.
    uses_viewport: bool,
    sheet: Option<Arc<ImageData>>,
    /// What the sheet that is shown, or on its way, was made of.
    made_of: Option<(FlipbookOptions, Project)>,
    /// Counted up with every sheet that is made, so that news about older ones are not mixed up with it.
    number: u32,
    /// How far the next one is, and the process that makes it.
    running: Option<(f32, Exporter)>,
    error: Option<String>,
}

/// What another thread tells about a sheet.
#[derive(Debug)]
pub(super) enum News {
    Progress(f32),
    /// The sheet, or what went wrong.
    Sheet(Result<Arc<ImageData>, String>),
}

/// Reads a sheet and puts it on a checkerboard with lines between the pictures.
pub(super) fn read_sheet(path: &Path, options: &FlipbookOptions) -> Result<Arc<ImageData>, String> {
    try_read(path, options.columns, options.rows).map_err(|error| error.to_string())
}

fn try_read(path: &Path, columns: u32, rows: u32) -> Result<Arc<ImageData>> {
    let mut reader = png::Decoder::new(BufReader::new(File::open(path)?)).read_info()?;
    let size = reader
        .output_buffer_size()
        .ok_or_else(|| eyre!("the sheet is too large"))?;
    let mut pixels = vec![0; size];
    let info = reader.next_frame(&mut pixels)?;
    let factor = info.width.max(info.height).div_ceil(PREVIEW).max(1);
    let (width, height) = (info.width / factor, info.height / factor);
    let board = lay_on_board(
        &pixels,
        info.width as usize,
        factor as usize,
        [width, height].map(|side| side as usize),
        [(info.width / columns) as usize, (info.height / rows) as usize],
    );
    ImageData::from_rgba(width, height, board).ok_or_else(|| eyre!("the sheet is empty"))
}

/// Makes a sheet smaller by a factor and opaque. `cell` is in pixels of the sheet.
fn lay_on_board(sheet: &[u8], across: usize, factor: usize, [width, height]: [usize; 2], cell: [usize; 2]) -> Vec<u8> {
    let sheet = sheet.as_chunks::<4>().0;
    let samples = u32::try_from(factor * factor).unwrap_or(1) * 255;
    let mut board = Vec::with_capacity(width * height * 4);
    for y in 0..height {
        for x in 0..width {
            let (left, top) = (x * factor, y * factor);
            let is_line = |place: usize, cell: usize| place >= factor && place % cell < factor;
            let below = if is_line(left, cell[0]) || is_line(top, cell[1]) {
                LINE
            } else if (x / SQUARE + y / SQUARE).is_multiple_of(2) {
                DARK
            } else {
                BRIGHT
            };
            let mut sum = [0_u32; 3];
            for pixel in (top..top + factor).flat_map(|y| &sheet[y * across + left..][..factor]) {
                let alpha = u32::from(pixel[3]);
                for ((sum, above), below) in sum.iter_mut().zip(pixel).zip(below) {
                    *sum += u32::from(*above) * alpha + u32::from(below) * (255 - alpha);
                }
            }
            board.extend(sum.map(|sum| u8::try_from(sum / samples).unwrap_or(u8::MAX)));
            board.push(u8::MAX);
        }
    }
    board
}

impl Editor {
    /// Whether the sheet of a flipbook is there to be seen.
    pub fn shows_sheet(&self) -> bool {
        self.export.is_open && self.export.is_flipbook && self.export.flipbook.sheet.is_some()
    }

    /// The options with everything the export has to know.
    pub(super) fn flipbook_options(&self) -> FlipbookOptions {
        let view = &self.export.flipbook;
        let camera = self.state.camera;
        let last = self.last_frame();
        FlipbookOptions {
            first: view.options.first.min(last.saturating_sub(1)),
            last: view.options.last.filter(|chosen| *chosen < last),
            view: view.uses_viewport.then_some(View {
                yaw: camera.yaw,
                pitch: camera.pitch,
                distance: camera.distance,
            }),
            ..view.options.clone()
        }
    }

    /// A way to send news about a sheet that is made of the current effect from now on.
    pub(super) fn expect_sheet(&mut self, cx: &mut Context<'_, Self>) -> impl Fn(News) + Send + 'static {
        let made_of = (self.flipbook_options(), self.project.clone());
        let view = &mut self.export.flipbook;
        // An older one is cancelled.
        view.running = None;
        view.error = None;
        view.made_of = Some(made_of);
        view.number = view.number.wrapping_add(1);
        let number = view.number;
        let news = cx.channel(move |this: &mut Self, news, cx| {
            let view = &mut this.export.flipbook;
            if view.number != number {
                return;
            }
            match news {
                News::Progress(share) => {
                    if let Some((done, _)) = &mut view.running {
                        *done = share;
                    }
                }
                News::Sheet(sheet) => {
                    view.running = None;
                    match sheet {
                        Ok(sheet) => view.sheet = Some(sheet),
                        Err(error) => view.error = Some(error),
                    }
                }
            }
            cx.notify();
        });
        move |event| news.send(event)
    }

    /// Makes a small sheet of the effect in a folder of its own and shows it.
    pub(super) fn preview_sheet(&mut self, cx: &mut Context<'_, Self>) {
        let news = self.expect_sheet(cx);
        cx.notify();
        let options = self.flipbook_options();
        let program = self.export.program.clone();
        let view = &mut self.export.flipbook;
        let Ok(plan) = self.project.plan() else {
            view.error = Some("Efekt jest niepełny.".to_owned());
            return;
        };
        let folder = std::env::temp_dir().join(format!("effectcore-sheet-{}-{}", std::process::id(), view.number));
        let effect = ExportEffect {
            name: "podgląd".to_owned(),
            plan,
            options: ExportOptions::Flipbook(FlipbookOptions {
                size: options.size.min(PREVIEW),
                has_single_frames: false,
                ..options.clone()
            }),
        };
        let job = ExportJob {
            effects: vec![effect],
            folder: folder.clone(),
            replaces: true,
        };
        let file = job.files(&job.effects[0]).swap_remove(0);
        // This runs in the thread of the export, so reading the file holds nothing up.
        let tell = move |event| match event {
            ExportEvent::Progress { share, .. } => news(News::Progress(share)),
            ExportEvent::Written { .. } => news(News::Sheet(read_sheet(&file, &options))),
            ExportEvent::Finished => drop(fs::remove_dir_all(&folder)),
            ExportEvent::Failed(error) => {
                news(News::Sheet(Err(error)));
                let _ = fs::remove_dir_all(&folder);
            }
        };
        match Exporter::start(program, job, tell) {
            Ok(exporter) => view.running = Some((0.0, exporter)),
            Err(error) => view.error = Some(error.to_string()),
        }
    }

    /// The sheet instead of the picture of the engine.
    pub(super) fn sheet_pane(&self, cx: &Context<'_, Self>) -> Div {
        let view = &self.export.flipbook;
        let mut pane = div()
            .id("sheet")
            .flex_1()
            .min_h(0.0)
            .w_full()
            .overflow_hidden()
            .bg(theme::CANVAS);
        if let Some(sheet) = view.sheet.clone() {
            pane = pane
                .role(Role::Image, "Podgląd arkusza")
                .child(canvas(move |bounds, cx| {
                    let rect = fit(&sheet, bounds);
                    cx.scene().push(Primitive::Image(ImageDraw {
                        image: sheet,
                        rect,
                        radius: 0.0,
                        opacity: 1.0,
                    }));
                }));
        }
        let is_old = view.made_of.as_ref() != Some(&(self.flipbook_options(), self.project.clone()));
        let label = if let Some((share, _)) = &view.running {
            format!("Podgląd: {:.0}%", share * 100.0)
        } else if let Some(error) = &view.error {
            format!("Podgląd się nie udał: {error}")
        } else if view.sheet.is_none() {
            "Tu pojawi się cały arkusz.".to_owned()
        } else if is_old {
            "Podgląd jest sprzed ostatnich zmian.".to_owned()
        } else {
            return pane.children(self.notice());
        };
        let mut card = div()
            .flex()
            .items_center()
            .gap(12.0)
            .px(12.0)
            .py(8.0)
            .rounded(8.0)
            .border(1.0)
            .border_color(theme::BORDER_STRONG)
            .bg(theme::RAISED)
            .child(div().wrap_text().child(text(label)));
        if view.running.is_none() {
            card = card.child(
                theme::secondary_button("sheet-preview", "Pokaż podgląd")
                    .no_shrink()
                    .on_click(cx.listener(|this, _: &ClickEvent, cx| this.preview_sheet(cx))),
            );
        }
        let card = if view.sheet.is_none() {
            centered(card)
        } else {
            div().absolute().left(12.0).top(12.0).max_w(420.0).child(card)
        };
        pane.child(card).children(self.notice())
    }

    /// Everything that can be chosen for a flipbook.
    pub(super) fn flipbook_settings(&self, cx: &Context<'_, Self>) -> Vec<Div> {
        let is_current = self.export.subject == Subject::Current;
        let view = &self.export.flipbook;
        let options = &view.options;
        let grid = (!view.has_own_grid).then_some(options.columns);
        let mut settings = vec![named(
            "Siatka",
            choices(
                &[("4×4", Some(4)), ("6×6", Some(6)), ("8×8", Some(8)), ("Własna", None)],
                grid,
                |export, side| {
                    let view = &mut export.flipbook;
                    view.has_own_grid = side.is_none();
                    if let Some(side) = side {
                        (view.options.columns, view.options.rows) = (side, side);
                    }
                },
                cx,
            ),
        )];
        if view.has_own_grid {
            let most = FlipbookOptions::MOST;
            settings.push(whole_number(
                "Kolumny",
                options.columns,
                1..=most,
                |options, value| options.columns = value,
                cx,
            ));
            settings.push(whole_number(
                "Wiersze",
                options.rows,
                1..=most,
                |options, value| options.rows = value,
                cx,
            ));
        }
        settings.push(named(
            "Rozmiar arkusza",
            choices(
                &[("1024", 1024), ("2048", 2048), ("4096", 4096)],
                options.size,
                |export, size| export.flipbook.options.size = size,
                cx,
            ),
        ));
        if is_current {
            let last = self.last_frame().max(1);
            let chosen = self.flipbook_options();
            let end = chosen.last.unwrap_or(last);
            settings.push(whole_number(
                "Od klatki",
                chosen.first,
                0..=last,
                move |options, value| {
                    options.first = value.min(last - 1);
                    options.last = options.last.map(|end| end.max(options.first + 1));
                },
                cx,
            ));
            settings.push(whole_number(
                "Do klatki",
                end,
                0..=last,
                move |options, value| {
                    let value = value.max(1);
                    options.first = options.first.min(value - 1);
                    options.last = (value < last).then_some(value);
                },
                cx,
            ));
        }
        settings.push(named(
            "Odtwarzanie",
            choices(
                &[("Jak efekt", None), ("Pętla", Some(true)), ("Raz", Some(false))],
                options.loops,
                |export, loops| export.flipbook.options.loops = loops,
                cx,
            ),
        ));
        settings.push(named(
            "Kamera",
            choices(
                &[("Prosto z przodu", false), ("Jak w podglądzie", true)],
                view.uses_viewport,
                |export, uses| export.flipbook.uses_viewport = uses,
                cx,
            ),
        ));
        settings.push(named(
            "Kadr mieści",
            choices(
                &[("Dym i ogień", false), ("Także iskry", true)],
                options.holds_particles,
                |export, holds| export.flipbook.options.holds_particles = holds,
                cx,
            ),
        ));
        settings.push(named(
            "Pliki",
            choices(
                &[("Arkusz", false), ("Arkusz i klatki", true)],
                options.has_single_frames,
                |export, has| export.flipbook.options.has_single_frames = has,
                cx,
            ),
        ));
        let cell = options.cell();
        let (width, height) = (cell * options.columns, cell * options.rows);
        settings.push(hint(format!(
            "Klatka {cell} × {cell}, arkusz {width} × {height} pikseli. Na dysku do około {}{}.",
            megabytes((width * height) as f32 * BYTES_PER_PIXEL),
            if is_current { "" } else { " na efekt" }
        )));
        if !options.is_possible() {
            settings.push(hint("Arkusz musi mieć co najmniej dwie klatki.").text_color(theme::BAD));
        }
        settings
    }
}

/// A slider for whole numbers.
fn whole_number(
    label: &'static str,
    value: u32,
    range: std::ops::RangeInclusive<u32>,
    set: impl Fn(&mut FlipbookOptions, u32) + Copy + 'static,
    cx: &Context<'_, Editor>,
) -> Div {
    let editor = cx.weak();
    let (low, way) = (*range.start(), (range.end() - range.start()).max(1));
    theme::labeled_slider(
        label,
        value.to_string(),
        (value.saturating_sub(low)) as f32 / way as f32,
        None,
        move |share, cx| {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "rounded, small and not negative"
            )]
            let value = low + (share.clamp(0.0, 1.0) * way as f32).round() as u32;
            editor.update(cx, |this, cx| {
                set(&mut this.export.flipbook.options, value);
                cx.notify();
            });
        },
    )
}

/// The largest place in the middle in which the sheet keeps its proportions.
fn fit(sheet: &ImageData, bounds: Rect) -> Rect {
    let room = 16.0;
    let (width, height) = (sheet.width() as f32, sheet.height() as f32);
    let scale = ((bounds.width - room) / width)
        .min((bounds.height - room) / height)
        .max(0.0);
    let (width, height) = (width * scale, height * scale);
    Rect {
        x: bounds.x + (bounds.width - width) * 0.5,
        y: bounds.y + (bounds.height - height) * 0.5,
        width,
        height,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sheet_lies_on_a_checkerboard() {
        // Two cells of 16 pixels, of which one pixel is red and one half red.
        let mut sheet = vec![0_u8; 32 * 16 * 4];
        sheet[..4].copy_from_slice(&[255, 0, 0, 255]);
        sheet[4..8].copy_from_slice(&[255, 0, 0, 127]);
        let board = lay_on_board(&sheet, 32, 1, [32, 16], [16, 16]);
        let board = board.as_chunks::<4>().0;
        let opaque = |[r, g, b]: [u8; 3]| [r, g, b, 255];
        assert_eq!(board[0], [255, 0, 0, 255]);
        assert!(board[1][0] > 130 && board[1][1] < DARK[1]);
        assert_eq!([board[2], board[8], board[16]], [DARK, BRIGHT, LINE].map(opaque));
        assert_eq!(board[8 * 32], opaque(BRIGHT));
        assert_eq!(lay_on_board(&sheet, 32, 2, [16, 8], [16, 16]).len(), 16 * 8 * 4);
    }
}
