use std::path::{Path, PathBuf};

use effectcore_core::{
    ExportEffect, ExportEvent, ExportJob, ExportOptions, FlipbookOptions, Preset, Project, VolumeOptions,
};
use wui::{
    App, ClickEvent, Context, Div, InteractiveElement as _, LayoutStyled as _, Overlay, ParentElement as _, PathPrompt,
    Placement, PlatformRequest, Role, Styled as _, div, text,
};

use super::Editor;
use super::flipbook::{FlipbookView, News, read_sheet};
use crate::details::decimal;
use crate::exporter::Exporter;
use crate::theme;

const WIDTH: f32 = 340.0;
/// Part of its size to which a volume of the examples is compressed on average.
const COMPRESSED: f32 = 0.16;
const SCALES: Range = Range(0.25, 4.0);
const DENSITIES: Range = Range(0.4, 6.4);

/// Least and most of a slider on which equal ways are equal factors.
#[derive(Debug, Clone, Copy)]
struct Range(f32, f32);

impl Range {
    fn at(self, share: f32) -> f32 {
        self.0 * (self.1 / self.0).powf(share)
    }

    fn share_of(self, value: f32) -> f32 {
        (value / self.0).ln() / (self.1 / self.0).ln()
    }
}

/// What an export contains.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Subject {
    Current,
    Examples,
}

/// The settings of exports and the one that runs.
#[derive(Debug)]
pub(super) struct ExportView {
    /// Whether the window shows this instead of the graph.
    pub(super) is_open: bool,
    /// The program of the engine.
    pub(super) program: PathBuf,
    /// Whether it makes a flat sheet instead of a volume.
    pub(super) is_flipbook: bool,
    pub(super) flipbook: FlipbookView,
    pub(super) subject: Subject,
    options: VolumeOptions,
    folder: Option<PathBuf>,
    /// Waits for an answer because files would be replaced, and how many.
    question: Option<(ExportJob, usize)>,
    running: Option<Running>,
    /// How the last one ended.
    result: Option<Result<String, String>>,
}

#[derive(Debug)]
struct Running {
    /// `None` once it is cancelled.
    exporter: Option<Exporter>,
    names: Vec<String>,
    effect: usize,
    share: f32,
    written: usize,
    bytes: u64,
}

impl ExportView {
    pub(super) fn new(program: PathBuf) -> Self {
        Self {
            is_open: false,
            program,
            is_flipbook: false,
            flipbook: FlipbookView::default(),
            subject: Subject::Current,
            options: VolumeOptions::default(),
            folder: None,
            question: None,
            running: None,
            result: None,
        }
    }
}

/// Everything that is exported. This can take a moment and does not belong in the thread of the window.
fn job(
    subject: Subject,
    name: String,
    project: &Project,
    options: ExportOptions,
    folder: PathBuf,
) -> Option<ExportJob> {
    let effects = match subject {
        Subject::Current => vec![ExportEffect {
            name,
            plan: project.plan().ok()?,
            options,
        }],
        Subject::Examples => {
            let effects = Preset::ALL.into_iter().map(|preset| {
                Some(ExportEffect {
                    name: preset.label().to_owned(),
                    plan: Project::from(preset).plan().ok()?,
                    options: match options.clone() {
                        ExportOptions::Volume(options) => ExportOptions::Volume(options),
                        // The range belongs to the effect that is open.
                        ExportOptions::Flipbook(options) => ExportOptions::Flipbook(FlipbookOptions {
                            first: 0,
                            last: None,
                            ..options
                        }),
                    },
                })
            });
            effects.collect::<Option<_>>()?
        }
    };
    Some(ExportJob {
        effects,
        folder,
        replaces: false,
    })
}

pub(super) fn megabytes(bytes: f32) -> String {
    let megabytes = bytes / 1.0e6;
    if megabytes < 10.0 {
        format!("{} MB", decimal(megabytes))
    } else {
        format!("{megabytes:.0} MB")
    }
}

/// A name above a control.
pub(super) fn named(label: &'static str, control: Div) -> Div {
    div().flex_col().gap(6.0).child(text(label)).child(control)
}

pub(super) fn hint(label: impl Into<String>) -> Div {
    div()
        .text_size(theme::SMALL)
        .text_color(theme::MUTED)
        .wrap_text()
        .child(text(label.into()))
}

/// Some values beside each other.
pub(super) fn choices<T: Copy + PartialEq + 'static>(
    choices: &[(&'static str, T)],
    chosen: T,
    set: impl Fn(&mut ExportView, T) + Copy + 'static,
    cx: &Context<'_, Editor>,
) -> Div {
    let mut row = theme::segments();
    for (label, value) in choices.iter().copied() {
        row = row.child(
            theme::segment(label, label, value == chosen)
                .flex_1()
                .on_click(cx.listener(move |this: &mut Editor, _: &ClickEvent, cx| {
                    this.set_export(|export| set(export, value), cx);
                })),
        );
    }
    row
}

impl Editor {
    /// Part of the running export that is done, from 0 to 1.
    pub fn export_progress(&self) -> Option<f32> {
        let running = self.export.running.as_ref()?;
        Some((running.effect as f32 + running.share) / running.names.len().max(1) as f32)
    }

    /// How the last export ended: what was written, or what went wrong.
    pub fn export_result(&self) -> Option<&Result<String, String>> {
        self.export.result.as_ref()
    }

    /// Exports what is chosen into a folder, after a question when files would be replaced.
    pub fn export_to(&mut self, folder: PathBuf, cx: &mut Context<'_, Self>) {
        self.export.folder = Some(folder.clone());
        self.export.result = None;
        let (subject, name, project) = (self.export.subject, self.name(), self.project.clone());
        let options = if self.export.is_flipbook {
            ExportOptions::Flipbook(self.flipbook_options())
        } else {
            ExportOptions::Volume(self.export.options.clone())
        };
        cx.spawn(
            move || {
                let job = job(subject, name, &project, options, folder)?;
                let existing = job.existing_files().len();
                Some((job, existing))
            },
            |this, prepared, cx| {
                match prepared {
                    None => this.export.result = Some(Err("Efekt jest niepełny.".to_owned())),
                    Some((job, 0)) => this.start_export(job, cx),
                    Some(question) => this.export.question = Some(question),
                }
                cx.notify();
            },
        )
        .detach();
        cx.notify();
    }

    fn start_export(&mut self, job: ExportJob, cx: &mut Context<'_, Self>) {
        if self.export.running.is_some() {
            return;
        }
        let names = job.effects.iter().map(|effect| effect.name.clone()).collect();
        let events = cx.channel(Self::on_export_event);
        // A finished flipbook of the open effect is shown.
        let sheet = match job.effects.as_slice() {
            [effect] => match &effect.options {
                ExportOptions::Flipbook(options) => {
                    let file = job.files(effect).swap_remove(0);
                    Some((self.expect_sheet(cx), file, options.clone()))
                }
                ExportOptions::Volume(_) => None,
            },
            _ => None,
        };
        let tell = move |event| {
            if let (ExportEvent::Written { .. }, Some((news, file, options))) = (&event, &sheet) {
                news(News::Sheet(read_sheet(file, options)));
            }
            events.send(event);
        };
        match Exporter::start(self.export.program.clone(), job, tell) {
            Ok(exporter) => {
                self.export.result = None;
                self.export.running = Some(Running {
                    exporter: Some(exporter),
                    names,
                    effect: 0,
                    share: 0.0,
                    written: 0,
                    bytes: 0,
                });
            }
            Err(error) => self.export.result = Some(Err(error.to_string())),
        }
        cx.notify();
    }

    fn on_export_event(&mut self, event: ExportEvent, cx: &mut Context<'_, Self>) {
        let Some(running) = &mut self.export.running else {
            return;
        };
        match event {
            ExportEvent::Progress { effect, share } => (running.effect, running.share) = (effect, share),
            ExportEvent::Written { effect, bytes, .. } => {
                (running.effect, running.share) = (effect, 1.0);
                running.written += 1;
                running.bytes += bytes;
            }
            ExportEvent::Finished => {
                let written = format!("{} z {}", running.written, running.names.len());
                let size = megabytes(running.bytes as f32);
                let is_whole = running.written == running.names.len();
                let start = if is_whole { "Gotowe" } else { "Przerwano" };
                self.export.result = Some(Ok(format!("{start}. Zapisane efekty: {written}, {size}.")));
                self.export.running = None;
            }
            ExportEvent::Failed(error) => {
                self.export.result = Some(Err(format!("Eksport się nie udał: {error}")));
                self.export.running = None;
            }
        }
        cx.notify();
    }

    fn cancel_export(&mut self, cx: &mut Context<'_, Self>) {
        if let Some(running) = &mut self.export.running {
            running.exporter = None;
        }
        cx.notify();
    }

    fn choose_export_folder(&mut self, starts: bool, cx: &mut Context<'_, Self>) {
        let editor = cx.weak();
        let callback = move |folder: Option<PathBuf>, cx: &mut App| {
            let Some(folder) = folder else { return };
            editor.update(cx, |this, cx| {
                if starts {
                    this.export_to(folder, cx);
                } else {
                    this.export.folder = Some(folder);
                    cx.notify();
                }
            });
        };
        cx.request(PlatformRequest::Prompt(PathPrompt {
            folder: true,
            save_as: None,
            directory: self.export.folder.clone().or_else(|| self.folder()),
            callback: Box::new(callback),
        }));
    }

    fn set_export(&mut self, change: impl FnOnce(&mut ExportView), cx: &mut Context<'_, Self>) {
        change(&mut self.export);
        cx.notify();
    }

    /// Whether the window shows the effect or its export.
    pub(super) fn mode_switch(&self, cx: &Context<'_, Self>) -> Div {
        let mode = |id, label, is_export| {
            theme::segment(id, label, self.export.is_open == is_export).on_click(
                cx.listener(move |this, _: &ClickEvent, cx| this.set_export(|export| export.is_open = is_export, cx)),
            )
        };
        theme::segments()
            .child(mode("mode-effect", "Efekt", false))
            .child(mode("mode-export", "Eksport", true))
    }

    /// The settings of an export, on the right.
    pub(super) fn export_panel(&self, cx: &Context<'_, Self>) -> Div {
        let export = &self.export;
        let mut content = div()
            .flex_col()
            .flex_1()
            .min_h(0.0)
            .gap(14.0)
            .p(16.0)
            .scroll_y()
            .child(named(
                "Format",
                choices(
                    &[("Bryła 3D", false), ("Flipbook (PNG)", true)],
                    export.is_flipbook,
                    |export, is_flipbook| export.is_flipbook = is_flipbook,
                    cx,
                ),
            ));
        let subjects = [("Ten efekt", Subject::Current), ("Przykłady", Subject::Examples)];
        content = content.child(named(
            "Co eksportować",
            choices(
                &subjects,
                export.subject,
                |export, subject| export.subject = subject,
                cx,
            ),
        ));
        if export.subject == Subject::Examples {
            content = content.child(hint(format!(
                "Wszystkie przykłady ({}), każdy do własnego pliku.",
                Preset::ALL.len()
            )));
        }
        content = if export.is_flipbook {
            content.children(self.flipbook_settings(cx))
        } else {
            content
                .children(self.quality(cx))
                .children(self.amounts(cx))
                .children(self.summary())
        };
        let bottom = div()
            .flex_col()
            .no_shrink()
            .gap(10.0)
            .p(16.0)
            .border_t(1.0)
            .border_color(theme::BORDER)
            .children(self.export_end(cx));
        div()
            .flex_col()
            .no_shrink()
            .w(WIDTH)
            .h_full()
            .border_l(1.0)
            .border_color(theme::BORDER)
            .bg(theme::SURFACE)
            .child(content)
            .child(bottom)
    }

    /// Frames, cells and whether it repeats.
    fn quality(&self, cx: &Context<'_, Self>) -> [Div; 3] {
        let frames = [("16", 4), ("36", 6), ("64", 8), ("100", 10)];
        let cells = [("32³", 32), ("64³", 64), ("96³", 96), ("128³", 128)];
        let loops = [("Jak efekt", None), ("Pętla", Some(true)), ("Raz", Some(false))];
        let options = &self.export.options;
        [
            named(
                "Klatki",
                choices(
                    &frames,
                    options.columns,
                    |export, columns| export.options.columns = columns,
                    cx,
                ),
            ),
            named(
                "Komórki klatki",
                choices(&cells, options.cells, |export, cells| export.options.cells = cells, cx),
            ),
            named(
                "Odtwarzanie",
                choices(&loops, options.loops, |export, loops| export.options.loops = loops, cx),
            ),
        ]
    }

    fn amounts(&self, cx: &Context<'_, Self>) -> [Div; 2] {
        let options = &self.export.options;
        let slider = |label, range: Range, value: f32, set: fn(&mut VolumeOptions, f32)| {
            let editor = cx.weak();
            theme::labeled_slider(
                label,
                format!("{}×", format!("{value:.2}").replace('.', ",")),
                range.share_of(value),
                None,
                move |share, cx| {
                    editor.update(cx, |this, cx| {
                        this.set_export(|export| set(&mut export.options, range.at(share)), cx);
                    });
                },
            )
        };
        [
            slider("Skala", SCALES, options.scale, |options, value| options.scale = value),
            slider("Gęstość", DENSITIES, options.density, |options, value| {
                options.density = value;
            }),
        ]
    }

    /// How large it gets, in the world and on the disk.
    fn summary(&self) -> Vec<Div> {
        let export = &self.export;
        let raw = export.options.raw_bytes() as f32;
        let total = match export.subject {
            Subject::Current => raw,
            Subject::Examples => raw * Preset::ALL.len() as f32,
        };
        let mut lines = Vec::new();
        if export.subject == Subject::Current
            && let Ok(plan) = self.project.plan()
        {
            let first = plan.at(0.0);
            let scale = first.render.magnification * export.options.scale;
            let [width, height] = [first.simulation.width, first.simulation.height].map(|side| decimal(side * scale));
            lines.push(hint(format!("Rozmiar w grze: {width} × {height} × {width} m")));
        }
        lines.push(hint(format!(
            "Na dysku około {}, zależnie od efektu. W pamięci karty {} na efekt.",
            megabytes(total * COMPRESSED),
            megabytes(raw)
        )));
        lines
    }

    /// The folder, the button and how it goes.
    fn export_end(&self, cx: &Context<'_, Self>) -> Vec<Div> {
        let export = &self.export;
        if let Some(running) = &export.running {
            let share = self.export_progress().unwrap_or_default();
            let name = running.names.get(running.effect).map_or("", String::as_str);
            let is_cancelled = running.exporter.is_none();
            let label = if is_cancelled {
                "Przerywanie…".to_owned()
            } else {
                format!("{} z {}: {name}", running.effect + 1, running.names.len())
            };
            let bar = div()
                .w_full()
                .h(6.0)
                .rounded(3.0)
                .bg(theme::BORDER_STRONG)
                .child(div().h_full().w_relative(share).rounded(3.0).bg(theme::ACCENT));
            return vec![
                div()
                    .id("export-progress")
                    .role(Role::Status, label.clone())
                    .flex()
                    .gap(8.0)
                    .child(div().flex_1().min_w(0.0).truncate().child(text(label)))
                    .child(
                        div()
                            .text_color(theme::MUTED)
                            .child(text(format!("{:.0}%", share * 100.0))),
                    ),
                bar,
                theme::secondary_button("export-cancel", "Przerwij eksport")
                    .disabled(is_cancelled)
                    .disabled_style(|style| style.opacity(0.45))
                    .on_click(cx.listener(|this, _: &ClickEvent, cx| this.cancel_export(cx))),
            ];
        }
        let folder = export.folder.as_deref().map(Path::display);
        let folder = folder.map_or_else(|| "Folder nie jest wybrany".to_owned(), |folder| folder.to_string());
        let mut lines = vec![
            div()
                .flex()
                .items_center()
                .gap(8.0)
                .child(
                    div()
                        .flex_1()
                        .min_w(0.0)
                        .truncate()
                        .text_color(theme::MUTED)
                        .child(text(folder)),
                )
                .child(
                    theme::secondary_button("export-folder", "Zmień folder")
                        .no_shrink()
                        .on_click(cx.listener(|this, _: &ClickEvent, cx| this.choose_export_folder(false, cx))),
                ),
            theme::primary_button("export-start", "Eksportuj")
                .disabled(export.is_flipbook && !export.flipbook.options.is_possible())
                .on_click(
                    cx.listener(|this, _: &ClickEvent, cx| match this.export.folder.clone() {
                        Some(folder) => this.export_to(folder, cx),
                        None => this.choose_export_folder(true, cx),
                    }),
                ),
        ];
        if let Some(result) = &export.result {
            let (label, color) = match result {
                Ok(label) => (label, theme::GOOD),
                Err(label) => (label, theme::BAD),
            };
            lines.push(
                hint(label.clone())
                    .id("export-result")
                    .role(Role::Status, label.clone())
                    .text_color(color),
            );
        }
        lines
    }

    /// Asks whether files may be replaced.
    pub(super) fn export_question(&self, cx: &Context<'_, Self>) -> Option<Overlay> {
        let (_, count) = self.export.question.as_ref()?;
        let buttons =
            div()
                .flex()
                .justify_end()
                .gap(8.0)
                .child(theme::secondary_button("replace-cancel", "Anuluj").on_click(
                    cx.listener(|this, _: &ClickEvent, cx| this.set_export(|export| export.question = None, cx)),
                ))
                .child(
                    theme::primary_button("replace", "Zastąp").on_click(cx.listener(|this, _: &ClickEvent, cx| {
                        if let Some((job, _)) = this.export.question.take() {
                            this.start_export(ExportJob { replaces: true, ..job }, cx);
                        }
                    })),
                );
        let label =
            format!("W tym folderze są już pliki o takich nazwach ({count}). Eksport zapisze nowe w ich miejsce.");
        let card = theme::card()
            .child(div().text_size(15.0).weight(600).child(text("Zastąpić pliki?")))
            .child(div().text_color(theme::MUTED).wrap_text().child(text(label)))
            .child(buttons);
        Some(
            Overlay::new(card)
                .placement(Placement::Center)
                .modal()
                .backdrop(theme::CANVAS.opacity(0.6))
                .on_dismiss(cx.callback(|this, cx| this.set_export(|export| export.question = None, cx))),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sliders_go_there_and_back() {
        for range in [SCALES, DENSITIES] {
            for share in [0.0, 0.3, 1.0] {
                assert!((range.share_of(range.at(share)) - share).abs() < 1.0e-4);
            }
        }
        assert!(
            (SCALES.at(0.5) - 1.0).abs() < 1.0e-5,
            "the usual scale is in the middle"
        );
    }

    #[test]
    fn jobs_hold_what_was_chosen() {
        let count = |subject| {
            let project = Project::from(Preset::Smoke);
            let options = ExportOptions::Volume(VolumeOptions::default());
            let job = job(subject, "Próba".to_owned(), &project, options, PathBuf::new()).expect("whole effects");
            job.effects.len()
        };
        let counts = [Subject::Current, Subject::Examples].map(count);
        assert_eq!(counts, [1, Preset::ALL.len()]);
    }
}
