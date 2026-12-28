use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};
use std::{fs, io};

use effectcore_core::{NodeKind, Preset, Project, ProjectError};
use wui::{
    App, ClickEvent, Context, InteractiveElement as _, LayoutStyled as _, Overlay, ParentElement as _, PathPrompt,
    Placement, PlatformRequest, Styled as _, Task, div, text,
};

use super::Editor;
use super::graph::GraphView;
use super::timeline::TimelineView;
use crate::history::History;
use crate::theme;

const NEW_NAME: &str = "Efekt.effectcore";
/// How long a message stays.
const NOTICE: Duration = Duration::from_secs(5);

/// How often the file of the project is looked at.
const LOOK: Duration = Duration::from_millis(500);

/// What is known about the file of the project.
#[derive(Debug, Default)]
pub(super) struct Watch {
    /// The file and when it had been changed when it was read last.
    seen: Option<(PathBuf, SystemTime)>,
    next: Option<Task>,
}

/// What is done with the window once the changes are safe.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Next {
    Close,
    Preset(Preset),
    Open,
}

/// Why a file could not be opened.
#[derive(Debug, thiserror::Error)]
enum OpenError {
    #[error("Nie udało się otworzyć pliku: {0}")]
    Unreadable(#[from] io::Error),
    #[error("To nie jest projekt EffectCore albo plik jest uszkodzony.")]
    NoProject,
    #[error("Ten projekt zapisała nowsza wersja programu.")]
    Newer,
}

fn read(path: &Path) -> Result<Project, OpenError> {
    let json = match fs::read_to_string(path) {
        Err(error) if error.kind() == io::ErrorKind::InvalidData => return Err(OpenError::NoProject),
        json => json?,
    };
    Project::from_json(&json).map_err(|error| match error {
        ProjectError::Newer(_) => OpenError::Newer,
        _ => OpenError::NoProject,
    })
}

/// Writes a file beside the old one first, so that a full disk or a crash cannot destroy both.
fn write(path: &Path, json: &str) -> io::Result<()> {
    let mut name = path.file_name().unwrap_or_default().to_owned();
    name.push(".new");
    let new = path.with_file_name(name);
    fs::write(&new, json)?;
    fs::rename(&new, path)
}

impl Editor {
    /// Whether there is something that is not in a file.
    pub(super) fn is_changed(&self) -> bool {
        self.project != self.saved
    }

    /// Name of the effect in the title.
    pub(super) fn name(&self) -> String {
        let file = self.path.as_deref().and_then(Path::file_stem);
        match (file, self.preset) {
            (Some(name), _) => name.to_string_lossy().into_owned(),
            (None, Some(preset)) => preset.label().to_owned(),
            (None, None) => "Efekt".to_owned(),
        }
    }

    /// Does something that would lose the changes, after asking about them.
    pub(super) fn leave(&mut self, next: Next, cx: &mut Context<'_, Self>) {
        if self.is_changed() {
            self.question = Some(next);
            cx.notify();
        } else {
            self.go_on(next, cx);
        }
    }

    fn go_on(&mut self, next: Next, cx: &mut Context<'_, Self>) {
        match next {
            Next::Close => cx.quit(),
            Next::Preset(preset) => self.replace(Project::from(preset), Some(preset), None, cx),
            Next::Open => self.choose_file(cx),
        }
    }

    /// Shows another effect from its start.
    fn replace(&mut self, project: Project, preset: Option<Preset>, path: Option<PathBuf>, cx: &mut Context<'_, Self>) {
        self.saved = project.clone();
        self.project = project;
        self.preset = preset;
        self.path = path;
        self.selected = self.project.graph.first(NodeKind::Emitter).map(|node| node.id);
        self.timeline = TimelineView::default();
        self.graph = GraphView::default();
        self.history = History::new();
        self.update_plan(cx);
        self.seek(0, cx);
    }

    fn choose_file(&mut self, cx: &mut Context<'_, Self>) {
        let editor = cx.weak();
        let callback = move |path: Option<PathBuf>, cx: &mut App| {
            if let Some(path) = path {
                editor.update(cx, |_, cx| Self::open_file(path, cx));
            }
        };
        cx.request(PlatformRequest::Prompt(PathPrompt {
            folder: false,
            save_as: None,
            directory: self.folder(),
            callback: Box::new(callback),
        }));
    }

    /// Opens a project, unless it cannot be read; then the current one stays.
    pub fn open_file(path: PathBuf, cx: &mut Context<'_, Self>) {
        let file = path.clone();
        cx.spawn(
            move || read(&file),
            |this, project, cx| match project {
                Ok(project) => this.replace(project, None, Some(path), cx),
                Err(error) => this.notify_user(error.to_string(), cx),
            },
        )
        .detach();
    }

    /// Shows the project anew whenever another program changes its file, unless there are changes that are not saved.
    pub(super) fn watch_file(&mut self, cx: &mut Context<'_, Self>) {
        let Some(path) = self.path.clone() else {
            self.watch.next = Some(cx.after(LOOK, Self::watch_file));
            return;
        };
        let seen = self.watch.seen.clone();
        let look = move || {
            let time = fs::metadata(&path).and_then(|data| data.modified()).ok()?;
            let now = Some((path, time));
            if now == seen {
                return None;
            }
            // A file that is written at this moment is whole the next time.
            let (path, _) = now.as_ref()?;
            let project = read(path).ok()?;
            Some((now, project))
        };
        let task = cx.spawn(look, |this, news, cx| {
            if let Some((seen, project)) = news
                && this.path.as_ref() == seen.as_ref().map(|(path, _)| path)
            {
                this.watch.seen = seen;
                if project != this.saved {
                    this.take_over(project, cx);
                }
            }
            this.watch.next = Some(cx.after(LOOK, Self::watch_file));
        });
        self.watch.next = Some(task);
    }

    fn take_over(&mut self, project: Project, cx: &mut Context<'_, Self>) {
        if self.is_changed() {
            self.notify_user(
                "Inny program zmienił ten plik. Nie wczytano go, bo masz niezapisane zmiany.".to_owned(),
                cx,
            );
            return;
        }
        let path = self.path.take();
        self.replace(project, None, path, cx);
        self.notify_user("Wczytano zmieniony plik".to_owned(), cx);
    }

    /// Saves to the file of the project, or asks for one.
    pub(super) fn save(&mut self, asks: bool, next: Option<Next>, cx: &mut Context<'_, Self>) {
        if let Some(path) = self.path.clone().filter(|_| !asks) {
            self.save_file(path, next, cx);
            return;
        }
        let name = self.path.as_deref().and_then(Path::file_name);
        let name = name.map_or_else(|| NEW_NAME.to_owned(), |name| name.to_string_lossy().into_owned());
        let editor = cx.weak();
        let callback = move |path: Option<PathBuf>, cx: &mut App| {
            if let Some(path) = path {
                editor.update(cx, |this, cx| this.save_file(path, next, cx));
            }
        };
        cx.request(PlatformRequest::Prompt(PathPrompt {
            folder: false,
            save_as: Some(name),
            directory: self.folder(),
            callback: Box::new(callback),
        }));
    }

    /// Saves the project to a file.
    pub fn save_to(&mut self, path: PathBuf, cx: &mut Context<'_, Self>) {
        self.save_file(path, None, cx);
    }

    fn save_file(&mut self, path: PathBuf, next: Option<Next>, cx: &mut Context<'_, Self>) {
        let project = self.project.clone();
        let file = path.clone();
        cx.spawn(
            move || {
                let json = project.to_json().map_err(io::Error::other)?;
                write(&file, &json).map(|()| project)
            },
            move |this, saved, cx| match saved {
                Ok(project) => {
                    this.saved = project;
                    this.path = Some(path);
                    this.notify_user("Zapisano".to_owned(), cx);
                    if let Some(next) = next {
                        // Something may have changed in the meantime.
                        this.leave(next, cx);
                    }
                }
                Err(error) => this.notify_user(format!("Nie udało się zapisać: {error}"), cx),
            },
        )
        .detach();
    }

    pub(super) fn folder(&self) -> Option<PathBuf> {
        self.path.as_deref().and_then(Path::parent).map(Path::to_owned)
    }

    fn notify_user(&mut self, notice: String, cx: &mut Context<'_, Self>) {
        let hide = cx.after(NOTICE, |this, cx| {
            this.notice = None;
            cx.notify();
        });
        self.notice = Some((notice, hide));
        cx.notify();
    }

    /// Asks what to do with changes that are not saved.
    pub(super) fn question(&self, cx: &Context<'_, Self>) -> Option<Overlay> {
        let next = self.question?;
        let answer = |this: &mut Self| this.question = None;
        let buttons = div()
            .flex()
            .justify_end()
            .gap(8.0)
            .child(
                theme::secondary_button("question-cancel", "Anuluj").on_click(cx.listener(
                    move |this, _: &ClickEvent, cx| {
                        answer(this);
                        cx.notify();
                    },
                )),
            )
            .child(
                theme::secondary_button("question-drop", "Nie zapisuj").on_click(cx.listener(
                    move |this, _: &ClickEvent, cx| {
                        answer(this);
                        this.go_on(next, cx);
                        cx.notify();
                    },
                )),
            )
            .child(theme::primary_button("question-save", "Zapisz").on_click(cx.listener(
                move |this, _: &ClickEvent, cx| {
                    answer(this);
                    this.save(false, Some(next), cx);
                    cx.notify();
                },
            )));
        let card = theme::card()
            .child(div().text_size(15.0).weight(600).child(text("Zapisać zmiany?")))
            .child(
                div()
                    .text_color(theme::MUTED)
                    .wrap_text()
                    .child(text(format!("Bez zapisu stracisz zmiany w „{}”.", self.name()))),
            )
            .child(buttons);
        Some(
            Overlay::new(card)
                .placement(Placement::Center)
                .modal()
                .backdrop(theme::CANVAS.opacity(0.6))
                .on_dismiss(cx.callback(move |this, cx| {
                    answer(this);
                    cx.notify();
                })),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn files_are_replaced_and_wrong_ones_are_refused() {
        let folder = std::env::temp_dir().join(format!("effectcore-test-{}", std::process::id()));
        fs::create_dir_all(&folder).expect("made");
        let path = folder.join("a.effectcore");
        assert!(matches!(read(&path), Err(OpenError::Unreadable(_))));
        let project = Project::from(Preset::SmallExplosion);
        for _ in 0..2 {
            write(&path, &project.to_json().expect("text")).expect("written");
            assert_eq!(read(&path).expect("read"), project);
        }
        assert_eq!(
            fs::read_dir(&folder).expect("read").count(),
            1,
            "nothing is left behind"
        );
        for wrong in [b"\xff\xfe".as_slice(), b"{}"] {
            fs::write(&path, wrong).expect("written");
            assert!(matches!(read(&path), Err(OpenError::NoProject)));
        }
        fs::remove_dir_all(&folder).expect("removed");
    }
}
