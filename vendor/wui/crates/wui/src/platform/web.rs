use std::cell::OnceCell;

thread_local! {
    static IS_MAC: OnceCell<bool> = const { OnceCell::new() };
}

/// Whether shortcuts use the Command key.
pub(crate) fn is_mac() -> bool {
    IS_MAC.with(|is_mac| {
        *is_mac.get_or_init(|| {
            let platform = web_sys::window().and_then(|window| window.navigator().platform().ok());
            platform.is_some_and(|name| name.starts_with("Mac") || name.starts_with("iP"))
        })
    })
}

/// The clipboard of the browser. It can be written, but its content only arrives when the user pastes.
#[derive(Default)]
pub(crate) struct SystemClipboard(Option<String>);

impl SystemClipboard {
    pub(crate) fn write(&mut self, text: String) {
        if let Some(window) = web_sys::window().filter(web_sys::Window::is_secure_context) {
            let written = window.navigator().clipboard().write_text(&text);
            wasm_bindgen_futures::spawn_local(async move {
                if wasm_bindgen_futures::JsFuture::from(written).await.is_err() {
                    tracing::warn!("the clipboard could not be written");
                }
            });
        }
        self.0 = Some(text);
    }

    pub(crate) fn receive(&mut self, text: String) {
        self.0 = Some(text);
    }

    pub(crate) fn read(&mut self) -> Option<String> {
        self.0.clone()
    }
}
