//! Headless test platform, WGSL-equivalent CPU software renderer, retained `PaintSinkRecorder`,
//! declarative UI test DSL (`UiTestHarness`), live UI inspector (`UiInspector`),
//! and image export/diff utilities for Cuju.

mod clever_ffi;
pub mod headless;
pub mod imaging;
pub mod inspector;
pub mod paint_sink_recorder;
pub mod software_renderer;
pub mod ui_dsl;

#[cfg(test)]
mod tests;

pub use headless::{
    HeadlessPlatform, HeadlessPopup, HeadlessWaker, HeadlessWindow, ManualClock, MemoryClipboard,
    MonospaceTextSystem, TestNativeTextField, resolve_popup_placement,
};
pub use imaging::{
    ImageDiffReport, PixelMismatch, build_diff_rgba, compare_images, decode_png, decode_ppm,
    encode_png, encode_ppm, read_png, write_png, write_ppm,
};
pub use inspector::{
    DamageHeatEntry, DamageHeatmap, InspectorError, InspectorMetrics, InspectorNode,
    InspectorNodeStatus, InspectorSnapshot, NodePrimitiveCounts, UiInspector, a11y_role_name,
    compose_inspector_overlay,
};
pub use paint_sink_recorder::{
    PaintSinkRecorder, RecordedFrameClear, RecordedNode, RecordedPathDef,
};
pub use software_renderer::{PATH_FILL_RULE_EVEN_ODD, SoftwareRenderer};
pub use ui_dsl::{
    A11yNodeSnapshot, FrameSummary, NodeHandle, NodeRef, RENDER_FLAG_DISABLE_MEMO,
    RENDER_FLAG_DISABLE_PATCH, RENDER_FLAG_FORCE_FULL_REBUILD, TestDslError, UiQuery,
    UiTestHarness,
};

/// Version marker confirming `cuju-platform` and `cuju-abi` linkage.
pub const TESTING_API_VERSION: u32 = cuju_platform::PLATFORM_ABI_VERSION;

/// Lightweight handle for querying ABI version and constructing headless test components.
#[derive(Debug, Default)]
pub struct HeadlessHarness;

impl HeadlessHarness {
    /// Queries the compiled Clever ABI version.
    #[cfg(feature = "static-app")]
    pub fn abi_version() -> Result<u32, cuju_abi::TrapError> {
        cuju_abi::abi_version()
    }
}
