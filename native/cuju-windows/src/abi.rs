//! Pure-Rust Win32, DWM, DirectComposition, DXGI, D3D11, DirectWrite, WIC, IMM32, OLE, and UIA
//! ABI structs, constants, COM IIDs, and vtable slot indices.
//!
//! All structures use `#[repr(C)]` matching the Windows SDK x86_64/aarch64 ABI headers so they
//! can be layout-verified on any host platform (including Linux x64) and passed directly over
//! `extern "system"` FFI on Windows.

use core::ffi::c_void;

/// COM/Win32 `GUID` (`16` bytes, little-endian `Data1`/`Data2`/`Data3`, raw `Data4`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct GUID {
    pub data1: u32,
    pub data2: u16,
    pub data3: u16,
    pub data4: [u8; 8],
}

impl GUID {
    /// Constructs a `GUID` from canonical Windows SDK components.
    pub const fn new(data1: u32, data2: u16, data3: u16, data4: [u8; 8]) -> Self {
        Self {
            data1,
            data2,
            data3,
            data4,
        }
    }
}

/// Win32 `HRESULT` (negative values indicate failure).
pub type HRESULT = i32;
pub type BOOL = i32;
pub type HWND = *mut c_void;
pub type HINSTANCE = *mut c_void;
pub type HMODULE = *mut c_void;
pub type HCURSOR = *mut c_void;
pub type HICON = *mut c_void;
pub type HBRUSH = *mut c_void;
pub type HMENU = *mut c_void;
pub type HANDLE = *mut c_void;
pub type HIMC = *mut c_void;
pub type HMONITOR = *mut c_void;
pub type HKL = *mut c_void;
pub type HKEY = isize;
pub type WPARAM = usize;
pub type LPARAM = isize;
pub type LRESULT = isize;
pub type ATOM = u16;
pub type DWORD = u32;
pub type UINT = u32;
pub type LONG = i32;

/// Returns `true` when an `HRESULT` indicates success (`hr >= 0`).
#[inline]
pub const fn succeeded(hr: HRESULT) -> bool {
    hr >= 0
}

/// Returns `true` when an `HRESULT` indicates failure (`hr < 0`).
#[inline]
pub const fn failed(hr: HRESULT) -> bool {
    hr < 0
}

/// Common Win32 / COM / DXGI `HRESULT` values.
pub mod hresult {
    use super::HRESULT;

    pub const S_OK: HRESULT = 0x0000_0000;
    pub const S_FALSE: HRESULT = 0x0000_0001;
    pub const E_NOTIMPL: HRESULT = 0x8000_4001_u32 as i32;
    pub const E_NOINTERFACE: HRESULT = 0x8000_4002_u32 as i32;
    pub const E_POINTER: HRESULT = 0x8000_4003_u32 as i32;
    pub const E_FAIL: HRESULT = 0x8000_4005_u32 as i32;
    pub const E_UNEXPECTED: HRESULT = 0x8000_FFFF_u32 as i32;
    pub const E_OUTOFMEMORY: HRESULT = 0x8007_000E_u32 as i32;
    pub const E_INVALIDARG: HRESULT = 0x8007_0057_u32 as i32;
    pub const E_NOT_SUFFICIENT_BUFFER: HRESULT = 0x8007_007A_u32 as i32;
    pub const RPC_E_CHANGED_MODE: HRESULT = 0x8001_0106_u32 as i32;
    pub const DXGI_STATUS_OCCLUDED: HRESULT = 0x087A_0001;
    pub const DXGI_ERROR_DEVICE_REMOVED: HRESULT = 0x887A_0005_u32 as i32;
    pub const DXGI_ERROR_DEVICE_RESET: HRESULT = 0x887A_0007_u32 as i32;
    pub const DXGI_ERROR_WAS_STILL_DRAWING: HRESULT = 0x887A_000A_u32 as i32;
    pub const DWRITE_E_NOCOLOR: HRESULT = 0x8898_500C_u32 as i32;
}

/// Canonical COM Interface & Class Identifiers (verified against Windows SDK headers).
pub mod iid {
    use super::GUID;

    pub const IUNKNOWN: GUID = GUID::new(
        0x0000_0000,
        0x0000,
        0x0000,
        [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
    );

    // DXGI & Direct3D 11
    pub const IDXGIDEVICE: GUID = GUID::new(
        0x54EC_77FA,
        0x1377,
        0x44E6,
        [0x8C, 0x32, 0x88, 0xFD, 0x5F, 0x44, 0xC8, 0x4C],
    );
    pub const IDXGIADAPTER1: GUID = GUID::new(
        0x2903_8F61,
        0x3839,
        0x4626,
        [0x91, 0xFD, 0x08, 0x68, 0x79, 0x01, 0x1A, 0x05],
    );
    pub const IDXGIFACTORY2: GUID = GUID::new(
        0x50C8_3A1C,
        0xE072,
        0x4C48,
        [0x87, 0xB0, 0x36, 0x30, 0xFA, 0x36, 0xA6, 0xD0],
    );
    pub const IDXGISWAPCHAIN2: GUID = GUID::new(
        0xA8BE_2AC4,
        0x199F,
        0x4946,
        [0xB3, 0x31, 0x79, 0x59, 0x9F, 0xB9, 0x8D, 0xE7],
    );
    pub const ID3D11DEVICE: GUID = GUID::new(
        0xDB6F_6DDB,
        0xAC77,
        0x4E88,
        [0x82, 0x53, 0x81, 0x9D, 0xF9, 0xBB, 0xF1, 0x40],
    );
    pub const ID3D11TEXTURE2D: GUID = GUID::new(
        0x6F15_AAF2,
        0xD208,
        0x4E89,
        [0x9A, 0xB4, 0x48, 0x95, 0x35, 0xD3, 0x4F, 0x9C],
    );
    pub const IDCOMPOSITIONDEVICE: GUID = GUID::new(
        0xC37E_A93A,
        0xE7AA,
        0x450D,
        [0xB1, 0x6F, 0x97, 0x46, 0xCB, 0x04, 0x07, 0xF3],
    );

    // DirectWrite
    pub const IDWRITEFACTORY: GUID = GUID::new(
        0xB859_EE5A,
        0xD838,
        0x4B5B,
        [0xA2, 0xE8, 0x1A, 0xDC, 0x7D, 0x93, 0xDB, 0x48],
    );
    pub const IDWRITEFACTORY2: GUID = GUID::new(
        0x0439_FC60,
        0xCA44,
        0x4994,
        [0x8D, 0xEE, 0x3A, 0x9A, 0xF7, 0xB7, 0x32, 0xEC],
    );
    pub const IDWRITEFACTORY4: GUID = GUID::new(
        0x4B0B_5BD3,
        0x0797,
        0x4549,
        [0x8A, 0xC5, 0xFE, 0x91, 0x5C, 0xC5, 0x38, 0x56],
    );
    pub const IDWRITETEXTANALYSISSOURCE: GUID = GUID::new(
        0x688E_1A58,
        0x5094,
        0x47C8,
        [0xAD, 0xC8, 0xFB, 0xCE, 0xA6, 0x0A, 0xE9, 0x2B],
    );
    pub const IDWRITETEXTANALYSISSINK: GUID = GUID::new(
        0x5810_CD44,
        0x0CA0,
        0x4701,
        [0xB3, 0xFA, 0xBE, 0xC5, 0x18, 0x2A, 0xE4, 0xF6],
    );
    pub const IDWRITEFONTFACE2: GUID = GUID::new(
        0xD8B7_68FF,
        0x64BC,
        0x4E66,
        [0x98, 0x2B, 0xEC, 0x8E, 0x87, 0xF6, 0x93, 0xF7],
    );

    // WIC (Windows Imaging Component)
    pub const CLSID_WICIMAGINGFACTORY2: GUID = GUID::new(
        0x317D_06E8,
        0x5F24,
        0x433D,
        [0xBD, 0xF7, 0x79, 0xCE, 0x68, 0xD8, 0xAB, 0xC2],
    );
    pub const IWICIMAGINGFACTORY: GUID = GUID::new(
        0xEC5E_C8A9,
        0xC395,
        0x4314,
        [0x9C, 0x77, 0x54, 0xD7, 0xA9, 0x35, 0xFF, 0x70],
    );
    pub const GUID_WICPIXELFORMAT32BPPPBGRA: GUID = GUID::new(
        0x6FDD_C324,
        0x4E03,
        0x4BFE,
        [0xB1, 0x85, 0x3D, 0x77, 0x76, 0x8D, 0xC9, 0x10],
    );
    pub const GUID_WICPIXELFORMAT32BPPPRGBA: GUID = GUID::new(
        0x3CC4_A650,
        0xA527,
        0x4D37,
        [0xA9, 0x16, 0x31, 0x42, 0xC7, 0xEB, 0xED, 0xBA],
    );

    // OLE Drag & Drop
    pub const IDATAOBJECT: GUID = GUID::new(
        0x0000_010E,
        0x0000,
        0x0000,
        [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
    );
    pub const IDROPTARGET: GUID = GUID::new(
        0x0000_0122,
        0x0000,
        0x0000,
        [0xC0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
    );

    // UI Automation
    pub const IRAW_ELEMENT_PROVIDER_SIMPLE: GUID = GUID::new(
        0xD6DD_68D1,
        0x86FD,
        0x4332,
        [0x86, 0x66, 0x9A, 0xBE, 0xDE, 0xA2, 0xD2, 0x4C],
    );
}

/// Verified COM vtable slot indices (matching Windows SDK 10.0.26100 headers).
pub mod vtable_slot {
    // IUnknown
    pub const IUNKNOWN_QUERY_INTERFACE: usize = 0;
    pub const IUNKNOWN_ADD_REF: usize = 1;
    pub const IUNKNOWN_RELEASE: usize = 2;

    // IDXGIObject / IDXGIDevice / IDXGIAdapter / IDXGIFactory2 / IDXGISwapChain2
    pub const IDXGI_OBJECT_GET_PARENT: usize = 6;
    pub const IDXGI_DEVICE_GET_ADAPTER: usize = 7;
    pub const IDXGI_ADAPTER_ENUM_OUTPUTS: usize = 7;
    pub const IDXGI_ADAPTER1_GET_DESC1: usize = 10;
    pub const IDXGI_OUTPUT_WAIT_FOR_VBLANK: usize = 10;
    pub const IDXGI_FACTORY_MAKE_WINDOW_ASSOCIATION: usize = 8;
    pub const IDXGI_FACTORY2_CREATE_SWAP_CHAIN_FOR_HWND: usize = 15;
    pub const IDXGI_FACTORY2_CREATE_SWAP_CHAIN_FOR_COMPOSITION: usize = 24;
    pub const IDXGI_SWAP_CHAIN_PRESENT: usize = 8;
    pub const IDXGI_SWAP_CHAIN_GET_BUFFER: usize = 9;
    pub const IDXGI_SWAP_CHAIN_RESIZE_BUFFERS: usize = 13;
    pub const IDXGI_SWAP_CHAIN1_PRESENT1: usize = 22;
    pub const IDXGI_SWAP_CHAIN2_SET_MAXIMUM_FRAME_LATENCY: usize = 31;
    pub const IDXGI_SWAP_CHAIN2_GET_FRAME_LATENCY_WAITABLE_OBJECT: usize = 33;

    // ID3D11Device
    pub const ID3D11_DEVICE_CREATE_BUFFER: usize = 3;
    pub const ID3D11_DEVICE_CREATE_TEXTURE2D: usize = 5;
    pub const ID3D11_DEVICE_CREATE_SHADER_RESOURCE_VIEW: usize = 7;
    pub const ID3D11_DEVICE_CREATE_RENDER_TARGET_VIEW: usize = 9;
    pub const ID3D11_DEVICE_CREATE_DEPTH_STENCIL_VIEW: usize = 10;
    pub const ID3D11_DEVICE_CREATE_INPUT_LAYOUT: usize = 11;
    pub const ID3D11_DEVICE_CREATE_VERTEX_SHADER: usize = 12;
    pub const ID3D11_DEVICE_CREATE_PIXEL_SHADER: usize = 15;
    pub const ID3D11_DEVICE_CREATE_BLEND_STATE: usize = 20;
    pub const ID3D11_DEVICE_CREATE_DEPTH_STENCIL_STATE: usize = 21;
    pub const ID3D11_DEVICE_CREATE_RASTERIZER_STATE: usize = 22;
    pub const ID3D11_DEVICE_CREATE_SAMPLER_STATE: usize = 23;
    pub const ID3D11_DEVICE_GET_FEATURE_LEVEL: usize = 37;
    pub const ID3D11_DEVICE_GET_DEVICE_REMOVED_REASON: usize = 39;
    pub const ID3D11_DEVICE_GET_IMMEDIATE_CONTEXT: usize = 40;

    // ID3D11DeviceContext
    pub const ID3D11_CTX_VS_SET_CONSTANT_BUFFERS: usize = 7;
    pub const ID3D11_CTX_PS_SET_SHADER_RESOURCES: usize = 8;
    pub const ID3D11_CTX_PS_SET_SHADER: usize = 9;
    pub const ID3D11_CTX_PS_SET_SAMPLERS: usize = 10;
    pub const ID3D11_CTX_VS_SET_SHADER: usize = 11;
    pub const ID3D11_CTX_DRAW: usize = 13;
    pub const ID3D11_CTX_MAP: usize = 14;
    pub const ID3D11_CTX_UNMAP: usize = 15;
    pub const ID3D11_CTX_PS_SET_CONSTANT_BUFFERS: usize = 16;
    pub const ID3D11_CTX_IA_SET_INPUT_LAYOUT: usize = 17;
    pub const ID3D11_CTX_IA_SET_VERTEX_BUFFERS: usize = 18;
    pub const ID3D11_CTX_DRAW_INSTANCED: usize = 21;
    pub const ID3D11_CTX_IA_SET_PRIMITIVE_TOPOLOGY: usize = 24;
    pub const ID3D11_CTX_VS_SET_SHADER_RESOURCES: usize = 25;
    pub const ID3D11_CTX_OM_SET_RENDER_TARGETS: usize = 33;
    pub const ID3D11_CTX_OM_SET_BLEND_STATE: usize = 35;
    pub const ID3D11_CTX_OM_SET_DEPTH_STENCIL_STATE: usize = 36;
    pub const ID3D11_CTX_RS_SET_STATE: usize = 43;
    pub const ID3D11_CTX_RS_SET_VIEWPORTS: usize = 44;
    pub const ID3D11_CTX_RS_SET_SCISSOR_RECTS: usize = 45;
    pub const ID3D11_CTX_COPY_SUBRESOURCE_REGION: usize = 46;
    pub const ID3D11_CTX_COPY_RESOURCE: usize = 47;
    pub const ID3D11_CTX_UPDATE_SUBRESOURCE: usize = 48;
    pub const ID3D11_CTX_CLEAR_RENDER_TARGET_VIEW: usize = 50;
    pub const ID3D11_CTX_CLEAR_DEPTH_STENCIL_VIEW: usize = 53;
    pub const ID3D11_CTX_GENERATE_MIPS: usize = 54;
    pub const ID3D11_CTX_RESOLVE_SUBRESOURCE: usize = 57;
    pub const ID3D11_CTX_CLEAR_STATE: usize = 110;
    pub const ID3D11_CTX_FLUSH: usize = 111;

    // ID3DBlob
    pub const ID3D_BLOB_GET_BUFFER_POINTER: usize = 3;
    pub const ID3D_BLOB_GET_BUFFER_SIZE: usize = 4;

    // IDCompositionDevice / Target / Visual
    pub const IDCOMP_DEVICE_COMMIT: usize = 3;
    pub const IDCOMP_DEVICE_CREATE_TARGET_FOR_HWND: usize = 6;
    pub const IDCOMP_DEVICE_CREATE_VISUAL: usize = 7;
    pub const IDCOMP_TARGET_SET_ROOT: usize = 3;
    pub const IDCOMP_VISUAL_SET_CONTENT: usize = 15;

    // DirectWrite
    pub const IDWRITE_FACTORY_GET_SYSTEM_FONT_COLLECTION: usize = 3;
    pub const IDWRITE_FACTORY_CREATE_TEXT_ANALYZER: usize = 21;
    pub const IDWRITE_FACTORY_CREATE_GLYPH_RUN_ANALYSIS: usize = 23;
    pub const IDWRITE_FACTORY2_GET_SYSTEM_FONT_FALLBACK: usize = 26;
    pub const IDWRITE_FACTORY4_TRANSLATE_COLOR_GLYPH_RUN: usize = 40;
    pub const IDWRITE_FONT_FALLBACK_MAP_CHARACTERS: usize = 3;
    pub const IDWRITE_TEXT_ANALYZER_ANALYZE_SCRIPT: usize = 3;
    pub const IDWRITE_TEXT_ANALYZER_GET_GLYPHS: usize = 7;
    pub const IDWRITE_TEXT_ANALYZER_GET_GLYPH_PLACEMENTS: usize = 8;
    pub const IDWRITE_FONT_COLLECTION_GET_FONT_FAMILY: usize = 4;
    pub const IDWRITE_FONT_COLLECTION_FIND_FAMILY_NAME: usize = 5;
    pub const IDWRITE_FONT_FAMILY_GET_FIRST_MATCHING_FONT: usize = 7;
    pub const IDWRITE_FONT_CREATE_FONT_FACE: usize = 13;
    pub const IDWRITE_FONT_FACE_GET_METRICS: usize = 8;
    pub const IDWRITE_FONT_FACE_GET_DESIGN_GLYPH_METRICS: usize = 10;
    pub const IDWRITE_FONT_FACE_GET_GLYPH_INDICES: usize = 11;
    pub const IDWRITE_GLYPH_RUN_ANALYSIS_GET_ALPHA_TEXTURE_BOUNDS: usize = 3;
    pub const IDWRITE_GLYPH_RUN_ANALYSIS_CREATE_ALPHA_TEXTURE: usize = 4;
    pub const IDWRITE_COLOR_ENUM_MOVE_NEXT: usize = 3;
    pub const IDWRITE_COLOR_ENUM1_GET_CURRENT_RUN: usize = 5;

    // WIC
    pub const IWIC_FACTORY_CREATE_DECODER_FROM_STREAM: usize = 4;
    pub const IWIC_FACTORY_CREATE_FORMAT_CONVERTER: usize = 10;
    pub const IWIC_FACTORY_CREATE_STREAM: usize = 14;
    pub const IWIC_STREAM_INITIALIZE_FROM_MEMORY: usize = 16;
    pub const IWIC_DECODER_GET_FRAME: usize = 13;
    pub const IWIC_BITMAP_SOURCE_GET_SIZE: usize = 3;
    pub const IWIC_BITMAP_SOURCE_COPY_PIXELS: usize = 7;
    pub const IWIC_FORMAT_CONVERTER_INITIALIZE: usize = 8;

    // OLE IDropTarget / IDataObject
    pub const IDATA_OBJECT_GET_DATA: usize = 3;
    pub const IDROP_TARGET_DRAG_ENTER: usize = 3;
    pub const IDROP_TARGET_DRAG_OVER: usize = 4;
    pub const IDROP_TARGET_DRAG_LEAVE: usize = 5;
    pub const IDROP_TARGET_DROP: usize = 6;
}

/// Win32 `POINT` (`8` bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct POINT {
    pub x: i32,
    pub y: i32,
}

/// Win32 `SIZE` (`8` bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SIZE {
    pub cx: i32,
    pub cy: i32,
}

/// Win32 `RECT` / `D3D11_RECT` (`16` bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RECT {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
}

impl RECT {
    /// Width of the rectangle clamped to `>= 0`.
    #[inline]
    pub const fn width(self) -> i32 {
        let w = self.right - self.left;
        if w > 0 { w } else { 0 }
    }

    /// Height of the rectangle clamped to `>= 0`.
    #[inline]
    pub const fn height(self) -> i32 {
        let h = self.bottom - self.top;
        if h > 0 { h } else { 0 }
    }

    /// Area in pixels (`u64`), returning `0` for empty or inverted rectangles.
    #[inline]
    pub const fn area(self) -> u64 {
        (self.width() as u64) * (self.height() as u64)
    }

    /// Returns `true` when the rectangle has zero width or zero height.
    #[inline]
    pub const fn is_empty(self) -> bool {
        self.right <= self.left || self.bottom <= self.top
    }
}

/// Win32 `MARGINS` (`16` bytes, `uxtheme.h` / `dwmapi.h`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MARGINS {
    pub cx_left_width: i32,
    pub cx_right_width: i32,
    pub cy_top_height: i32,
    pub cy_bottom_height: i32,
}

/// Win32 `WNDPROC` callback signature.
pub type WndProc = unsafe extern "system" fn(HWND, UINT, WPARAM, LPARAM) -> LRESULT;

/// Win32 `WNDCLASSEXW` (`80` bytes on 64-bit).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct WNDCLASSEXW {
    pub cb_size: UINT,
    pub style: UINT,
    pub lpfn_wnd_proc: Option<WndProc>,
    pub cb_cls_extra: i32,
    pub cb_wnd_extra: i32,
    pub h_instance: HINSTANCE,
    pub h_icon: HICON,
    pub h_cursor: HCURSOR,
    pub hbr_background: HBRUSH,
    pub lpsz_menu_name: *const u16,
    pub lpsz_class_name: *const u16,
    pub h_icon_sm: HICON,
}

/// Win32 `MSG` (`48` bytes on 64-bit).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct MSG {
    pub hwnd: HWND,
    pub message: UINT,
    pub w_param: WPARAM,
    pub l_param: LPARAM,
    pub time: DWORD,
    pub pt: POINT,
}

/// Win32 `CREATESTRUCTW` (`80` bytes on 64-bit).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct CREATESTRUCTW {
    pub lp_create_params: *mut c_void,
    pub h_instance: HINSTANCE,
    pub h_menu: HMENU,
    pub hwnd_parent: HWND,
    pub cy: i32,
    pub cx: i32,
    pub y: i32,
    pub x: i32,
    pub style: LONG,
    pub lpsz_name: *const u16,
    pub lpsz_class: *const u16,
    pub dw_ex_style: DWORD,
}

/// Win32 `NCCALCSIZE_PARAMS` (`56` bytes on 64-bit).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct NCCALCSIZE_PARAMS {
    pub rgrc: [RECT; 3],
    pub lppos: *mut c_void,
}

/// Win32 `MINMAXINFO` (`40` bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct MINMAXINFO {
    pub pt_reserved: POINT,
    pub pt_max_size: POINT,
    pub pt_max_position: POINT,
    pub pt_min_track_size: POINT,
    pub pt_max_track_size: POINT,
}

/// Win32 `MONITORINFO` (`40` bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct MONITORINFO {
    pub cb_size: DWORD,
    pub rc_monitor: RECT,
    pub rc_work: RECT,
    pub dw_flags: DWORD,
}

/// Win32 `WINDOWPLACEMENT` (`44` bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct WINDOWPLACEMENT {
    pub length: UINT,
    pub flags: UINT,
    pub show_cmd: UINT,
    pub pt_min_position: POINT,
    pub pt_max_position: POINT,
    pub rc_normal_position: RECT,
}

/// Win32 `PAINTSTRUCT` (`72` bytes on 64-bit).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct PAINTSTRUCT {
    pub hdc: *mut c_void,
    pub f_erase: BOOL,
    pub rc_paint: RECT,
    pub f_restore: BOOL,
    pub f_inc_update: BOOL,
    pub rgb_reserved: [u8; 32],
}

/// Win32 `TRACKMOUSEEVENT` (`24` bytes on 64-bit).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct TRACKMOUSEEVENT {
    pub cb_size: DWORD,
    pub dw_flags: DWORD,
    pub hwnd_track: HWND,
    pub dw_hover_time: DWORD,
}

/// Win32 `HIGHCONTRASTW` (`16` bytes on 64-bit).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct HIGHCONTRASTW {
    pub cb_size: UINT,
    pub dw_flags: DWORD,
    pub lpsz_default_scheme: *mut u16,
}

/// IMM32 `COMPOSITIONFORM` (`28` bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct COMPOSITIONFORM {
    pub dw_style: DWORD,
    pub pt_current_pos: POINT,
    pub rc_area: RECT,
}

/// IMM32 `CANDIDATEFORM` (`32` bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CANDIDATEFORM {
    pub dw_index: DWORD,
    pub dw_style: DWORD,
    pub pt_current_pos: POINT,
    pub rc_area: RECT,
}

/// Win32 `DXGI_SAMPLE_DESC` (`8` bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DXGI_SAMPLE_DESC {
    pub count: u32,
    pub quality: u32,
}

/// DXGI 1.2 `DXGI_SWAP_CHAIN_DESC1` (`48` bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DXGI_SWAP_CHAIN_DESC1 {
    pub width: u32,
    pub height: u32,
    pub format: u32,
    pub stereo: BOOL,
    pub sample_desc: DXGI_SAMPLE_DESC,
    pub buffer_usage: u32,
    pub buffer_count: u32,
    pub scaling: u32,
    pub swap_effect: u32,
    pub alpha_mode: u32,
    pub flags: u32,
}

/// DXGI 1.2 `DXGI_PRESENT_PARAMETERS` (`32` bytes on 64-bit).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct DXGI_PRESENT_PARAMETERS {
    pub dirty_rects_count: u32,
    pub p_dirty_rects: *mut RECT,
    pub p_scroll_rect: *mut RECT,
    pub p_scroll_offset: *mut POINT,
}

/// D3D11 `D3D11_BUFFER_DESC` (`24` bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct D3D11_BUFFER_DESC {
    pub byte_width: u32,
    pub usage: u32,
    pub bind_flags: u32,
    pub cpu_access_flags: u32,
    pub misc_flags: u32,
    pub structure_byte_stride: u32,
}

/// D3D11 `D3D11_TEXTURE2D_DESC` (`44` bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct D3D11_TEXTURE2D_DESC {
    pub width: u32,
    pub height: u32,
    pub mip_levels: u32,
    pub array_size: u32,
    pub format: u32,
    pub sample_desc: DXGI_SAMPLE_DESC,
    pub usage: u32,
    pub bind_flags: u32,
    pub cpu_access_flags: u32,
    pub misc_flags: u32,
}

/// D3D11 `D3D11_SUBRESOURCE_DATA` (`16` bytes on 64-bit).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct D3D11_SUBRESOURCE_DATA {
    pub p_sys_mem: *const c_void,
    pub sys_mem_pitch: u32,
    pub sys_mem_slice_pitch: u32,
}

/// D3D11 `D3D11_SHADER_RESOURCE_VIEW_DESC` (`24` bytes, covers BufferEx raw view & Texture2DArray).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct D3D11_SHADER_RESOURCE_VIEW_DESC {
    pub format: u32,
    pub view_dimension: u32,
    pub union0: u32,
    pub union1: u32,
    pub union2: u32,
    pub union3: u32,
}

/// D3D11 `D3D11_RENDER_TARGET_VIEW_DESC` (`20` bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct D3D11_RENDER_TARGET_VIEW_DESC {
    pub format: u32,
    pub view_dimension: u32,
    pub union0: u32,
    pub union1: u32,
    pub union2: u32,
}

/// D3D11 `D3D11_DEPTH_STENCIL_VIEW_DESC` (`24` bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct D3D11_DEPTH_STENCIL_VIEW_DESC {
    pub format: u32,
    pub view_dimension: u32,
    pub flags: u32,
    pub union0: u32,
    pub union1: u32,
    pub union2: u32,
}

/// D3D11 `D3D11_INPUT_ELEMENT_DESC` (`32` bytes on 64-bit).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct D3D11_INPUT_ELEMENT_DESC {
    pub semantic_name: *const i8,
    pub semantic_index: u32,
    pub format: u32,
    pub input_slot: u32,
    pub aligned_byte_offset: u32,
    pub input_slot_class: u32,
    pub instance_data_step_rate: u32,
}

/// D3D11 `D3D11_RENDER_TARGET_BLEND_DESC` (`32` bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct D3D11_RENDER_TARGET_BLEND_DESC {
    pub blend_enable: BOOL,
    pub src_blend: u32,
    pub dest_blend: u32,
    pub blend_op: u32,
    pub src_blend_alpha: u32,
    pub dest_blend_alpha: u32,
    pub blend_op_alpha: u32,
    pub render_target_write_mask: u8,
}

/// D3D11 `D3D11_BLEND_DESC` (`264` bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct D3D11_BLEND_DESC {
    pub alpha_to_coverage_enable: BOOL,
    pub independent_blend_enable: BOOL,
    pub render_target: [D3D11_RENDER_TARGET_BLEND_DESC; 8],
}

/// D3D11 `D3D11_RASTERIZER_DESC` (`40` bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct D3D11_RASTERIZER_DESC {
    pub fill_mode: u32,
    pub cull_mode: u32,
    pub front_counter_clockwise: BOOL,
    pub depth_bias: i32,
    pub depth_bias_clamp: f32,
    pub slope_scaled_depth_bias: f32,
    pub depth_clip_enable: BOOL,
    pub scissor_enable: BOOL,
    pub multisample_enable: BOOL,
    pub antialiased_line_enable: BOOL,
}

/// D3D11 `D3D11_DEPTH_STENCILOP_DESC` (`16` bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct D3D11_DEPTH_STENCILOP_DESC {
    pub stencil_fail_op: u32,
    pub stencil_depth_fail_op: u32,
    pub stencil_pass_op: u32,
    pub stencil_func: u32,
}

/// D3D11 `D3D11_DEPTH_STENCIL_DESC` (`52` bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct D3D11_DEPTH_STENCIL_DESC {
    pub depth_enable: BOOL,
    pub depth_write_mask: u32,
    pub depth_func: u32,
    pub stencil_enable: BOOL,
    pub stencil_read_mask: u8,
    pub stencil_write_mask: u8,
    pub front_face: D3D11_DEPTH_STENCILOP_DESC,
    pub back_face: D3D11_DEPTH_STENCILOP_DESC,
}

/// D3D11 `D3D11_VIEWPORT` (`24` bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct D3D11_VIEWPORT {
    pub top_left_x: f32,
    pub top_left_y: f32,
    pub width: f32,
    pub height: f32,
    pub min_depth: f32,
    pub max_depth: f32,
}

/// D3D11 `D3D11_MAPPED_SUBRESOURCE` (`16` bytes on 64-bit).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct D3D11_MAPPED_SUBRESOURCE {
    pub p_data: *mut c_void,
    pub row_pitch: u32,
    pub depth_pitch: u32,
}

/// D3D11 `D3D11_SAMPLER_DESC` (`52` bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct D3D11_SAMPLER_DESC {
    pub filter: u32,
    pub address_u: u32,
    pub address_v: u32,
    pub address_w: u32,
    pub mip_lod_bias: f32,
    pub max_anisotropy: u32,
    pub comparison_func: u32,
    pub border_color: [f32; 4],
    pub min_lod: f32,
    pub max_lod: f32,
}

/// D3D11 `D3D11_BOX` (`24` bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct D3D11_BOX {
    pub left: u32,
    pub top: u32,
    pub front: u32,
    pub right: u32,
    pub bottom: u32,
    pub back: u32,
}

/// DirectWrite `DWRITE_FONT_METRICS` (`20` bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DWRITE_FONT_METRICS {
    pub design_units_per_em: u16,
    pub ascent: u16,
    pub descent: u16,
    pub line_gap: i16,
    pub cap_height: u16,
    pub x_height: u16,
    pub underline_position: i16,
    pub underline_thickness: u16,
    pub strikethrough_position: i16,
    pub strikethrough_thickness: u16,
}

/// DirectWrite `DWRITE_GLYPH_METRICS` (`28` bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DWRITE_GLYPH_METRICS {
    pub left_side_bearing: i32,
    pub advance_width: u32,
    pub right_side_bearing: i32,
    pub top_side_bearing: i32,
    pub advance_height: u32,
    pub bottom_side_bearing: i32,
    pub vertical_origin_y: i32,
}

/// DirectWrite `DWRITE_GLYPH_OFFSET` (`8` bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DWRITE_GLYPH_OFFSET {
    pub advance_offset: f32,
    pub ascender_offset: f32,
}

/// DirectWrite `DWRITE_GLYPH_RUN` (`48` bytes on 64-bit).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct DWRITE_GLYPH_RUN {
    pub font_face: *mut c_void,
    pub font_em_size: f32,
    pub glyph_count: u32,
    pub glyph_indices: *const u16,
    pub glyph_advances: *const f32,
    pub glyph_offsets: *const DWRITE_GLYPH_OFFSET,
    pub is_sideways: BOOL,
    pub bidi_level: u32,
}

/// DirectWrite `DWRITE_MATRIX` (`24` bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DWRITE_MATRIX {
    pub m11: f32,
    pub m12: f32,
    pub m21: f32,
    pub m22: f32,
    pub dx: f32,
    pub dy: f32,
}

/// Direct2D `D2D1_POINT_2F` (`8` bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct D2D1_POINT_2F {
    pub x: f32,
    pub y: f32,
}

/// DirectWrite `DWRITE_COLOR_F` (`16` bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DWRITE_COLOR_F {
    pub r: f32,
    pub g: f32,
    pub b: f32,
    pub a: f32,
}

/// DirectWrite `DWRITE_COLOR_GLYPH_RUN1` (`96` bytes on 64-bit).
///
/// Mirrors Windows SDK `dwrite_3.h` where `DWRITE_COLOR_GLYPH_RUN1` inherits from
/// `DWRITE_COLOR_GLYPH_RUN` (size `88` with 6 bytes of tail padding after `paletteIndex` for
/// 8-byte struct alignment before `glyphImageFormat` at offset `88`).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct DWRITE_COLOR_GLYPH_RUN1 {
    pub glyph_run: DWRITE_GLYPH_RUN,
    pub glyph_run_description: *const c_void,
    pub baseline_origin_x: f32,
    pub baseline_origin_y: f32,
    pub run_color: DWRITE_COLOR_F,
    pub palette_index: u16,
    pub _pad: u16,
    pub _pad1: u32,
    pub glyph_image_format: u32,
    pub measuring_mode: u32,
}

#[cfg(target_pointer_width = "64")]
const _: () = {
    assert!(core::mem::size_of::<DWRITE_COLOR_GLYPH_RUN1>() == 96);
    assert!(core::mem::offset_of!(DWRITE_COLOR_GLYPH_RUN1, palette_index) == 80);
    assert!(core::mem::offset_of!(DWRITE_COLOR_GLYPH_RUN1, glyph_image_format) == 88);
    assert!(core::mem::offset_of!(DWRITE_COLOR_GLYPH_RUN1, measuring_mode) == 92);
};

/// DirectWrite `DWRITE_SCRIPT_ANALYSIS` (`8` bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct DWRITE_SCRIPT_ANALYSIS {
    pub script: u16,
    pub shapes: u32,
}

/// Win32 Shell `APPBARDATA` (`48` bytes on 64-bit, `shellapi.h`).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct APPBARDATA {
    pub cb_size: DWORD,
    pub h_wnd: HWND,
    pub u_callback_message: UINT,
    pub u_edge: UINT,
    pub rc: RECT,
    pub l_param: LPARAM,
}

/// WIC `WICRect` (`16` bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WICRect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

/// OLE `FORMATETC` (`32` bytes on 64-bit).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct FORMATETC {
    pub cf_format: u16,
    pub ptd: *mut c_void,
    pub dw_aspect: DWORD,
    pub lindex: i32,
    pub tymed: DWORD,
}

/// OLE `STGMEDIUM` (`24` bytes on 64-bit).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct STGMEDIUM {
    pub tymed: DWORD,
    pub handle: HANDLE,
    pub p_unk_for_release: *mut c_void,
}

/// Win32 `ACCENT_POLICY` for Win10 `SetWindowCompositionAttribute` (`16` bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ACCENT_POLICY {
    pub accent_state: u32,
    pub accent_flags: u32,
    pub gradient_color: u32,
    pub animation_id: u32,
}

/// Win32 `WINDOWCOMPOSITIONATTRIBDATA` (`24` bytes on 64-bit).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct WINDOWCOMPOSITIONATTRIBDATA {
    pub attrib: u32,
    pub pv_data: *mut c_void,
    pub cb_data: usize,
}

/// Core D3D11 / DXGI numeric constants.
pub mod d3d {
    pub const DXGI_FORMAT_UNKNOWN: u32 = 0;
    pub const DXGI_FORMAT_R32G32_FLOAT: u32 = 16;
    pub const DXGI_FORMAT_R8G8B8A8_UNORM: u32 = 28;
    pub const DXGI_FORMAT_R32_TYPELESS: u32 = 39;
    pub const DXGI_FORMAT_R32_UINT: u32 = 42;
    pub const DXGI_FORMAT_D24_UNORM_S8_UINT: u32 = 45;
    pub const DXGI_FORMAT_R8_UNORM: u32 = 61;
    pub const DXGI_FORMAT_B8G8R8A8_UNORM: u32 = 87;

    pub const DXGI_USAGE_SHADER_INPUT: u32 = 0x10;
    pub const DXGI_USAGE_RENDER_TARGET_OUTPUT: u32 = 0x20;
    pub const DXGI_SCALING_STRETCH: u32 = 0;
    pub const DXGI_SCALING_NONE: u32 = 1;
    pub const DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL: u32 = 3;
    pub const DXGI_ALPHA_MODE_PREMULTIPLIED: u32 = 1;
    pub const DXGI_ALPHA_MODE_IGNORE: u32 = 3;
    pub const DXGI_SWAP_CHAIN_FLAG_FRAME_LATENCY_WAITABLE_OBJECT: u32 = 64;
    pub const DXGI_MWA_NO_WINDOW_CHANGES: u32 = 1;
    pub const DXGI_MWA_NO_ALT_ENTER: u32 = 2;
    pub const DXGI_PRESENT_TEST: u32 = 0x0000_0001;

    pub const D3D_DRIVER_TYPE_HARDWARE: u32 = 1;
    pub const D3D_DRIVER_TYPE_WARP: u32 = 5;
    pub const D3D_FEATURE_LEVEL_11_0: u32 = 0xB000;
    pub const D3D_FEATURE_LEVEL_11_1: u32 = 0xB100;
    pub const D3D11_SDK_VERSION: u32 = 7;
    pub const D3D11_CREATE_DEVICE_SINGLETHREADED: u32 = 0x1;
    pub const D3D11_CREATE_DEVICE_BGRA_SUPPORT: u32 = 0x20;

    pub const D3D11_USAGE_DEFAULT: u32 = 0;
    pub const D3D11_USAGE_IMMUTABLE: u32 = 1;
    pub const D3D11_USAGE_DYNAMIC: u32 = 2;
    pub const D3D11_USAGE_STAGING: u32 = 3;

    pub const D3D11_BIND_VERTEX_BUFFER: u32 = 0x1;
    pub const D3D11_BIND_CONSTANT_BUFFER: u32 = 0x4;
    pub const D3D11_BIND_SHADER_RESOURCE: u32 = 0x8;
    pub const D3D11_BIND_RENDER_TARGET: u32 = 0x20;
    pub const D3D11_BIND_DEPTH_STENCIL: u32 = 0x40;

    pub const D3D11_CPU_ACCESS_WRITE: u32 = 0x10000;
    pub const D3D11_CPU_ACCESS_READ: u32 = 0x20000;

    pub const D3D11_RESOURCE_MISC_GENERATE_MIPS: u32 = 0x1;
    pub const D3D11_RESOURCE_MISC_BUFFER_ALLOW_RAW_VIEWS: u32 = 0x20;
    pub const D3D11_RESOURCE_MISC_BUFFER_STRUCTURED: u32 = 0x40;

    pub const D3D11_SRV_DIMENSION_BUFFER: u32 = 1;
    pub const D3D11_SRV_DIMENSION_TEXTURE2D: u32 = 4;
    pub const D3D11_SRV_DIMENSION_TEXTURE2DARRAY: u32 = 5;
    pub const D3D11_SRV_DIMENSION_BUFFEREX: u32 = 11;
    pub const D3D11_BUFFEREX_SRV_FLAG_RAW: u32 = 0x1;

    pub const D3D11_RTV_DIMENSION_TEXTURE2D: u32 = 4;
    pub const D3D11_RTV_DIMENSION_TEXTURE2DARRAY: u32 = 5;
    pub const D3D11_RTV_DIMENSION_TEXTURE2DMS: u32 = 6;
    pub const D3D11_DSV_DIMENSION_TEXTURE2DMS: u32 = 5;

    pub const D3D11_MAP_READ: u32 = 1;
    pub const D3D11_MAP_WRITE_DISCARD: u32 = 4;

    pub const D3D11_INPUT_PER_VERTEX_DATA: u32 = 0;

    pub const D3D11_BLEND_ZERO: u32 = 1;
    pub const D3D11_BLEND_ONE: u32 = 2;
    pub const D3D11_BLEND_INV_SRC_COLOR: u32 = 4;
    pub const D3D11_BLEND_INV_SRC_ALPHA: u32 = 6;
    pub const D3D11_BLEND_OP_ADD: u32 = 1;
    pub const D3D11_COLOR_WRITE_ENABLE_ALL: u8 = 0xF;

    pub const D3D11_FILL_SOLID: u32 = 3;
    pub const D3D11_CULL_NONE: u32 = 1;
    pub const D3D11_PRIMITIVE_TOPOLOGY_TRIANGLELIST: u32 = 4;
    pub const D3D11_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP: u32 = 5;

    pub const D3D11_FILTER_MIN_MAG_MIP_LINEAR: u32 = 0x15;
    pub const D3D11_TEXTURE_ADDRESS_CLAMP: u32 = 3;
    pub const D3D11_COMPARISON_NEVER: u32 = 1;
    pub const D3D11_COMPARISON_NOT_EQUAL: u32 = 6;
    pub const D3D11_COMPARISON_ALWAYS: u32 = 8;

    pub const D3D11_DEPTH_WRITE_MASK_ZERO: u32 = 0;
    pub const D3D11_STENCIL_OP_KEEP: u32 = 1;
    pub const D3D11_STENCIL_OP_ZERO: u32 = 2;
    pub const D3D11_STENCIL_OP_INVERT: u32 = 6;
    pub const D3D11_STENCIL_OP_INCR: u32 = 7;
    pub const D3D11_STENCIL_OP_DECR: u32 = 8;
    pub const D3D11_CLEAR_STENCIL: u32 = 0x2;
    pub const D3D11_STANDARD_MULTISAMPLE_PATTERN: u32 = 0xFFFF_FFFF;
    pub const D3D11_REQ_TEXTURE2D_U_OR_V_DIMENSION: u32 = 16384;
}

/// Win32 window message, style, and system command constants.
pub mod wm {
    pub const WM_CREATE: u32 = 0x0001;
    pub const WM_DESTROY: u32 = 0x0002;
    pub const WM_MOVE: u32 = 0x0003;
    pub const WM_SIZE: u32 = 0x0005;
    pub const WM_ACTIVATE: u32 = 0x0006;
    pub const WM_SETFOCUS: u32 = 0x0007;
    pub const WM_KILLFOCUS: u32 = 0x0008;
    pub const WM_PAINT: u32 = 0x000F;
    pub const WM_CLOSE: u32 = 0x0010;
    pub const WM_QUIT: u32 = 0x0012;
    pub const WM_ERASEBKGND: u32 = 0x0014;
    pub const WM_SYSCOLORCHANGE: u32 = 0x0015;
    pub const WM_SETTINGCHANGE: u32 = 0x001A;
    pub const WM_CANCELMODE: u32 = 0x001F;
    pub const WM_SETCURSOR: u32 = 0x0020;
    pub const WM_MOUSEACTIVATE: u32 = 0x0021;
    pub const WM_GETMINMAXINFO: u32 = 0x0024;
    pub const WM_GETOBJECT: u32 = 0x003D;
    pub const WM_NCCREATE: u32 = 0x0081;
    pub const WM_NCDESTROY: u32 = 0x0082;
    pub const WM_NCCALCSIZE: u32 = 0x0083;
    pub const WM_NCHITTEST: u32 = 0x0084;
    pub const WM_NCMOUSEMOVE: u32 = 0x00A0;
    pub const WM_NCLBUTTONDOWN: u32 = 0x00A1;
    pub const WM_NCLBUTTONUP: u32 = 0x00A2;
    pub const WM_NCLBUTTONDBLCLK: u32 = 0x00A3;
    pub const WM_KEYDOWN: u32 = 0x0100;
    pub const WM_KEYUP: u32 = 0x0101;
    pub const WM_CHAR: u32 = 0x0102;
    pub const WM_SYSKEYDOWN: u32 = 0x0104;
    pub const WM_SYSKEYUP: u32 = 0x0105;
    pub const WM_IME_STARTCOMPOSITION: u32 = 0x010D;
    pub const WM_IME_ENDCOMPOSITION: u32 = 0x010E;
    pub const WM_IME_COMPOSITION: u32 = 0x010F;
    pub const WM_SYSCOMMAND: u32 = 0x0112;
    pub const WM_TIMER: u32 = 0x0113;
    pub const WM_MOUSEMOVE: u32 = 0x0200;
    pub const WM_LBUTTONDOWN: u32 = 0x0201;
    pub const WM_LBUTTONUP: u32 = 0x0202;
    pub const WM_RBUTTONDOWN: u32 = 0x0204;
    pub const WM_RBUTTONUP: u32 = 0x0205;
    pub const WM_MBUTTONDOWN: u32 = 0x0207;
    pub const WM_MBUTTONUP: u32 = 0x0208;
    pub const WM_MOUSEWHEEL: u32 = 0x020A;
    pub const WM_MOUSEHWHEEL: u32 = 0x020E;
    pub const WM_ENTERSIZEMOVE: u32 = 0x0231;
    pub const WM_EXITSIZEMOVE: u32 = 0x0232;
    pub const WM_POINTERUPDATE: u32 = 0x0245;
    pub const WM_POINTERDOWN: u32 = 0x0246;
    pub const WM_POINTERUP: u32 = 0x0247;
    pub const WM_POINTERLEAVE: u32 = 0x024A;
    pub const WM_POINTERCAPTURECHANGED: u32 = 0x024C;
    pub const WM_IME_SETCONTEXT: u32 = 0x0281;
    pub const WM_NCMOUSELEAVE: u32 = 0x02A2;
    pub const WM_MOUSELEAVE: u32 = 0x02A3;
    pub const WM_DPICHANGED: u32 = 0x02E0;
    pub const WM_THEMECHANGED: u32 = 0x031A;
    pub const WM_DWMCOLORIZATIONCOLORCHANGED: u32 = 0x0320;
    pub const WM_APP: u32 = 0x8000;

    // Custom platform messages posted to the hidden message-only wake window
    pub const WM_APP_WAKE: u32 = WM_APP + 1;
    pub const WM_APP_FRAME_TICK: u32 = WM_APP + 2;
    pub const WM_APP_QUIT: u32 = WM_APP + 3;

    // WM_SIZE wParam values
    pub const SIZE_RESTORED: usize = 0;
    pub const SIZE_MINIMIZED: usize = 1;
    pub const SIZE_MAXIMIZED: usize = 2;

    // WM_SYSCOMMAND wParam values
    pub const SC_SIZE: usize = 0xF000;
    pub const SC_MOVE: usize = 0xF010;
    pub const SC_MINIMIZE: usize = 0xF020;
    pub const SC_MAXIMIZE: usize = 0xF030;
    pub const SC_CLOSE: usize = 0xF060;
    pub const SC_RESTORE: usize = 0xF120;

    // Window styles
    pub const WS_OVERLAPPED: u32 = 0x0000_0000;
    pub const WS_POPUP: u32 = 0x8000_0000;
    pub const WS_CLIPSIBLINGS: u32 = 0x0400_0000;
    pub const WS_CLIPCHILDREN: u32 = 0x0200_0000;
    pub const WS_CAPTION: u32 = 0x00C0_0000;
    pub const WS_SYSMENU: u32 = 0x0008_0000;
    pub const WS_THICKFRAME: u32 = 0x0004_0000;
    pub const WS_MINIMIZEBOX: u32 = 0x0002_0000;
    pub const WS_MAXIMIZEBOX: u32 = 0x0001_0000;
    pub const WS_OVERLAPPEDWINDOW: u32 =
        WS_OVERLAPPED | WS_CAPTION | WS_SYSMENU | WS_THICKFRAME | WS_MINIMIZEBOX | WS_MAXIMIZEBOX;

    pub const WS_EX_TOPMOST: u32 = 0x0000_0008;
    pub const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
    pub const WS_EX_NOACTIVATE: u32 = 0x0800_0000;
    pub const WS_EX_NOREDIRECTIONBITMAP: u32 = 0x0020_0000;

    // IMM32 composition string flags
    pub const GCS_COMPSTR: u32 = 0x0008;
    pub const GCS_COMPATTR: u32 = 0x0010;
    pub const GCS_CURSORPOS: u32 = 0x0080;
    pub const GCS_RESULTSTR: u32 = 0x0800;
    pub const CFS_POINT: u32 = 0x0002;
    pub const CFS_CANDIDATEPOS: u32 = 0x0040;
    pub const CFS_EXCLUDE: u32 = 0x0080;
    pub const IACE_DEFAULT: u32 = 0x0010;
    pub const ISC_SHOWUICOMPOSITIONWINDOW: usize = 0x8000_0000;

    // UIA / WM_GETOBJECT root object ID
    pub const UIA_ROOT_OBJECT_ID: isize = -25;
}

/// Payload union of Win32 OLE Automation `VARIANT` (`oaidl.h`), matching the two-pointer /
/// 64-bit alignment layout (`16` bytes on 64-bit targets, `8` bytes on 32-bit targets).
#[repr(C)]
#[derive(Clone, Copy)]
pub union Win32VariantPayload {
    pub pointers: [*mut c_void; 2],
    pub int64: i64,
}

/// Win32 OLE Automation `VARIANT` ABI struct (`oaidl.h`: `24` bytes on 64-bit, `16` bytes on 32-bit).
#[repr(C)]
#[derive(Clone, Copy)]
pub struct Win32Variant {
    pub vt: u16,
    pub reserved1: u16,
    pub reserved2: u16,
    pub reserved3: u16,
    pub payload: Win32VariantPayload,
}

impl Win32Variant {
    /// Returns a zero-initialized `VT_EMPTY` (`vt = 0`) variant.
    #[inline]
    pub const fn empty() -> Self {
        Self {
            vt: 0,
            reserved1: 0,
            reserved2: 0,
            reserved3: 0,
            payload: Win32VariantPayload {
                pointers: [core::ptr::null_mut(); 2],
            },
        }
    }
}

#[cfg(target_pointer_width = "64")]
const _: () = {
    assert!(core::mem::size_of::<Win32Variant>() == 24);
    assert!(core::mem::align_of::<Win32Variant>() == 8);
};

#[cfg(target_pointer_width = "32")]
const _: () = {
    assert!(core::mem::size_of::<Win32Variant>() == 16);
    assert!(core::mem::align_of::<Win32Variant>() == 8);
};
