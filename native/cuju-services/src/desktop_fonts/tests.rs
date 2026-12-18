//! Font name parsing, and the families each desktop resolves to.

use std::path::{Path, PathBuf};

use super::parse::{hypr_value, ini_value, is_generic_family, pango_family, qt_family};
use super::{DesktopFonts, FontEnvironment, FontFamilies};

const INSTALLED: &[&str] = &[
    "Noto Sans",
    "Hack",
    "Cantarell",
    "JetBrains Mono",
    "Inter",
    "Fira Code",
    "Poster Ultra",
];

/// One desktop session and the `(ui, mono)` families it must give.
#[derive(Default)]
struct Case {
    name: &'static str,
    desktop: &'static str,
    qt_theme: &'static str,
    files: &'static [(&'static str, &'static str)],
    portal: (&'static str, &'static str),
    expected: (&'static str, &'static str),
}

fn environment(desktop: &str, qt_theme: &str) -> FontEnvironment {
    FontEnvironment {
        current_desktop: desktop.to_owned(),
        qt_platform_theme: qt_theme.to_owned(),
        config_home: PathBuf::from("/home/.config"),
        config_directories: vec![PathBuf::from("/kdedefaults"), PathBuf::from("/etc/xdg")],
    }
}

fn check(cases: &[Case]) {
    for case in cases {
        let read = |path: &Path| {
            let file = case.files.iter().find(|(name, _)| Path::new(name) == path);
            file.map(|(_, text)| (*text).to_owned())
        };
        let fonts = DesktopFonts::from_environment(&environment(case.desktop, case.qt_theme), &read);
        let portal = FontFamilies {
            ui: pango_family(case.portal.0),
            monospace: pango_family(case.portal.1),
        };
        let resolved = fonts.resolve(&portal, &|family| {
            INSTALLED.iter().any(|name| name.eq_ignore_ascii_case(family))
        });
        assert_eq!(
            (
                resolved.ui.as_deref().unwrap_or_default(),
                resolved.monospace.as_deref().unwrap_or_default()
            ),
            case.expected,
            "{}",
            case.name
        );
    }
}

#[test]
fn kde_uses_kdeglobals_then_plasma_defaults() {
    const GTK_ON_KDE: (&str, &str) = ("Cantarell 11", "Fira Code 11");
    check(&[
        Case {
            name: "nothing configured",
            desktop: "KDE",
            files: &[("/home/.config/kdeglobals", "[General]\nColorScheme=Breeze\n")],
            portal: GTK_ON_KDE,
            expected: ("Noto Sans", "Hack"),
            ..Case::default()
        },
        Case {
            name: "user kdeglobals",
            desktop: "KDE",
            files: &[
                (
                    "/home/.config/kdeglobals",
                    "[General]\nfont=Inter,10,-1,5,50,0,0,0,0,0\nfixed=JetBrains Mono,10,-1,5,400,0\n",
                ),
                ("/etc/xdg/kdeglobals", "[General]\nfont=Cantarell,10\n"),
            ],
            portal: GTK_ON_KDE,
            expected: ("Inter", "JetBrains Mono"),
            ..Case::default()
        },
        Case {
            name: "look-and-feel defaults fill what the user left out",
            desktop: "kde",
            files: &[
                ("/home/.config/kdeglobals", "[General]\nfixed=Not Installed,10\n"),
                ("/kdedefaults/kdeglobals", "[General]\nfont=Cantarell,10\nfixed=Fira Code,10\n"),
            ],
            expected: ("Cantarell", "Fira Code"),
            ..Case::default()
        },
    ]);
}

#[test]
fn gnome_schema_desktops_use_the_portal() {
    let portal = ("Cantarell 11", "JetBrains Mono Medium 11");
    let gtk: &[(&str, &str)] = &[(
        "/home/.config/gtk-3.0/settings.ini",
        "[Settings]\ngtk-font-name=Inter 10\n",
    )];
    for desktop in ["GNOME", "ubuntu:GNOME", "X-Cinnamon", "Unity", "Budgie:GNOME"] {
        check(&[
            Case {
                name: desktop,
                desktop,
                files: gtk,
                portal,
                expected: ("Cantarell", "JetBrains Mono"),
                ..Case::default()
            },
            Case {
                name: "generic and missing names leave it to fontconfig",
                desktop,
                files: gtk,
                portal: ("Adwaita Sans 11", "Monospace 11"),
                expected: ("", ""),
                ..Case::default()
            },
        ]);
    }
}

const HYPRTOOLKIT: (&str, &str) = (
    "/home/.config/hypr/hyprtoolkit.conf",
    "font_family = Cantarell # ui\nfont_family_monospace = Fira Code\n",
);
const HYPRQT6ENGINE: (&str, &str) = (
    "/home/.config/hypr/hyprqt6engine.conf",
    "theme {\n  font = Inter\n  font_fixed = JetBrains Mono\n}\n",
);
const GTK3: (&str, &str) = (
    "/home/.config/gtk-3.0/settings.ini",
    "[Settings]\ngtk-font-name=Noto Sans,  10\n",
);
const GTK4: (&str, &str) = (
    "/home/.config/gtk-4.0/settings.ini",
    "[Settings]\ngtk-font-name=Cantarell 10\n",
);
const QT6CT: (&str, &str) = (
    "/home/.config/qt6ct/qt6ct.conf",
    "[Fonts]\nfixed=\"JetBrains Mono,10,-1,5,50,0,0,0,0,0\"\ngeneral=\"Inter,10,-1,5,50,0,0,0,0,0\"\n",
);

#[test]
fn hyprland_prefers_the_qt_theme_then_hyprtoolkit_then_the_portal_then_gtk() {
    check(&[
        Case {
            name: "hyprqt6engine",
            desktop: "Hyprland",
            qt_theme: "hyprqt6engine",
            files: &[HYPRQT6ENGINE, HYPRTOOLKIT, GTK3],
            portal: ("Cantarell 11", "Hack 11"),
            expected: ("Inter", "JetBrains Mono"),
        },
        Case {
            name: "hyprtoolkit; the engine's file is ignored unless it is the Qt theme",
            desktop: "Hyprland",
            files: &[HYPRQT6ENGINE, HYPRTOOLKIT, GTK3],
            portal: ("Inter 11", "Hack 11"),
            expected: ("Cantarell", "Fira Code"),
            ..Case::default()
        },
        Case {
            name: "a key hyprtoolkit leaves out comes from the portal",
            desktop: "Hyprland",
            files: &[(HYPRTOOLKIT.0, "font_family = Inter\n"), GTK3],
            portal: ("Cantarell 11", "Hack 11"),
            expected: ("Inter", "Hack"),
            ..Case::default()
        },
        Case {
            name: "no portal",
            desktop: "Hyprland",
            files: &[GTK3, GTK4],
            expected: ("Noto Sans", ""),
            ..Case::default()
        },
    ]);
}

#[test]
fn niri_and_other_compositors_use_the_qt_theme_then_the_portal_then_gtk() {
    for desktop in ["niri", "sway", "wlroots:river", ""] {
        check(&[
            Case {
                name: "qt6ct",
                desktop,
                qt_theme: "qt6ct",
                files: &[QT6CT, HYPRTOOLKIT, GTK3],
                portal: ("Cantarell 11", "Hack 11"),
                expected: ("Inter", "JetBrains Mono"),
            },
            Case {
                name: "kde platform theme",
                desktop,
                qt_theme: "kde",
                files: &[("/home/.config/kdeglobals", "[General]\nfixed=Hack,10\n")],
                portal: ("Cantarell 11", "Fira Code 11"),
                expected: ("Cantarell", "Hack"),
            },
            Case {
                name: "portal",
                desktop,
                qt_theme: "gtk3",
                files: &[QT6CT, HYPRTOOLKIT, GTK3],
                portal: ("Cantarell 11", "Hack 11"),
                expected: ("Cantarell", "Hack"),
            },
            Case {
                name: "gtk settings, the UI font only",
                desktop,
                files: &[(GTK3.0, "[Settings]\ngtk-font-name=Sans 10\n"), GTK4],
                portal: ("Sans 10", "Monospace 10"),
                expected: ("Cantarell", ""),
                ..Case::default()
            },
            Case {
                name: "nothing at all",
                desktop,
                ..Case::default()
            },
        ]);
    }
}

#[test]
fn pango_descriptions_give_their_family() {
    for (description, family) in [
        ("Noto Sans,  10", "Noto Sans"),
        ("Noto Sans 10", "Noto Sans"),
        ("JetBrains Mono Medium 11", "JetBrains Mono"),
        ("Inter Semi-Bold Italic 11.5", "Inter"),
        ("Source Code Pro", "Source Code Pro"),
        ("Arial Black, 12", "Arial Black"),
        ("DejaVu Sans Ultra-Condensed 9px", "DejaVu Sans"),
        ("Cantarell 11 @wght=300", "Cantarell"),
        ("Black", "Black"),
    ] {
        assert_eq!(pango_family(description).as_deref(), Some(family), "{description}");
    }
    assert_eq!(pango_family(""), None);
    assert_eq!(pango_family(" , 10"), None);
}

#[test]
fn two_word_styles_are_not_part_of_the_family() {
    for (ui, monospace, expected) in [
        ("Inter Extra Light 11", "Fira Code Semi Bold 11", ("Inter", "Fira Code")),
        ("Inter Ultra Condensed", "Fira Code Demi Bold Italic 9", ("Inter", "Fira Code")),
        ("Inter Extra Light Semi Condensed 11", "Hack Ultra Heavy 10", ("Inter", "Hack")),
        // A family that really ends in such a word
        ("Poster Ultra Bold 11", "Poster Ultra 11", ("Poster Ultra", "Poster Ultra")),
        ("Missing Extra Bold 11", "Monospace Semi Bold 11", ("", "")),
    ] {
        check(&[Case {
            name: ui,
            desktop: "GNOME",
            portal: (ui, monospace),
            expected,
            ..Case::default()
        }]);
    }
}

#[test]
fn qt_font_strings_give_their_family() {
    for (font, family) in [
        ("Hack,10,-1,5,50,0,0,0,0,0", Some("Hack")),
        ("Noto Sans,10,-1,5,400,0,0,0,0,0,0,0,0,0,0,1,Regular", Some("Noto Sans")),
        ("Cantarell [GOOG],11", Some("Cantarell")),
        ("Inter", Some("Inter")),
        ("@Variant(\\0\\0\\0@)", None),
        ("", None),
    ] {
        assert_eq!(qt_family(font).as_deref(), family, "{font}");
    }
}

#[test]
fn configuration_values_are_found_in_their_section() {
    let ini = "[Other]\nfont=A\n[General]\n# font=B\nfont[$i]=C,10\n[General][Sub]\nfont=D\n";
    assert_eq!(ini_value(ini, "General", "font"), Some("C,10"));
    assert_eq!(ini_value(ini, "General", "fixed"), None);
    assert_eq!(ini_value(ini, "Missing", "font"), None);

    let hyprland_config =
        "font = A # note\ntheme {\n  font = B\n  inner {\n    font = C\n  }\n}\nfont_size = 11\n";
    assert_eq!(hypr_value(hyprland_config, "font"), Some("A"));
    assert_eq!(hypr_value(hyprland_config, "theme:font"), Some("B"));
    assert_eq!(hypr_value("theme:font = D\n", "theme:font"), Some("D"));
    assert_eq!(hypr_value(hyprland_config, "theme:font_fixed"), None);

    for generic in ["Monospace", "sans", "Sans Serif", "system-ui", " "] {
        assert!(is_generic_family(generic), "{generic}");
    }
    assert!(!is_generic_family("Noto Sans Mono"));
}
