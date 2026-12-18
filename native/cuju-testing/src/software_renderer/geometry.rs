//! Pixel rectangle POD struct shared zero-copy with CleverLang.

use cuju_platform::SurfaceSize;

use crate::clever_ffi;

#[inline]
pub(super) fn round_up_granularity(value: u32, granularity: u32) -> u32 {
    clever_ffi::sw_round_up_granularity(value, granularity)
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct PxRect {
    pub(crate) x: i32,
    pub(crate) y: i32,
    pub(crate) width: i32,
    pub(crate) height: i32,
}

impl PxRect {
    pub(super) const fn new(x: i32, y: i32, width: i32, height: i32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }

    pub(super) const fn from_surface(size: SurfaceSize) -> Self {
        Self {
            x: 0,
            y: 0,
            width: if size.width > i32::MAX as u32 {
                i32::MAX
            } else {
                size.width as i32
            },
            height: if size.height > i32::MAX as u32 {
                i32::MAX
            } else {
                size.height as i32
            },
        }
    }

    pub(crate) const fn is_empty(self) -> bool {
        self.width <= 0 || self.height <= 0
    }

    pub(super) fn intersect(self, other: Self) -> Self {
        if self.is_empty() || other.is_empty() {
            return Self::default();
        }
        let left = (self.x as i64).max(other.x as i64);
        let top = (self.y as i64).max(other.y as i64);
        let right = (self.x as i64 + self.width as i64).min(other.x as i64 + other.width as i64);
        let bottom =
            (self.y as i64 + self.height as i64).min(other.y as i64 + other.height as i64);
        if right > left && bottom > top {
            Self::new(
                left.clamp(i32::MIN as i64, i32::MAX as i64) as i32,
                top.clamp(i32::MIN as i64, i32::MAX as i64) as i32,
                (right - left).min(i32::MAX as i64) as i32,
                (bottom - top).min(i32::MAX as i64) as i32,
            )
        } else {
            Self::default()
        }
    }
}
