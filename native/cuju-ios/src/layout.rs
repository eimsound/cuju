//! iOS / iPadOS safe-area, software keyboard avoidance, popup placement, multi-scene lifecycle,
//! Dynamic Type scaling, and backdrop material recipe engine.

use std::collections::BTreeMap;

use cuju_platform::{
    MaterialSupport, PopupAdjustments, PopupAlignment, PopupPlacement, PopupRequest, PopupSide,
    SurfaceSize, WindowMaterial,
};

use crate::abi::uikit;

/// Default breathing gap kept between popups and screen edges when safe-area insets are zero.
pub const SCREEN_EDGE_GAP: f32 = 8.0;

/// iOS default Dynamic Type body point size (`UIContentSizeCategoryLarge`).
pub const DYNAMIC_TYPE_DEFAULT_BODY_PT: f32 = 17.0;

/// Safe-area insets in logical points (status bar / Dynamic Island / notch / home indicator).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SafeAreaInsets {
    pub top: f32,
    pub left: f32,
    pub bottom: f32,
    pub right: f32,
}

impl SafeAreaInsets {
    pub const ZERO: Self = Self {
        top: 0.0,
        left: 0.0,
        bottom: 0.0,
        right: 0.0,
    };

    /// Constructs non-negative finite insets.
    pub fn sanitized(top: f32, left: f32, bottom: f32, right: f32) -> Self {
        let clamp = |v: f32| if v.is_finite() { v.max(0.0) } else { 0.0 };
        Self {
            top: clamp(top),
            left: clamp(left),
            bottom: clamp(bottom),
            right: clamp(right),
        }
    }
}

/// Software keyboard overlap state derived from `UIKeyboardWillChangeFrameNotification`
/// (`UIKeyboardFrameEndUserInfoKey` and `UIKeyboardAnimationDurationUserInfoKey`).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct KeyboardAvoidanceState {
    /// Keyboard frame `[x, y, width, height]` converted into the window's logical coordinate space.
    pub frame_in_window: [f32; 4],
    /// Bottom overlap in logical points occupied by the active keyboard inside the window.
    pub bottom_inset: f32,
    /// UIKit transition duration in seconds.
    pub animation_duration_secs: f64,
    /// Whether the software keyboard currently overlaps the window.
    pub visible: bool,
}

impl KeyboardAvoidanceState {
    /// Updates keyboard avoidance from a window-space keyboard end frame.
    ///
    /// Works identically for full-width iPhone keyboards and iPadOS Stage Manager / Split View /
    /// floating keyboards: overlap is measured strictly against `window_bounds`.
    pub fn update_from_window_frame(
        &mut self,
        window_bounds: [f32; 4],
        keyboard_frame: [f32; 4],
        animation_duration_secs: f64,
    ) {
        self.frame_in_window = keyboard_frame;
        self.animation_duration_secs = if animation_duration_secs.is_finite() {
            animation_duration_secs.max(0.0)
        } else {
            0.0
        };

        if !window_bounds.iter().all(|v| v.is_finite())
            || !keyboard_frame.iter().all(|v| v.is_finite())
            || window_bounds[2] <= 0.0
            || window_bounds[3] <= 0.0
            || keyboard_frame[2] <= 0.0
            || keyboard_frame[3] <= 0.0
        {
            self.bottom_inset = 0.0;
            self.visible = false;
            return;
        }

        let win_left = window_bounds[0];
        let win_top = window_bounds[1];
        let win_right = win_left + window_bounds[2];
        let win_bottom = win_top + window_bounds[3];

        let kb_left = keyboard_frame[0];
        let kb_top = keyboard_frame[1];
        let kb_right = kb_left + keyboard_frame[2];
        let kb_bottom = kb_top + keyboard_frame[3];

        let inter_left = win_left.max(kb_left);
        let inter_right = win_right.min(kb_right);
        let inter_top = win_top.max(kb_top);
        let inter_bottom = win_bottom.min(kb_bottom);

        if inter_right > inter_left && inter_bottom > inter_top {
            // Distance from the top of the overlapping keyboard region to the bottom of the window.
            self.bottom_inset = (win_bottom - inter_top).clamp(0.0, window_bounds[3]);
            self.visible = self.bottom_inset > 0.5;
        } else {
            self.bottom_inset = 0.0;
            self.visible = false;
        }
    }

    /// Clears keyboard avoidance when the keyboard hides.
    pub fn clear(&mut self) {
        self.frame_in_window = [0.0; 4];
        self.bottom_inset = 0.0;
        self.visible = false;
    }

    /// Computes the effective usable content rectangle `[x, y, width, height]` inside `safe_area`
    /// and strictly above the software keyboard.
    pub fn effective_usable_rect(
        &self,
        window_size: [f32; 2],
        safe_area: SafeAreaInsets,
    ) -> [f32; 4] {
        let w = if window_size[0].is_finite() {
            window_size[0].max(0.0)
        } else {
            0.0
        };
        let h = if window_size[1].is_finite() {
            window_size[1].max(0.0)
        } else {
            0.0
        };
        let left = safe_area.left.max(0.0);
        let top = safe_area.top.max(0.0);
        let right = safe_area.right.max(0.0);
        let bottom = safe_area.bottom.max(0.0).max(self.bottom_inset.max(0.0));
        [
            left.min(w),
            top.min(h),
            (w - left - right).max(0.0),
            (h - top - bottom).max(0.0),
        ]
    }
}

/// Computes the resolved iOS / iPadOS popup placement and root view frame (including shadow margin)
/// strictly inside the safe area and strictly above any active software keyboard.
///
/// Returns `(placement_relative_to_owner, root_view_frame_with_margin)`.
pub fn compute_ios_popup_placement(
    request: &PopupRequest,
    owner_origin: [f32; 2],
    root_size: [f32; 2],
    safe_area: SafeAreaInsets,
    keyboard: &KeyboardAvoidanceState,
    scale: f32,
) -> (PopupPlacement, [f32; 4]) {
    let px_scale = if scale.is_finite() && scale > 0.0 {
        scale
    } else {
        1.0
    };
    let snap = |v: f32| (v * px_scale).round() / px_scale;

    // Work area is inside safe area + screen edge gap, and strictly above the keyboard.
    let left = safe_area.left.max(SCREEN_EDGE_GAP);
    let top = safe_area.top.max(SCREEN_EDGE_GAP);
    let right = safe_area.right.max(SCREEN_EDGE_GAP);
    let bottom = safe_area
        .bottom
        .max(keyboard.bottom_inset)
        .max(SCREEN_EDGE_GAP);

    let root_w = root_size[0].max(0.0);
    let root_h = root_size[1].max(0.0);
    let work_x = left.min(root_w);
    let work_y = top.min(root_h);
    let work_w = (root_w - left - right).max(0.0);
    let work_h = (root_h - top - bottom).max(0.0);
    let work_right = work_x + work_w;
    let work_bottom = work_y + work_h;

    let anchor_x = owner_origin[0] + request.anchor[0];
    let anchor_y = owner_origin[1] + request.anchor[1];
    let anchor_w = request.anchor[2].max(0.0);
    let anchor_h = request.anchor[3].max(0.0);

    let mut width = request.size[0].max(1.0);
    let mut height = request.size[1].max(1.0);
    let gap = request.gap.max(0.0);
    let adj = request.adjustments;

    let mut side = request.side;
    let primary_coord = |s: PopupSide, w: f32, h: f32| -> (f32, f32) {
        let mut x = match s {
            PopupSide::Left => anchor_x - gap - w,
            PopupSide::Right => anchor_x + anchor_w + gap,
            PopupSide::Below | PopupSide::Above => match request.alignment {
                PopupAlignment::Leading => anchor_x,
                PopupAlignment::Center => anchor_x + (anchor_w - w) * 0.5,
                PopupAlignment::Trailing => anchor_x + anchor_w - w,
            },
        };
        let mut y = match s {
            PopupSide::Below => anchor_y + anchor_h + gap,
            PopupSide::Above => anchor_y - gap - h,
            PopupSide::Left | PopupSide::Right => match request.alignment {
                PopupAlignment::Leading => anchor_y,
                PopupAlignment::Center => anchor_y + (anchor_h - h) * 0.5,
                PopupAlignment::Trailing => anchor_y + anchor_h - h,
            },
        };
        x += request.offset[0];
        y += request.offset[1];
        (x, y)
    };

    let (mut x, mut y) = primary_coord(side, width, height);

    // 1. FLIP along primary axis if overflowing work area and opposite side has more room.
    if adj.contains(PopupAdjustments::FLIP) {
        let flipped_side = match side {
            PopupSide::Below if y + height > work_bottom => {
                let space_below = (work_bottom - (anchor_y + anchor_h + gap)).max(0.0);
                let space_above = ((anchor_y - gap) - work_y).max(0.0);
                (space_above > space_below).then_some(PopupSide::Above)
            }
            PopupSide::Above if y < work_y => {
                let space_above = ((anchor_y - gap) - work_y).max(0.0);
                let space_below = (work_bottom - (anchor_y + anchor_h + gap)).max(0.0);
                (space_below > space_above).then_some(PopupSide::Below)
            }
            PopupSide::Right if x + width > work_right => {
                let space_right = (work_right - (anchor_x + anchor_w + gap)).max(0.0);
                let space_left = ((anchor_x - gap) - work_x).max(0.0);
                (space_left > space_right).then_some(PopupSide::Left)
            }
            PopupSide::Left if x < work_x => {
                let space_left = ((anchor_x - gap) - work_x).max(0.0);
                let space_right = (work_right - (anchor_x + anchor_w + gap)).max(0.0);
                (space_right > space_left).then_some(PopupSide::Right)
            }
            _ => None,
        };
        if let Some(next_side) = flipped_side {
            side = next_side;
            (x, y) = primary_coord(side, width, height);
        }
    }

    // 2. SLIDE into work area (safe area & above keyboard).
    if adj.contains(PopupAdjustments::SLIDE) {
        if x + width > work_right {
            x = work_right - width;
        }
        if x < work_x {
            x = work_x;
        }
        if y + height > work_bottom {
            y = work_bottom - height;
        }
        if y < work_y {
            y = work_y;
        }
    }

    // 3. SHRINK if still larger than the work area.
    if adj.contains(PopupAdjustments::SHRINK) {
        if width > work_w && work_w > 0.0 {
            width = work_w;
            x = work_x;
        } else if x + width > work_right && work_w > 0.0 {
            width = (work_right - x).max(1.0);
        }
        if height > work_h && work_h > 0.0 {
            height = work_h;
            y = work_y;
        } else if y + height > work_bottom && work_h > 0.0 {
            height = (work_bottom - y).max(1.0);
        }
    }

    let snapped_x = snap(x);
    let snapped_y = snap(y);
    let snapped_w = snap(width).max(1.0);
    let snapped_h = snap(height).max(1.0);
    let margin = request.margin.max(0.0);

    let root_frame = [
        snapped_x - margin,
        snapped_y - margin,
        snapped_w + 2.0 * margin,
        snapped_h + 2.0 * margin,
    ];
    let placement = PopupPlacement {
        bounds: [
            snapped_x - owner_origin[0],
            snapped_y - owner_origin[1],
            snapped_w,
            snapped_h,
        ],
        side,
    };

    (placement, root_frame)
}

/// Lifecycle state of an iOS / iPadOS `UIWindowScene`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum SceneLifecycleState {
    #[default]
    Unattached,
    ForegroundActive,
    ForegroundInactive,
    Background,
    Disconnected,
}

impl SceneLifecycleState {
    /// Converts a UIKit `UISceneActivationState` integer into [`SceneLifecycleState`].
    pub const fn from_uikit_activation_state(raw: isize) -> Self {
        match raw {
            uikit::SCENE_ACTIVATION_FOREGROUND_ACTIVE => Self::ForegroundActive,
            uikit::SCENE_ACTIVATION_FOREGROUND_INACTIVE => Self::ForegroundInactive,
            uikit::SCENE_ACTIVATION_BACKGROUND => Self::Background,
            _ => Self::Unattached,
        }
    }

    /// Returns `true` when the scene is visible in the foreground (active or inactive).
    pub const fn is_foreground(self) -> bool {
        matches!(self, Self::ForegroundActive | Self::ForegroundInactive)
    }
}

/// Tracked state of one connected iPadOS / iOS `UIWindowScene`.
#[derive(Clone, Debug, PartialEq)]
pub struct SceneRecord {
    pub scene_id: u64,
    pub session_persistent_id: String,
    pub state: SceneLifecycleState,
    pub logical_size: SurfaceSize,
    pub scale_factor: f32,
    pub safe_area: SafeAreaInsets,
    pub keyboard: KeyboardAvoidanceState,
    pub content_size_category: String,
    pub text_scale: f32,
}

/// Multi-scene lifecycle state machine for iPadOS Stage Manager / Split View / multiple windows.
#[derive(Clone, Debug, Default)]
pub struct SceneRegistryState {
    scenes: BTreeMap<u64, SceneRecord>,
    active_scene_id: Option<u64>,
    next_scene_id: u64,
}

impl SceneRegistryState {
    pub fn new() -> Self {
        Self {
            scenes: BTreeMap::new(),
            active_scene_id: None,
            next_scene_id: 1,
        }
    }

    /// Registers a newly connected `UIWindowScene` and returns its allocated `scene_id`.
    pub fn connect_scene(
        &mut self,
        session_persistent_id: impl Into<String>,
        logical_size: SurfaceSize,
        scale_factor: f32,
        safe_area: SafeAreaInsets,
        content_size_category: impl Into<String>,
    ) -> u64 {
        let id = self.next_scene_id.max(1);
        self.next_scene_id = id.wrapping_add(1).max(1);
        let cat = content_size_category.into();
        let text_scale = dynamic_type_text_scale(&cat);
        let record = SceneRecord {
            scene_id: id,
            session_persistent_id: session_persistent_id.into(),
            state: SceneLifecycleState::ForegroundInactive,
            logical_size,
            scale_factor: if scale_factor.is_finite() && scale_factor > 0.0 {
                scale_factor
            } else {
                1.0
            },
            safe_area,
            keyboard: KeyboardAvoidanceState::default(),
            content_size_category: cat,
            text_scale,
        };
        self.scenes.insert(id, record);
        if self.active_scene_id.is_none() {
            self.active_scene_id = Some(id);
        }
        id
    }

    /// Transitions a connected scene through foreground active/inactive/background states.
    pub fn transition_state(&mut self, scene_id: u64, next: SceneLifecycleState) -> bool {
        let Some(rec) = self.scenes.get_mut(&scene_id) else {
            return false;
        };
        rec.state = next;
        match next {
            SceneLifecycleState::ForegroundActive => {
                self.active_scene_id = Some(scene_id);
            }
            SceneLifecycleState::Background | SceneLifecycleState::Disconnected
                if self.active_scene_id == Some(scene_id) =>
            {
                self.active_scene_id = self
                    .scenes
                    .values()
                    .find(|s| s.scene_id != scene_id && s.state == SceneLifecycleState::ForegroundActive)
                    .or_else(|| {
                        self.scenes
                            .values()
                            .find(|s| s.scene_id != scene_id && s.state.is_foreground())
                    })
                    .map(|s| s.scene_id);
            }
            _ => {}
        }
        true
    }

    /// Disconnects and removes a `UIWindowScene`.
    pub fn disconnect_scene(&mut self, scene_id: u64) -> Option<SceneRecord> {
        let mut removed = self.scenes.remove(&scene_id)?;
        removed.state = SceneLifecycleState::Disconnected;
        if self.active_scene_id == Some(scene_id) {
            self.active_scene_id = self
                .scenes
                .values()
                .find(|s| s.state == SceneLifecycleState::ForegroundActive)
                .or_else(|| self.scenes.values().find(|s| s.state.is_foreground()))
                .or_else(|| self.scenes.values().next())
                .map(|s| s.scene_id);
        }
        Some(removed)
    }

    /// Updates a scene's logical bounds, display scale, and safe-area insets.
    pub fn update_geometry(
        &mut self,
        scene_id: u64,
        logical_size: SurfaceSize,
        scale_factor: f32,
        safe_area: SafeAreaInsets,
    ) -> bool {
        let Some(rec) = self.scenes.get_mut(&scene_id) else {
            return false;
        };
        rec.logical_size = logical_size;
        if scale_factor.is_finite() && scale_factor > 0.0 {
            rec.scale_factor = scale_factor;
        }
        rec.safe_area = safe_area;
        true
    }

    /// Updates a scene's Dynamic Type `UIContentSizeCategory` and returns its new scale factor.
    pub fn update_content_size_category(&mut self, scene_id: u64, category: &str) -> Option<f32> {
        let rec = self.scenes.get_mut(&scene_id)?;
        rec.content_size_category.clear();
        rec.content_size_category.push_str(category);
        rec.text_scale = dynamic_type_text_scale(category);
        Some(rec.text_scale)
    }

    /// Returns a scene record by ID.
    pub fn get(&self, scene_id: u64) -> Option<&SceneRecord> {
        self.scenes.get(&scene_id)
    }

    /// Looks up a connected scene ID by its `UISceneSession.persistentIdentifier`.
    pub fn find_by_persistent_id(&self, persistent_id: &str) -> Option<u64> {
        self.scenes
            .values()
            .find(|s| s.session_persistent_id == persistent_id)
            .map(|s| s.scene_id)
    }

    /// Returns the currently active foreground scene ID, if any.
    pub const fn active_scene_id(&self) -> Option<u64> {
        self.active_scene_id
    }

    /// Returns total connected scene count.
    pub fn scene_count(&self) -> usize {
        self.scenes.len()
    }

    /// Lists all connected scenes currently visible in the foreground.
    pub fn foreground_scene_ids(&self) -> Vec<u64> {
        self.scenes
            .values()
            .filter(|s| s.state.is_foreground())
            .map(|s| s.scene_id)
            .collect()
    }
}

/// Maps an iOS `UIContentSizeCategory` string to a Dynamic Type text scale factor relative to
/// iOS's default `Large` body size (`17pt` → `1.0`).
///
/// Accepts both runtime CoreText identifiers (`"UICTContentSizeCategoryXL"`) and UIKit symbolic
/// names (`"UIContentSizeCategoryExtraLarge"`). Unknown/empty strings return `1.0`.
/// Results are clamped to `[0.5, 4.0]`.
pub fn dynamic_type_text_scale(category: &str) -> f32 {
    let points = match category {
        "UICTContentSizeCategoryXS" | "UIContentSizeCategoryExtraSmall" => 14.0,
        "UICTContentSizeCategoryS" | "UIContentSizeCategorySmall" => 15.0,
        "UICTContentSizeCategoryM" | "UIContentSizeCategoryMedium" => 16.0,
        "UICTContentSizeCategoryL" | "UIContentSizeCategoryLarge" => DYNAMIC_TYPE_DEFAULT_BODY_PT,
        "UICTContentSizeCategoryXL" | "UIContentSizeCategoryExtraLarge" => 19.0,
        "UICTContentSizeCategoryXXL" | "UIContentSizeCategoryExtraExtraLarge" => 21.0,
        "UICTContentSizeCategoryXXXL" | "UIContentSizeCategoryExtraExtraExtraLarge" => 23.0,
        "UICTContentSizeCategoryAccessibilityM" | "UIContentSizeCategoryAccessibilityMedium" => {
            28.0
        }
        "UICTContentSizeCategoryAccessibilityL" | "UIContentSizeCategoryAccessibilityLarge" => 33.0,
        "UICTContentSizeCategoryAccessibilityXL"
        | "UIContentSizeCategoryAccessibilityExtraLarge" => 40.0,
        "UICTContentSizeCategoryAccessibilityXXL"
        | "UIContentSizeCategoryAccessibilityExtraExtraLarge" => 47.0,
        "UICTContentSizeCategoryAccessibilityXXXL"
        | "UIContentSizeCategoryAccessibilityExtraExtraExtraLarge" => 53.0,
        _ => DYNAMIC_TYPE_DEFAULT_BODY_PT,
    };

    (points / DYNAMIC_TYPE_DEFAULT_BODY_PT).clamp(0.5, 4.0)
}

/// Resolved UIKit visual effect backing for a Cuju [`WindowMaterial`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum IosBackdropEffect {
    /// Solid / disabled visual effect view.
    None,
    /// `UIBlurEffect` created with `+[UIBlurEffect effectWithStyle:]`.
    UiBlurEffect { style: isize },
    /// iOS 26+ Liquid Glass `UIGlassEffect` created with `+[UIGlassEffect effectWithStyle:]`.
    UiGlassEffect { style: isize },
}

/// Complete runtime recipe for configuring `UIVisualEffectView` on iOS / iPadOS.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct IosMaterialRecipe {
    pub support: MaterialSupport,
    pub effect: IosBackdropEffect,
    pub override_user_interface_style: isize,
    pub clips_to_bounds: bool,
}

/// Maps a Cuju [`WindowMaterial`] into an iOS / iPadOS `UIVisualEffectView` / `UIGlassEffect`
/// runtime recipe, honoring `UIAccessibilityIsReduceTransparencyEnabled` and runtime availability
/// of the iOS 26 `UIGlassEffect` class.
pub const fn resolve_window_material(
    material: WindowMaterial,
    dark: bool,
    reduce_transparency: bool,
    has_glass_effect: bool,
) -> IosMaterialRecipe {
    let style_override = if dark {
        uikit::USER_INTERFACE_STYLE_DARK
    } else {
        uikit::USER_INTERFACE_STYLE_LIGHT
    };

    if matches!(material, WindowMaterial::None) || reduce_transparency {
        return IosMaterialRecipe {
            support: MaterialSupport::None,
            effect: IosBackdropEffect::None,
            override_user_interface_style: style_override,
            clips_to_bounds: true,
        };
    }

    match material {
        WindowMaterial::None => IosMaterialRecipe {
            support: MaterialSupport::None,
            effect: IosBackdropEffect::None,
            override_user_interface_style: style_override,
            clips_to_bounds: true,
        },
        WindowMaterial::Blur => IosMaterialRecipe {
            support: MaterialSupport::Blur,
            effect: IosBackdropEffect::UiBlurEffect {
                style: if dark {
                    uikit::BLUR_STYLE_SYSTEM_THIN_MATERIAL_DARK
                } else {
                    uikit::BLUR_STYLE_SYSTEM_THIN_MATERIAL_LIGHT
                },
            },
            override_user_interface_style: style_override,
            clips_to_bounds: true,
        },
        WindowMaterial::Acrylic => {
            if has_glass_effect {
                IosMaterialRecipe {
                    support: MaterialSupport::Full,
                    effect: IosBackdropEffect::UiGlassEffect {
                        style: uikit::GLASS_EFFECT_STYLE_REGULAR,
                    },
                    override_user_interface_style: style_override,
                    clips_to_bounds: false,
                }
            } else {
                IosMaterialRecipe {
                    support: MaterialSupport::Full,
                    effect: IosBackdropEffect::UiBlurEffect {
                        style: if dark {
                            uikit::BLUR_STYLE_SYSTEM_MATERIAL_DARK
                        } else {
                            uikit::BLUR_STYLE_SYSTEM_MATERIAL_LIGHT
                        },
                    },
                    override_user_interface_style: style_override,
                    clips_to_bounds: true,
                }
            }
        }
        WindowMaterial::Mica => IosMaterialRecipe {
            support: MaterialSupport::Full,
            effect: IosBackdropEffect::UiBlurEffect {
                style: if dark {
                    uikit::BLUR_STYLE_SYSTEM_THICK_MATERIAL_DARK
                } else {
                    uikit::BLUR_STYLE_SYSTEM_THICK_MATERIAL_LIGHT
                },
            },
            override_user_interface_style: style_override,
            clips_to_bounds: true,
        },
        WindowMaterial::MicaAlt => IosMaterialRecipe {
            support: MaterialSupport::Full,
            effect: IosBackdropEffect::UiBlurEffect {
                style: if dark {
                    uikit::BLUR_STYLE_SYSTEM_CHROME_MATERIAL_DARK
                } else {
                    uikit::BLUR_STYLE_SYSTEM_CHROME_MATERIAL_LIGHT
                },
            },
            override_user_interface_style: style_override,
            clips_to_bounds: true,
        },
        WindowMaterial::Vibrancy => {
            if has_glass_effect {
                IosMaterialRecipe {
                    support: MaterialSupport::Full,
                    effect: IosBackdropEffect::UiGlassEffect {
                        style: uikit::GLASS_EFFECT_STYLE_CLEAR,
                    },
                    override_user_interface_style: style_override,
                    clips_to_bounds: false,
                }
            } else {
                IosMaterialRecipe {
                    support: MaterialSupport::Full,
                    effect: IosBackdropEffect::UiBlurEffect {
                        style: if dark {
                            uikit::BLUR_STYLE_SYSTEM_ULTRA_THIN_MATERIAL_DARK
                        } else {
                            uikit::BLUR_STYLE_SYSTEM_ULTRA_THIN_MATERIAL_LIGHT
                        },
                    },
                    override_user_interface_style: style_override,
                    clips_to_bounds: true,
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn safe_area_and_keyboard_avoidance_compute_effective_usable_rect() {
        // iPhone 15 Pro portrait (393x852 logical points) with Dynamic Island (59pt top, 34pt bottom)
        let safe = SafeAreaInsets::sanitized(59.0, 0.0, 34.0, 0.0);
        let mut kb = KeyboardAvoidanceState::default();

        // Keyboard hidden
        assert_eq!(
            kb.effective_usable_rect([393.0, 852.0], safe),
            [0.0, 59.0, 393.0, 852.0 - 59.0 - 34.0]
        );

        // Keyboard slides up 336pt at bottom of window
        kb.update_from_window_frame([0.0, 0.0, 393.0, 852.0], [0.0, 516.0, 393.0, 336.0], 0.25);
        assert!(kb.visible);
        assert!((kb.bottom_inset - 336.0).abs() < 1e-4);
        assert_eq!(
            kb.effective_usable_rect([393.0, 852.0], safe),
            [0.0, 59.0, 393.0, 516.0 - 59.0]
        );

        // Keyboard dismissed offscreen below window
        kb.update_from_window_frame([0.0, 0.0, 393.0, 852.0], [0.0, 852.0, 393.0, 336.0], 0.25);
        assert!(!kb.visible);
        assert_eq!(kb.bottom_inset, 0.0);
    }

    #[test]
    fn popup_placement_flips_above_keyboard_and_stays_inside_safe_area() {
        let safe = SafeAreaInsets::sanitized(59.0, 0.0, 34.0, 0.0);
        let mut kb = KeyboardAvoidanceState::default();
        kb.update_from_window_frame([0.0, 0.0, 393.0, 852.0], [0.0, 516.0, 393.0, 336.0], 0.25);

        // Anchor near keyboard top (y = 460, h = 36) wants a 160pt tall menu BELOW -> must FLIP ABOVE!
        let req = PopupRequest {
            anchor: [24.0, 460.0, 120.0, 36.0],
            size: [200.0, 160.0],
            side: PopupSide::Below,
            alignment: PopupAlignment::Leading,
            gap: 6.0,
            offset: [0.0, 0.0],
            margin: 12.0,
            adjustments: PopupAdjustments::ALL,
            opaque: false,
            light_dismiss: true,
        };
        let (placement, root_frame) =
            compute_ios_popup_placement(&req, [0.0, 0.0], [393.0, 852.0], safe, &kb, 3.0);

        assert_eq!(placement.side, PopupSide::Above);
        assert!(
            placement.bounds[1] >= safe.top,
            "popup top {} must stay below Dynamic Island {}",
            placement.bounds[1],
            safe.top
        );
        assert!(
            placement.bounds[1] + placement.bounds[3] <= 516.0,
            "popup bottom {} must stay strictly above keyboard top 516.0",
            placement.bounds[1] + placement.bounds[3]
        );
        assert!((root_frame[2] - (placement.bounds[2] + 24.0)).abs() < 1e-3);

        // Huge popup on iPad Split View must SHRINK to fit work area strictly above keyboard
        let huge_req = PopupRequest {
            anchor: [10.0, 100.0, 60.0, 30.0],
            size: [900.0, 900.0],
            side: PopupSide::Below,
            alignment: PopupAlignment::Leading,
            adjustments: PopupAdjustments::ALL,
            ..PopupRequest::default()
        };
        let (shrunk, _) =
            compute_ios_popup_placement(&huge_req, [0.0, 0.0], [393.0, 852.0], safe, &kb, 3.0);
        assert!(shrunk.bounds[0] >= SCREEN_EDGE_GAP);
        assert!(shrunk.bounds[1] >= safe.top);
        assert!(shrunk.bounds[0] + shrunk.bounds[2] <= 393.0 - SCREEN_EDGE_GAP + 0.5);
        assert!(shrunk.bounds[1] + shrunk.bounds[3] <= 516.0 + 0.5);
    }

    #[test]
    fn ipados_multi_scene_lifecycle_and_dynamic_type_scale() {
        let mut reg = SceneRegistryState::new();
        let s1 = reg.connect_scene(
            "scene-main",
            SurfaceSize {
                width: 1024,
                height: 768,
            },
            2.0,
            SafeAreaInsets::sanitized(24.0, 0.0, 20.0, 0.0),
            "UICTContentSizeCategoryL",
        );
        let s2 = reg.connect_scene(
            "scene-inspector",
            SurfaceSize {
                width: 480,
                height: 768,
            },
            2.0,
            SafeAreaInsets::sanitized(24.0, 0.0, 20.0, 0.0),
            "UIContentSizeCategoryAccessibilityLarge",
        );

        assert_eq!(reg.scene_count(), 2);
        assert_eq!(reg.find_by_persistent_id("scene-main"), Some(s1));
        assert_eq!(reg.find_by_persistent_id("scene-inspector"), Some(s2));
        assert_eq!(reg.find_by_persistent_id("unknown-scene"), None);
        assert!((reg.get(s1).unwrap().text_scale - 1.0).abs() < 1e-5);
        assert!((reg.get(s2).unwrap().text_scale - (33.0 / 17.0)).abs() < 1e-4);

        assert!(reg.transition_state(s1, SceneLifecycleState::ForegroundActive));
        assert!(reg.transition_state(s2, SceneLifecycleState::ForegroundActive));
        assert_eq!(reg.active_scene_id(), Some(s2));
        assert_eq!(reg.foreground_scene_ids(), vec![s1, s2]);

        // Background s2 -> active scene falls back to foreground s1
        assert!(reg.transition_state(s2, SceneLifecycleState::Background));
        assert_eq!(reg.active_scene_id(), Some(s1));
        assert_eq!(reg.foreground_scene_ids(), vec![s1]);

        // Dynamic Type update on s1
        let updated = reg
            .update_content_size_category(s1, "UICTContentSizeCategoryXS")
            .unwrap();
        assert!((updated - (14.0 / 17.0)).abs() < 1e-4);
        assert!((dynamic_type_text_scale("UICTContentSizeCategoryAccessibilityXXXL") - (53.0 / 17.0)).abs() < 1e-4);
        assert!((dynamic_type_text_scale("UnknownCategory") - 1.0).abs() < 1e-5);

        // Disconnect s1 -> s2 remains
        let removed = reg.disconnect_scene(s1).unwrap();
        assert_eq!(removed.state, SceneLifecycleState::Disconnected);
        assert_eq!(reg.scene_count(), 1);
    }

    #[test]
    fn window_material_recipe_handles_blur_glass_and_reduce_transparency() {
        let reduced = resolve_window_material(WindowMaterial::Acrylic, true, true, true);
        assert_eq!(reduced.support, MaterialSupport::None);
        assert_eq!(reduced.effect, IosBackdropEffect::None);

        let glass = resolve_window_material(WindowMaterial::Acrylic, true, false, true);
        assert_eq!(glass.support, MaterialSupport::Full);
        assert_eq!(
            glass.effect,
            IosBackdropEffect::UiGlassEffect {
                style: uikit::GLASS_EFFECT_STYLE_REGULAR
            }
        );
        assert!(!glass.clips_to_bounds);

        let fallback = resolve_window_material(WindowMaterial::Acrylic, false, false, false);
        assert_eq!(fallback.support, MaterialSupport::Full);
        assert_eq!(
            fallback.effect,
            IosBackdropEffect::UiBlurEffect {
                style: uikit::BLUR_STYLE_SYSTEM_MATERIAL_LIGHT
            }
        );
        assert!(fallback.clips_to_bounds);

        let vibrancy_glass = resolve_window_material(WindowMaterial::Vibrancy, true, false, true);
        assert_eq!(
            vibrancy_glass.effect,
            IosBackdropEffect::UiGlassEffect {
                style: uikit::GLASS_EFFECT_STYLE_CLEAR
            }
        );
    }
}
