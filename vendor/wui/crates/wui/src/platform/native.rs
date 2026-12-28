/// Whether shortcuts use the Command key.
pub(crate) fn is_mac() -> bool {
    cfg!(target_os = "macos")
}

/// The clipboard shared with other applications, opened when it is needed.
#[derive(Default)]
pub(crate) struct SystemClipboard(Option<arboard::Clipboard>);

impl SystemClipboard {
    fn open(&mut self) -> Option<&mut arboard::Clipboard> {
        if self.0.is_none() {
            match arboard::Clipboard::new() {
                Ok(opened) => self.0 = Some(opened),
                Err(error) => tracing::warn!(%error, "the clipboard is not available"),
            }
        }
        self.0.as_mut()
    }

    pub(crate) fn write(&mut self, text: String) {
        if let Some(clipboard) = self.open()
            && let Err(error) = clipboard.set_text(text)
        {
            tracing::warn!(%error, "the clipboard could not be written");
        }
    }

    pub(crate) fn read(&mut self) -> Option<String> {
        self.open()?.get_text().ok()
    }
}
