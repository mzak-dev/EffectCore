use std::time::Duration;

use effectcore_protocol::{FrameHeader, PROTOCOL_VERSION};
use wui::{
    Color, Div, InteractiveElement as _, LayoutStyled as _, ParentElement as _, Role, Styled as _, button, div, text,
};

use crate::supervisor::{EngineDetails, EngineStatus, RestartReason};
use crate::theme;

const WIDTH: f32 = 360.0;
const NAMES: f32 = 130.0;
/// Of this program, to compare it with the one of the engine.
const EDITOR_VERSION: &str = env!("CARGO_PKG_VERSION");
const UNKNOWN: &str = "–";

/// Color of the light in the status bar and what stands next to it.
pub(crate) fn describe(status: &EngineStatus) -> (Color, String) {
    match status {
        EngineStatus::Starting => (theme::BUSY, "Uruchamianie silnika…".to_owned()),
        EngineStatus::Running { adapter } => (theme::GOOD, format!("Silnik działa · {adapter}")),
        EngineStatus::Unresponsive => (theme::BAD, "Silnik nie odpowiada".to_owned()),
        EngineStatus::Stopped => (theme::BAD, "Silnik zakończył pracę".to_owned()),
        EngineStatus::Failed(_) => (theme::BAD, "Silnik nie działa".to_owned()),
    }
}

/// The button in the status bar that opens the popover.
pub(crate) fn status_button(status: &EngineStatus) -> Div {
    let (color, label) = describe(status);
    button("engine-status", label.clone())
        .flex()
        .items_center()
        .gap(8.0)
        .h(22.0)
        .px(8.0)
        .ml(-8.0)
        .rounded(5.0)
        .border(1.0)
        .border_color(Color::hexa(0x00000000))
        .hover(|style| style.bg(theme::HOVER).text_color(theme::TEXT))
        .active(|style| style.bg(theme::PRESSED))
        .focus_visible(|style| style.border_color(theme::ACCENT))
        .child(div().size(8.0).rounded(4.0).bg(color))
        .child(text(label))
}

/// Everything known about the engine. Only shows what the editor has already, so it never waits for the engine.
pub(crate) fn popover(
    status: &EngineStatus,
    details: &EngineDetails,
    header: &FrameHeader,
    rate: String,
    memory: Div,
    restart: Div,
) -> Div {
    let is_alive = matches!(status, EngineStatus::Starting | EngineStatus::Running { .. });
    let (color, label) = describe(status);
    let mut content = div()
        .id("engine-details")
        .role(Role::Dialog, "Szczegóły silnika")
        .occlude()
        .flex_col()
        .gap(5.0)
        .w(WIDTH)
        .p(14.0)
        .rounded(10.0)
        .border(1.0)
        .border_color(theme::BORDER_STRONG)
        .bg(theme::RAISED)
        .text_size(theme::SMALL)
        .text_color(theme::TEXT)
        .child(
            div()
                .flex()
                .items_center()
                .gap(8.0)
                .text_size(theme::TEXT_SIZE)
                .weight(600)
                .child(div().size(8.0).no_shrink().rounded(4.0).bg(color))
                .child(div().flex_1().min_w(0.0).wrap_text().child(text(label))),
        );
    if !is_alive {
        let silence = details.last_seen.map_or_else(
            || "Silnik nie zdążył się przedstawić.".to_owned(),
            |seen| {
                format!(
                    "Ostatnie znane wartości. Brak znaku życia od {} s.",
                    seen.elapsed().as_secs()
                )
            },
        );
        content = content.child(div().text_color(theme::BAD).wrap_text().child(text(silence)));
    }
    content = content.child(div().h(1.0).my(4.0).bg(theme::BORDER_STRONG));
    for (name, value, is_wrong) in rows(is_alive, details, header, rate) {
        content = content.child(
            div()
                .flex()
                .gap(12.0)
                .child(div().w(NAMES).no_shrink().text_color(theme::MUTED).child(text(name)))
                .child(
                    div()
                        .flex_1()
                        .min_w(0.0)
                        .wrap_text()
                        .text_right()
                        .text_color(if is_wrong { theme::BAD } else { theme::TEXT })
                        .child(text(value)),
                ),
        );
    }
    content
        .child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .mt(6.0)
                .child(div().text_color(theme::MUTED).child(text("Najwięcej na klatki")))
                .child(memory),
        )
        .child(div().mt(8.0).flex_col().child(restart))
}

/// Name and value of every line, and whether something is wrong with it.
fn rows(
    is_alive: bool,
    details: &EngineDetails,
    header: &FrameHeader,
    rate: String,
) -> Vec<(&'static str, String, bool)> {
    let hello = details.hello.as_ref();
    let known = |value: Option<String>| value.filter(|value| !value.is_empty()).unwrap_or(UNKNOWN.to_owned());
    let cells = |[x, y, z]: [u32; 3]| format!("{x} × {y} × {z}");
    let uptime = details.started.and_then(|started| {
        if is_alive {
            Some(started.elapsed())
        } else {
            details.last_seen.map(|seen| seen.saturating_duration_since(started))
        }
    });
    let version = hello.map(|hello| hello.engine_version.as_str());
    let (version, is_other_version) = compared(version, EDITOR_VERSION);
    let protocol = details.protocol.map(|protocol| protocol.to_string());
    let (protocol, is_other_protocol) = compared(protocol.as_deref(), &PROTOCOL_VERSION.to_string());
    let has_frame = header.width > 0;
    let mut rows = vec![
        ("Czas pracy", known(uptime.map(clock)), false),
        ("Wersja silnika", version, is_other_version),
        ("Wersja protokołu", protocol, is_other_protocol),
        (
            "Karta graficzna",
            known(hello.map(|hello| hello.adapter.clone())),
            false,
        ),
        (
            "Interfejs karty",
            known(hello.map(|hello| hello.backend.clone())),
            false,
        ),
        ("Sterownik", known(hello.map(|hello| hello.driver.clone())), false),
        ("Siatka", known(has_frame.then(|| cells(header.grid_size))), false),
        (
            "Siatka światła",
            known(hello.map(|hello| cells([hello.light_grid_size; 3]))),
            false,
        ),
        (
            "Rozmiar obrazu",
            known(has_frame.then(|| format!("{} × {}", header.width, header.height))),
            false,
        ),
        ("Klatki", known(has_frame.then_some(rate)), false),
        (
            "Czas GPU na klatkę",
            known(has_frame.then(|| format!("{} ms", decimal(header.gpu_ms)))),
            false,
        ),
        (
            "Symulacja klatki",
            known(
                (header.substeps > 0)
                    .then(|| format!("{} ms, kroki: {}", decimal(header.simulation_ms), header.substeps)),
            ),
            false,
        ),
        (
            "Klatki na karcie",
            known(has_frame.then(|| format!("{} z {} MB", header.memory, header.memory_limit))),
            false,
        ),
        (
            "Pamięć RAM",
            known(details.memory.map(|bytes| format!("{} MB", bytes / (1 << 20)))),
            false,
        ),
        (
            "Numer procesu",
            known(hello.map(|hello| hello.process_id.to_string())),
            false,
        ),
        ("Ponowne starty", details.restarts.to_string(), false),
    ];
    if let Some(reason) = details.last_restart {
        rows.push(("Ostatni powód", reason_text(reason), false));
    }
    rows
}

/// A version of the engine, together with the one of the editor when they differ.
fn compared(engine: Option<&str>, editor: &str) -> (String, bool) {
    match engine {
        None => (UNKNOWN.to_owned(), false),
        Some(engine) if engine == editor => (engine.to_owned(), false),
        Some(engine) => (format!("{engine} (edytor: {editor})"), true),
    }
}

fn reason_text(reason: RestartReason) -> String {
    match reason {
        RestartReason::Requested => "na życzenie".to_owned(),
        RestartReason::Unresponsive => "silnik nie odpowiadał".to_owned(),
        RestartReason::Stopped(None) => "proces się zakończył".to_owned(),
        // Windows writes the codes of crashes this way.
        RestartReason::Stopped(Some(code)) => format!("proces się zakończył (kod {code:#x})"),
        RestartReason::Failed => "nie udało się uruchomić".to_owned(),
    }
}

fn clock(time: Duration) -> String {
    let seconds = time.as_secs();
    format!("{}:{:02}:{:02}", seconds / 3600, seconds / 60 % 60, seconds % 60)
}

/// Written with a comma, as in Polish.
pub(crate) fn decimal(value: f32) -> String {
    format!("{value:.2}").replace('.', ",")
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use effectcore_protocol::Hello;

    use super::*;

    #[test]
    fn another_version_of_the_engine_stands_out() {
        let details = EngineDetails {
            hello: Some(Hello {
                engine_version: "9.9.9".to_owned(),
                ..Hello::default()
            }),
            protocol: Some(PROTOCOL_VERSION + 1),
            ..EngineDetails::default()
        };
        let wrong: Vec<_> = rows(true, &details, &FrameHeader::default(), String::new())
            .into_iter()
            .filter(|(.., is_wrong)| *is_wrong)
            .map(|(_, value, _)| value)
            .collect();
        let version = format!("9.9.9 (edytor: {EDITOR_VERSION})");
        let protocol = format!("{} (edytor: {PROTOCOL_VERSION})", PROTOCOL_VERSION + 1);
        assert_eq!(wrong, [version, protocol]);
    }

    #[test]
    fn the_time_stands_still_after_the_last_sign_of_life() {
        let now = Instant::now();
        let details = EngineDetails {
            started: now.checked_sub(Duration::from_secs(4000)),
            last_seen: now.checked_sub(Duration::from_secs(275)),
            ..EngineDetails::default()
        };
        let uptime = |is_alive| {
            rows(is_alive, &details, &FrameHeader::default(), String::new())[0]
                .1
                .clone()
        };
        assert_eq!(
            (uptime(true), uptime(false)),
            ("1:06:40".to_owned(), "1:02:05".to_owned())
        );
    }
}
