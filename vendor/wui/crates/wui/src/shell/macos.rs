use objc2::{MainThreadMarker, MainThreadOnly};
use objc2_app_kit::{NSToolbar, NSView, NSWindowToolbarStyle, NSWorkspace};
use winit::raw_window_handle::{HasWindowHandle, RawWindowHandle};
use winit::window::Window;

/// Whether "Reduce motion" is on in the settings of the system.
pub(super) fn reduces_motion() -> bool {
    NSWorkspace::sharedWorkspace().accessibilityDisplayShouldReduceMotion()
}

/// Gives the window the taller title bar of apps with a toolbar, which also centers the window buttons in it.
pub(super) fn use_tall_title_bar(window: &Window) {
    let Some(thread) = MainThreadMarker::new() else { return };
    let Ok(handle) = window.window_handle() else { return };
    let RawWindowHandle::AppKit(handle) = handle.as_raw() else {
        return;
    };
    // SAFETY: winit guarantees that the handle points to a live `NSView` as long as `window` is borrowed, and this is
    // the main thread.
    let view: &NSView = unsafe { handle.ns_view.cast().as_ref() };
    if let Some(window) = view.window() {
        let toolbar = NSToolbar::init(NSToolbar::alloc(thread));
        window.setToolbar(Some(&toolbar));
        window.setToolbarStyle(NSWindowToolbarStyle::UnifiedCompact);
    }
}
