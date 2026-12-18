//! Windows 10/11 DWM & DirectComposition backdrop material planner (`DwmBackdropPlan`).
//!
//! Maps Cuju [`WindowMaterial`] + OS build number + dark mode + popup surface mode to exact DWM
//! window attributes (`DWMWA_SYSTEMBACKDROP_TYPE`, `DWMWA_MICA_EFFECT`,
//! `DWMWA_USE_IMMERSIVE_DARK_MODE`, `DWMWA_USE_HOSTBACKDROPBRUSH`), Win10
//! `SetWindowCompositionAttribute` `ACCENT_POLICY`, and DirectComposition popup Acrylic parameters.

use cuju_platform::{MaterialSupport, TitleBarStyle, WindowMaterial};

use crate::abi::{ACCENT_POLICY, MARGINS};

/// First Windows 11 21H2 build supporting undocumented `DWMWA_MICA_EFFECT` (`1029`).
pub const WIN11_21H2_BUILD: u32 = 22000;

/// First Windows 11 22H2 build supporting documented `DWMWA_SYSTEMBACKDROP_TYPE` (`38`).
pub const WIN11_22H2_BUILD: u32 = 22621;

/// DWM window attribute IDs (`dwmapi.h`).
pub mod dwm_attr {
    pub const DWMWA_CLOAKED: u32 = 14;
    pub const DWMWA_USE_HOSTBACKDROPBRUSH: u32 = 17;
    /// Windows 10 1809–1909 dark title bar attribute (pre-20H1 fallback).
    pub const DWMWA_USE_IMMERSIVE_DARK_MODE_BEFORE_20H1: u32 = 19;
    /// Windows 10 20H1+ / Windows 11 documented dark title bar & backdrop attribute.
    pub const DWMWA_USE_IMMERSIVE_DARK_MODE: u32 = 20;
    /// Windows 11 22H2+ (`>= 22621`) documented system backdrop type.
    pub const DWMWA_SYSTEMBACKDROP_TYPE: u32 = 38;
    /// Windows 11 21H2 (`22000..=22620`) Mica effect boolean attribute.
    pub const DWMWA_MICA_EFFECT: u32 = 1029;
}

/// `DWM_SYSTEMBACKDROP_TYPE` enum values for `DWMWA_SYSTEMBACKDROP_TYPE` (`38`).
pub mod dwm_backdrop {
    pub const DWMSBT_AUTO: u32 = 0;
    pub const DWMSBT_NONE: u32 = 1;
    pub const DWMSBT_MAINWINDOW: u32 = 2; // Mica
    pub const DWMSBT_TRANSIENTWINDOW: u32 = 3; // Acrylic
    pub const DWMSBT_TABBEDWINDOW: u32 = 4; // Mica Alt
}

/// `SetWindowCompositionAttribute` / `ACCENT_STATE` constants for Windows 10 fallback.
pub mod wca {
    pub const WCA_ACCENT_POLICY: u32 = 19;
    pub const ACCENT_DISABLED: u32 = 0;
    pub const ACCENT_ENABLE_BLURBEHIND: u32 = 3;
    pub const ACCENT_ENABLE_ACRYLICBLURBEHIND: u32 = 4;
    pub const ACCENT_FLAG_ALL_BORDERS: u32 = 0x20 | 0x40 | 0x80 | 0x100;
}

/// Concrete OS mechanism selected to realize a window backdrop material.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BackdropMechanism {
    /// Solid opaque window (`DWMSBT_NONE` / `ACCENT_DISABLED`).
    None,
    /// Windows 11 22H2+ (`build >= 22621`) `DwmSetWindowAttribute(DWMWA_SYSTEMBACKDROP_TYPE, value)`.
    DwmSystemBackdrop { backdrop_type: u32 },
    /// Windows 11 21H2 (`22000..=22620`) `DwmSetWindowAttribute(DWMWA_MICA_EFFECT, enabled)`.
    DwmMicaEffect { enabled: bool },
    /// Windows 10 (`build < 22000`) `SetWindowCompositionAttribute(WCA_ACCENT_POLICY, policy)`.
    Win10CompositionAccent { policy: ACCENT_POLICY },
    /// Popup DirectComposition Acrylic visual (`DWMWA_USE_HOSTBACKDROPBRUSH` + Acrylic tint/blur).
    PopupDirectCompositionAcrylic(PopupAcrylicParams),
}

/// DirectComposition / `Windows.UI.Composition` Acrylic recipe parameters for transient popups.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PopupAcrylicParams {
    /// Whether `DWMWA_USE_HOSTBACKDROPBRUSH` (`17`) must be enabled on the popup `HWND`.
    pub use_host_backdrop_brush: bool,
    /// Requested blur radius in logical pixels (clamped to `0.0..=64.0`).
    pub blur_radius: f32,
    /// Straight RGB tint color `[r, g, b]` in `0.0..=1.0`.
    pub tint_rgb: [f32; 3],
    /// Luminosity blend opacity in `0.0..=1.0`.
    pub luminosity_opacity: f32,
    /// Tint color blend opacity in `0.0..=1.0`.
    pub tint_opacity: f32,
}

impl Eq for PopupAcrylicParams {}

impl PopupAcrylicParams {
    /// WinUI 3 dark/light Acrylic tint defaults parameterized by theme and blur radius.
    pub fn for_theme(dark: bool, blur_radius: f32) -> Self {
        let clamped_radius = if blur_radius.is_finite() {
            blur_radius.clamp(0.0, 64.0)
        } else {
            24.0
        };
        if dark {
            Self {
                use_host_backdrop_brush: true,
                blur_radius: clamped_radius,
                tint_rgb: [0.173, 0.173, 0.173],
                luminosity_opacity: 0.96,
                tint_opacity: 0.15,
            }
        } else {
            Self {
                use_host_backdrop_brush: true,
                blur_radius: clamped_radius,
                tint_rgb: [0.988, 0.988, 0.988],
                luminosity_opacity: 0.85,
                tint_opacity: 0.0,
            }
        }
    }
}

/// Complete planned DWM / DirectComposition backdrop configuration for a window or popup.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct DwmBackdropPlan {
    /// Selected backdrop mechanism for the target OS build and surface kind.
    pub mechanism: BackdropMechanism,
    /// `DWMWA_USE_IMMERSIVE_DARK_MODE` (`20`) attribute ID (or `19` on older Win10 builds).
    pub dark_mode_attr: u32,
    /// Value (`1` for dark, `0` for light) for `dark_mode_attr`.
    pub dark_mode_value: u32,
    /// `DwmExtendFrameIntoClientArea` margins (`None` when frame extension is not needed).
    pub extend_frame_margins: Option<MARGINS>,
    /// Whether the swap chain requires `WS_EX_NOREDIRECTIONBITMAP` + `DXGI_ALPHA_MODE_PREMULTIPLIED`.
    pub requires_direct_composition_alpha: bool,
    /// Effective [`MaterialSupport`] reported back to the core UI.
    pub support: MaterialSupport,
}

impl DwmBackdropPlan {
    /// Plans the exact Windows DWM / DirectComposition configuration for a top-level window.
    ///
    /// - `build >= 22621` (Win11 22H2+): uses documented `DWMWA_SYSTEMBACKDROP_TYPE`:
    ///   - `Mica` → `DWMSBT_MAINWINDOW` (2)
    ///   - `MicaAlt` → `DWMSBT_TABBEDWINDOW` (4)
    ///   - `Acrylic` / `Blur` / `Vibrancy` → `DWMSBT_TRANSIENTWINDOW` (3)
    ///   - `None` → `DWMSBT_NONE` (1)
    /// - `22000..22621` (Win11 21H2): uses `DWMWA_MICA_EFFECT` (`1029`) for `Mica`/`MicaAlt` and
    ///   `SetWindowCompositionAttribute` Acrylic/Blur fallback for `Acrylic`/`Blur`/`Vibrancy`.
    /// - `< 22000` (Win10): uses `SetWindowCompositionAttribute` `ACCENT_ENABLE_ACRYLICBLURBEHIND`
    ///   or `ACCENT_ENABLE_BLURBEHIND`.
    /// - When `transparency_enabled == false` (user disabled Transparency Effects or Battery Saver
    ///   is active), falls back to `BackdropMechanism::None` and `MaterialSupport::None`.
    pub fn plan_window(
        material: WindowMaterial,
        build_number: u32,
        dark: bool,
        title_bar: TitleBarStyle,
        transparency_enabled: bool,
    ) -> Self {
        let dark_mode_attr = if build_number >= 19041 || build_number == 0 {
            dwm_attr::DWMWA_USE_IMMERSIVE_DARK_MODE
        } else {
            dwm_attr::DWMWA_USE_IMMERSIVE_DARK_MODE_BEFORE_20H1
        };
        let dark_mode_value = u32::from(dark);

        if material == WindowMaterial::None || !transparency_enabled {
            let mechanism = if build_number >= WIN11_22H2_BUILD {
                BackdropMechanism::DwmSystemBackdrop {
                    backdrop_type: dwm_backdrop::DWMSBT_NONE,
                }
            } else if build_number >= WIN11_21H2_BUILD {
                BackdropMechanism::DwmMicaEffect { enabled: false }
            } else {
                BackdropMechanism::None
            };
            return Self {
                mechanism,
                dark_mode_attr,
                dark_mode_value,
                extend_frame_margins: None,
                requires_direct_composition_alpha: false,
                support: MaterialSupport::None,
            };
        }

        // Under a custom title bar, extend the glass frame only from the bottom edge by i16::MAX
        // so DWM shows the backdrop across the entire client area without drawing classic top
        // caption buttons over the app's custom title bar.
        let extend_frame_margins = Some(match title_bar {
            TitleBarStyle::Custom => MARGINS {
                cx_left_width: 0,
                cx_right_width: 0,
                cy_top_height: 0,
                cy_bottom_height: i32::from(i16::MAX),
            },
            TitleBarStyle::System => MARGINS {
                cx_left_width: -1,
                cx_right_width: -1,
                cy_top_height: -1,
                cy_bottom_height: -1,
            },
        });

        if build_number >= WIN11_22H2_BUILD {
            let backdrop_type = match material {
                WindowMaterial::None => dwm_backdrop::DWMSBT_NONE,
                WindowMaterial::Mica => dwm_backdrop::DWMSBT_MAINWINDOW,
                WindowMaterial::MicaAlt => dwm_backdrop::DWMSBT_TABBEDWINDOW,
                WindowMaterial::Acrylic | WindowMaterial::Blur | WindowMaterial::Vibrancy => {
                    dwm_backdrop::DWMSBT_TRANSIENTWINDOW
                }
            };
            Self {
                mechanism: BackdropMechanism::DwmSystemBackdrop { backdrop_type },
                dark_mode_attr,
                dark_mode_value,
                extend_frame_margins,
                requires_direct_composition_alpha: true,
                support: MaterialSupport::Full,
            }
        } else if build_number >= WIN11_21H2_BUILD {
            match material {
                WindowMaterial::Mica | WindowMaterial::MicaAlt => Self {
                    mechanism: BackdropMechanism::DwmMicaEffect { enabled: true },
                    dark_mode_attr,
                    dark_mode_value,
                    extend_frame_margins,
                    requires_direct_composition_alpha: true,
                    support: MaterialSupport::Full,
                },
                WindowMaterial::Acrylic | WindowMaterial::Blur | WindowMaterial::Vibrancy => Self {
                    mechanism: BackdropMechanism::Win10CompositionAccent {
                        policy: win10_accent_policy(material, dark),
                    },
                    dark_mode_attr,
                    dark_mode_value,
                    extend_frame_margins,
                    requires_direct_composition_alpha: true,
                    support: MaterialSupport::Blur,
                },
                WindowMaterial::None => unreachable!(),
            }
        } else {
            Self {
                mechanism: BackdropMechanism::Win10CompositionAccent {
                    policy: win10_accent_policy(material, dark),
                },
                dark_mode_attr,
                dark_mode_value,
                extend_frame_margins,
                requires_direct_composition_alpha: true,
                support: MaterialSupport::Blur,
            }
        }
    }

    /// Plans the DirectComposition Acrylic backdrop configuration for an owned popup window.
    ///
    /// Popups never activate (`WS_EX_NOACTIVATE`), so window-level `DWMSBT_TRANSIENTWINDOW` would
    /// render its inactive solid fallback; instead, popups use `DWMWA_USE_HOSTBACKDROPBRUSH` plus
    /// a DirectComposition host-backdrop Acrylic sprite visual beneath the swap-chain visual.
    pub fn plan_popup(
        material: WindowMaterial,
        build_number: u32,
        dark: bool,
        blur_radius: f32,
        opaque: bool,
        transparency_enabled: bool,
    ) -> Self {
        let dark_mode_attr = if build_number >= 19041 || build_number == 0 {
            dwm_attr::DWMWA_USE_IMMERSIVE_DARK_MODE
        } else {
            dwm_attr::DWMWA_USE_IMMERSIVE_DARK_MODE_BEFORE_20H1
        };
        let dark_mode_value = u32::from(dark);

        if opaque || !transparency_enabled || material == WindowMaterial::None {
            return Self {
                mechanism: BackdropMechanism::None,
                dark_mode_attr,
                dark_mode_value,
                extend_frame_margins: None,
                requires_direct_composition_alpha: !opaque,
                support: MaterialSupport::None,
            };
        }

        match material {
            WindowMaterial::Acrylic | WindowMaterial::Blur | WindowMaterial::Vibrancy => Self {
                mechanism: BackdropMechanism::PopupDirectCompositionAcrylic(
                    PopupAcrylicParams::for_theme(dark, blur_radius),
                ),
                dark_mode_attr,
                dark_mode_value,
                extend_frame_margins: None,
                requires_direct_composition_alpha: true,
                support: if build_number >= 19041 {
                    MaterialSupport::Full
                } else {
                    MaterialSupport::Blur
                },
            },
            // Mica is reserved for top-level long-lived windows; popups decline Mica cleanly.
            WindowMaterial::Mica | WindowMaterial::MicaAlt | WindowMaterial::None => Self {
                mechanism: BackdropMechanism::None,
                dark_mode_attr,
                dark_mode_value,
                extend_frame_margins: None,
                requires_direct_composition_alpha: true,
                support: MaterialSupport::None,
            },
        }
    }
}

/// Builds a Windows 10 `ACCENT_POLICY` (`AABBGGRR` gradient color) for `SetWindowCompositionAttribute`.
pub const fn win10_accent_policy(material: WindowMaterial, dark: bool) -> ACCENT_POLICY {
    // GradientColor is 0xAABBGGRR (alpha + BGR).
    let tint = if dark { 0xCC20_2020 } else { 0xCCF3_F3F3 };
    match material {
        WindowMaterial::None => ACCENT_POLICY {
            accent_state: wca::ACCENT_DISABLED,
            accent_flags: 0,
            gradient_color: 0,
            animation_id: 0,
        },
        WindowMaterial::Blur => ACCENT_POLICY {
            accent_state: wca::ACCENT_ENABLE_BLURBEHIND,
            accent_flags: wca::ACCENT_FLAG_ALL_BORDERS,
            gradient_color: tint,
            animation_id: 0,
        },
        WindowMaterial::Acrylic
        | WindowMaterial::Mica
        | WindowMaterial::MicaAlt
        | WindowMaterial::Vibrancy => ACCENT_POLICY {
            accent_state: wca::ACCENT_ENABLE_ACRYLICBLURBEHIND,
            accent_flags: wca::ACCENT_FLAG_ALL_BORDERS,
            gradient_color: tint,
            animation_id: 0,
        },
    }
}
