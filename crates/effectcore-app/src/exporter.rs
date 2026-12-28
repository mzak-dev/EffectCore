//! Runs exports in a process of their own, so that nothing they do can hold up the window or the picture.

use std::io::{self, BufRead as _, BufReader, Write as _};
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::thread;
use std::time::{Duration, Instant};

use crossbeam_channel::{Receiver, Sender, bounded};
use effectcore_core::{ExportEvent, ExportJob};

/// How long a cancelled export may take to end by itself.
const PATIENCE: Duration = Duration::from_secs(10);

/// A running export. It is cancelled when this is dropped.
#[derive(Debug)]
pub(crate) struct Exporter {
    _cancel: Sender<()>,
}

impl Exporter {
    /// Starts the program of the engine for a job. The last event is always `Finished` or `Failed`.
    pub(crate) fn start(
        program: PathBuf,
        job: ExportJob,
        on_event: impl Fn(ExportEvent) + Send + 'static,
    ) -> io::Result<Self> {
        let (cancel, is_cancelled) = bounded(0);
        thread::Builder::new()
            .name("effectcore-export".to_owned())
            .spawn(move || {
                if let Err(error) = follow(program, &job, is_cancelled, &on_event) {
                    tracing::error!(%error, "the export could not be started");
                    on_event(ExportEvent::Failed(error.to_string()));
                }
            })?;
        Ok(Self { _cancel: cancel })
    }
}

fn follow(
    program: PathBuf,
    job: &ExportJob,
    is_cancelled: Receiver<()>,
    on_event: &dyn Fn(ExportEvent),
) -> io::Result<()> {
    let mut line = serde_json::to_string(job)?;
    line.push('\n');
    let mut command = Command::new(program);
    command
        .args(["export", "-"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt as _;
        const BELOW_NORMAL_PRIORITY_CLASS: u32 = 0x4000;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        command.creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS);
    }
    let mut child = command.spawn()?;
    let output = child.stdout.take();
    thread::Builder::new()
        .name("effectcore-export-end".to_owned())
        .spawn(move || feed(child, &line, &is_cancelled))?;
    let mut has_ended = false;
    for line in output.into_iter().flat_map(|output| BufReader::new(output).lines()) {
        match serde_json::from_str(&line?) {
            Ok(event) => {
                has_ended |= matches!(event, ExportEvent::Finished | ExportEvent::Failed(_));
                on_event(event);
            }
            Err(error) => tracing::warn!(%error, "the export said something strange"),
        }
    }
    if !has_ended {
        on_event(ExportEvent::Failed("proces eksportu nagle się zakończył".to_owned()));
    }
    Ok(())
}

/// Gives the job to the process and stays until nobody wants the export any more, or it is over.
fn feed(mut child: Child, job: &str, is_cancelled: &Receiver<()>) {
    let mut input = child.stdin.take();
    if let Some(Err(error)) = input.as_mut().map(|input| input.write_all(job.as_bytes())) {
        tracing::warn!(%error, "the export does not take its job");
    }
    // Nothing is ever sent; the other end is dropped.
    let _ = is_cancelled.recv();
    // Closing the input tells the process to stop.
    drop(input);
    let asked = Instant::now();
    while matches!(child.try_wait(), Ok(None)) {
        if asked.elapsed() > PATIENCE {
            tracing::warn!("the export does not end by itself");
            let _ = child.kill();
            let _ = child.wait();
            return;
        }
        thread::sleep(Duration::from_millis(50));
    }
}
