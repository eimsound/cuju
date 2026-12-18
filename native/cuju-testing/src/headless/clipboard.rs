//! In-memory clipboard double.

use cuju_platform::{Clipboard, PlatformError};

/// In-memory UTF-8 clipboard test double implementing [`cuju_platform::Clipboard`].
#[derive(Clone, Debug, Default)]
pub struct MemoryClipboard {
    text: Option<String>,
    get_count: usize,
    set_count: usize,
}

impl MemoryClipboard {
    /// Creates an empty clipboard.
    pub fn new() -> Self {
        Self::default()
    }

    /// Creates a clipboard pre-populated with `initial`.
    pub fn with_text(initial: impl Into<String>) -> Self {
        Self {
            text: Some(initial.into()),
            get_count: 0,
            set_count: 0,
        }
    }

    /// Peeks at the stored text without incrementing `get_count`.
    pub fn text(&self) -> Option<&str> {
        self.text.as_deref()
    }

    /// Clears clipboard contents.
    pub fn clear(&mut self) {
        self.text = None;
    }

    /// Number of times [`Clipboard::get_text`] was called.
    pub const fn get_count(&self) -> usize {
        self.get_count
    }

    /// Number of times [`Clipboard::set_text`] was called.
    pub const fn set_count(&self) -> usize {
        self.set_count
    }
}

impl Clipboard for MemoryClipboard {
    fn get_text(&mut self) -> Result<Option<String>, PlatformError> {
        self.get_count += 1;
        Ok(self.text.clone())
    }

    fn set_text(&mut self, text: &str) -> Result<(), PlatformError> {
        self.set_count += 1;
        self.text = Some(text.to_owned());
        Ok(())
    }
}
