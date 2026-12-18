//! Which font settings each desktop has, and reading the ones kept in files.

use std::env;
use std::path::{Path, PathBuf};

use super::parse::{hypr_value, ini_value, pango_family, qt_family};
use super::{DesktopFonts, FontFamilies};

/// One place that may name the desktop's fonts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DesktopFontSource {
    /// A configuration file's fonts, or a desktop's built-in defaults.
    Config(FontFamilies),
    /// `org.gnome.desktop.interface` settings reported by the desktop portal.
    Portal,
}

/// Process environment that decides where fonts are configured.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FontEnvironment {
    /// `XDG_CURRENT_DESKTOP`
    pub current_desktop: String,
    /// `QT_QPA_PLATFORMTHEME`
    pub qt_platform_theme: String,
    /// `XDG_CONFIG_HOME`
    pub config_home: PathBuf,
    /// `XDG_CONFIG_DIRS`
    pub config_directories: Vec<PathBuf>,
}

impl FontEnvironment {
    /// The environment of this process.
    pub fn current() -> Self {
        let read_environment_variable = |name| env::var(name).unwrap_or_default();
        let config_home = env::var_os("XDG_CONFIG_HOME")
            .filter(|directory| !directory.is_empty())
            .map(PathBuf::from)
            .or_else(|| env::home_dir().map(|home| home.join(".config")))
            .unwrap_or_default();
        let config_directories = env::var_os("XDG_CONFIG_DIRS")
            .filter(|directories| !directories.is_empty())
            .unwrap_or_else(|| "/etc/xdg".into());
        Self {
            current_desktop: read_environment_variable("XDG_CURRENT_DESKTOP"),
            qt_platform_theme: read_environment_variable("QT_QPA_PLATFORMTHEME"),
            config_home,
            config_directories: env::split_paths(&config_directories).collect(),
        }
    }

    fn desktop(&self) -> Desktop {
        self.current_desktop
            .split(':')
            .find_map(Desktop::from_name)
            .unwrap_or(Desktop::Other)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Desktop {
    Kde,
    Gnome,
    Hyprland,
    Other,
}

impl Desktop {
    fn from_name(name: &str) -> Option<Self> {
        match name.trim().to_ascii_lowercase().as_str() {
            "kde" => Some(Self::Kde),
            "gnome" | "gnome-classic" | "cinnamon" | "x-cinnamon" | "unity" | "budgie" => {
                Some(Self::Gnome)
            }
            "hyprland" => Some(Self::Hyprland),
            _ => None,
        }
    }
}

type ReadFile<'a> = &'a dyn Fn(&Path) -> Option<String>;

impl DesktopFonts {
    /// The font sources of the desktop `environment` describes, reading files with `read`.
    pub fn from_environment(environment: &FontEnvironment, read: ReadFile<'_>) -> Self {
        let sources = match environment.desktop() {
            Desktop::Kde => {
                let mut sources = kdeglobals(environment, read);
                sources.push(plasma_defaults());
                sources
            }
            Desktop::Gnome => vec![DesktopFontSource::Portal],
            Desktop::Hyprland => compositor_sources(environment, read, hyprtoolkit(environment, read)),
            Desktop::Other => compositor_sources(environment, read, None),
        };
        Self { sources }
    }
}

/// Sources of a desktop without font settings of its own, where Qt and GTK theming tools set them.
fn compositor_sources(
    environment: &FontEnvironment,
    read: ReadFile<'_>,
    own: Option<DesktopFontSource>,
) -> Vec<DesktopFontSource> {
    let mut sources = qt_platform_theme(environment, read);
    sources.extend(own);
    sources.push(DesktopFontSource::Portal);
    for directory in ["gtk-3.0", "gtk-4.0"] {
        let path = environment.config_home.join(directory).join("settings.ini");
        sources.extend(read(&path).map(|text| {
            DesktopFontSource::Config(FontFamilies {
                ui: ini_value(&text, "Settings", "gtk-font-name").and_then(pango_family),
                monospace: None,
            })
        }));
    }
    sources
}

fn qt_platform_theme(environment: &FontEnvironment, read: ReadFile<'_>) -> Vec<DesktopFontSource> {
    environment
        .qt_platform_theme
        .split(':')
        .flat_map(|theme| match theme.trim() {
            name @ ("qt6ct" | "qt5ct") => {
                let path = environment.config_home.join(name).join(format!("{name}.conf"));
                let text = read(&path);
                Vec::from_iter(text.map(|text| qt_fonts(&text, "Fonts", "general")))
            }
            "hyprqt6engine" => {
                let path = environment.config_home.join("hypr/hyprqt6engine.conf");
                let text = read(&path);
                Vec::from_iter(text.map(|text| hypr_fonts(&text, "theme:font", "theme:font_fixed")))
            }
            "kde" => kdeglobals(environment, read),
            _ => Vec::new(),
        })
        .collect()
}

/// `kdeglobals` of the user, then of the system.
fn kdeglobals(environment: &FontEnvironment, read: ReadFile<'_>) -> Vec<DesktopFontSource> {
    std::iter::once(&environment.config_home)
        .chain(&environment.config_directories)
        .filter_map(|directory| read(&directory.join("kdeglobals")))
        .map(|text| qt_fonts(&text, "General", "font"))
        .collect()
}

/// What Plasma uses while `kdeglobals` names no font.
fn plasma_defaults() -> DesktopFontSource {
    DesktopFontSource::Config(FontFamilies {
        ui: Some(String::from("Noto Sans")),
        monospace: Some(String::from("Hack")),
    })
}

fn hyprtoolkit(environment: &FontEnvironment, read: ReadFile<'_>) -> Option<DesktopFontSource> {
    let text = read(&environment.config_home.join("hypr/hyprtoolkit.conf"))?;
    Some(hypr_fonts(&text, "font_family", "font_family_monospace"))
}

/// Qt font strings of `section`, under `ui_key` and `fixed`.
fn qt_fonts(text: &str, section: &str, ui_key: &str) -> DesktopFontSource {
    let family = |key| ini_value(text, section, key).and_then(qt_family);
    DesktopFontSource::Config(FontFamilies {
        ui: family(ui_key),
        monospace: family("fixed"),
    })
}

fn hypr_fonts(text: &str, ui_key: &str, monospace_key: &str) -> DesktopFontSource {
    let family = |key| hypr_value(text, key).map(str::to_owned);
    DesktopFontSource::Config(FontFamilies {
        ui: family(ui_key),
        monospace: family(monospace_key),
    })
}
