//! Deterministic headless [`cuju_platform::Platform`] and test doubles for repeatable UI tests.

mod clipboard;
mod clock;
mod inject;
mod platform;
mod popup;
mod registry;
mod text_field;
mod text_system;
mod waker;
mod window;

pub use clipboard::MemoryClipboard;
pub use clock::ManualClock;
pub use platform::HeadlessPlatform;
pub use popup::{HeadlessPopup, resolve_popup_placement};
pub use text_field::TestNativeTextField;
pub use text_system::MonospaceTextSystem;
pub use waker::HeadlessWaker;
pub use window::HeadlessWindow;
