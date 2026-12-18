//! The UI and monospace font families the user chose in their desktop's settings.

mod parse;
mod sources;

pub use parse::pango_family;
pub use sources::{DesktopFontSource, FontEnvironment};

use parse::{is_generic_family, without_style_prefix};

/// A UI and a monospace font family; `None` where nothing is chosen.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FontFamilies {
    pub ui: Option<String>,
    pub monospace: Option<String>,
}

/// Where this desktop keeps its fonts, in the order the places are consulted.
#[derive(Clone, Debug)]
pub struct DesktopFonts {
    sources: Vec<DesktopFontSource>,
}

impl DesktopFonts {
    /// Reads the running desktop's font configuration files.
    pub fn detect() -> Self {
        Self::from_environment(&FontEnvironment::current(), &|path| {
            std::fs::read_to_string(path).ok()
        })
    }

    /// The UI and the monospace family, each from the first source naming an installed font.
    ///
    /// `portal` holds the families the desktop portal last reported.
    pub fn resolve(
        &self,
        portal: &FontFamilies,
        is_installed: &dyn Fn(&str) -> bool,
    ) -> FontFamilies {
        let usable = |family: &String| !is_generic_family(family) && is_installed(family);
        let first_usable = |choice: fn(&FontFamilies) -> &Option<String>| {
            self.sources
                .iter()
                .filter_map(|source| match source {
                    DesktopFontSource::Config(families) => choice(families).clone(),
                    DesktopFontSource::Portal => choice(portal).clone(),
                })
                .find_map(|family| {
                    std::iter::successors(Some(family), |family| without_style_prefix(family))
                        .find(usable)
                })
        };
        FontFamilies {
            ui: first_usable(|families| &families.ui),
            monospace: first_usable(|families| &families.monospace),
        }
    }
}

#[cfg(test)]
mod tests;
