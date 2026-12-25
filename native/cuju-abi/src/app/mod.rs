//! High-level `CleverApp` lifecycle, pre-allocated buffer reuse, trap recovery, and `.so` hot-reload.

mod backend;
mod clever_cmd;
pub(crate) mod compile;
mod error;
mod instance;
mod output;
pub(crate) mod so_cache;

use std::path::Path;

use cuju_platform::{InputEvent, RenderMode, encode_input_events_into};

#[cfg(feature = "static-app")]
use backend::AbiVtable;
use backend::{AbiBackend, DynamicBackend};
use instance::{AppInner, ClvBuffers, copy_clv_bytes_into, run_init_locked};

#[cfg(feature = "static-app")]
use crate::reset_unit_locked;
use crate::{CLEVER_RUNTIME_LOCK, current_gen_locked};

pub use backend::{OPTIONAL_DYNAMIC_ABI_SYMBOLS, REQUIRED_DYNAMIC_ABI_SYMBOLS};
#[doc(hidden)]
pub use clever_cmd::{absolutize_clever_env, clever_command, clever_command_in, clever_program};
pub use compile::{
    DynamicLibraryTargetConfig, compile_dynamic_library, dynamic_library_extension,
    dynamic_library_filename,
};
pub use error::AbiError;
pub use output::StepOutput;
#[doc(hidden)]
pub use so_cache::{
    create_new_private_directory, ensure_private_directory, validate_private_directory,
    validate_private_directory_for_uid,
};

/// Safe Rust wrapper around a Clever UI module supporting static linking and `.so` hot-reload.
pub struct CleverApp {
    inner: AppInner,
    input_scratch: Vec<u8>,
}

impl CleverApp {
    /// Creates a `CleverApp` backed by the statically linked Clever C object from `build.rs`.
    #[cfg(feature = "static-app")]
    pub fn new_static(
        width_pixels: u32,
        height_pixels: u32,
        scale: f32,
        dark_mode: bool,
    ) -> Result<Self, AbiError> {
        let mut guard = CLEVER_RUNTIME_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let vtable = AbiVtable::static_vtable();
        if unsafe { (vtable.clever_trap_status)() } != 0 {
            reset_unit_locked(&mut guard, vtable.clever_reset);
        }

        let mut buffers = ClvBuffers::alloc(&vtable);
        let buffers_generation = current_gen_locked(&guard, vtable.clever_reset);
        let last_good_state = match run_init_locked(
            &vtable,
            &mut guard,
            &mut buffers,
            width_pixels,
            height_pixels,
            scale,
            dark_mode,
        ) {
            Ok(state) => state,
            Err(error) => {
                if matches!(error, AbiError::Trap(_)) {
                    buffers.clear_without_drop();
                } else {
                    buffers.drop_with(&vtable);
                }
                return Err(error);
            }
        };

        Ok(Self::from_parts(
            AbiBackend::Static,
            buffers,
            buffers_generation,
            last_good_state,
        ))
    }

    /// Creates a `CleverApp` by dynamically loading a compiled Clever `.so` module.
    pub fn new_dynamic(
        shared_library_path: impl AsRef<Path>,
        width_pixels: u32,
        height_pixels: u32,
        scale: f32,
        dark_mode: bool,
    ) -> Result<Self, AbiError> {
        let mut guard = CLEVER_RUNTIME_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let dynamic_backend = DynamicBackend::load(shared_library_path.as_ref(), &mut guard)?;
        let vtable = dynamic_backend.vtable;
        let mut buffers = ClvBuffers::alloc(&vtable);
        let buffers_generation = current_gen_locked(&guard, vtable.clever_reset);
        let last_good_state = match run_init_locked(
            &vtable,
            &mut guard,
            &mut buffers,
            width_pixels,
            height_pixels,
            scale,
            dark_mode,
        ) {
            Ok(state) => state,
            Err(error) => {
                if matches!(error, AbiError::Trap(_)) {
                    buffers.clear_without_drop();
                } else {
                    buffers.drop_with(&vtable);
                }
                return Err(error);
            }
        };

        Ok(Self::from_parts(
            AbiBackend::Dynamic(dynamic_backend),
            buffers,
            buffers_generation,
            last_good_state,
        ))
    }

    fn from_parts(
        backend: AbiBackend,
        buffers: ClvBuffers,
        buffers_generation: u64,
        last_good_state: Vec<u8>,
    ) -> Self {
        Self {
            inner: AppInner {
                backend,
                buffers,
                buffers_generation,
                last_good_state,
                scene_scratch: Vec::new(),
                paint_sink_scratch: Vec::new(),
                platform_commands_scratch: Vec::new(),
                a11y_scratch: Vec::new(),
            },
            input_scratch: Vec::new(),
        }
    }

    /// Returns the most recent validated serialized application state snapshot.
    pub fn last_good_state(&self) -> &[u8] {
        &self.inner.last_good_state
    }

    /// Encodes `events` and advances one frame in `render_mode`, reusing internal buffers.
    pub fn step(
        &mut self,
        events: &[InputEvent],
        render_mode: RenderMode,
    ) -> Result<StepOutput<'_>, AbiError> {
        encode_input_events_into(events, &mut self.input_scratch);
        let mut guard = CLEVER_RUNTIME_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        self.inner
            .step_locked(&mut guard, &self.input_scratch, render_mode.as_u32())
    }

    /// Advances one frame from raw framed `input_bytes` and raw `render_mode` value.
    pub fn step_raw(
        &mut self,
        input_bytes: &[u8],
        render_mode: u32,
    ) -> Result<StepOutput<'_>, AbiError> {
        let mut guard = CLEVER_RUNTIME_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        self.inner.step_locked(&mut guard, input_bytes, render_mode)
    }

    /// Exports a serialized state snapshot via `cuju_save_state`.
    pub fn save_state(&mut self) -> Result<Vec<u8>, AbiError> {
        let mut guard = CLEVER_RUNTIME_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let vtable = self.inner.backend.vtable()?;
        self.inner.ensure_buffers_locked(&vtable, &guard);

        self.inner.save_state_locked(&vtable, &mut guard)
    }

    /// Loads a serialized state snapshot via `cuju_load_state`, updating `last_good_state` on success.
    pub fn load_state(&mut self, data: &[u8]) -> Result<(), AbiError> {
        let mut guard = CLEVER_RUNTIME_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        let vtable = self.inner.backend.vtable()?;
        self.inner.ensure_buffers_locked(&vtable, &guard);

        let mut app_return_code = 0u32;
        let status = unsafe {
            (vtable.cuju_load_state)(
                data.as_ptr(),
                data.len() as u64,
                &raw mut self.inner.buffers.state,
                &raw mut app_return_code,
            )
        };

        if status != 0 {
            self.inner.handle_trap_locked(&vtable, &mut guard);
            return Err(AbiError::Trap(status));
        }

        if app_return_code != 0 {
            return Err(AbiError::AppError {
                function: "cuju_load_state",
                code: app_return_code,
            });
        }

        copy_clv_bytes_into(
            &vtable,
            self.inner.buffers.state,
            &mut self.inner.last_good_state,
        );
        Ok(())
    }

    /// Hot-reloads a dynamic `CleverApp` to `new_shared_library_path` while preserving state via
    /// `save_state`/`load_state`.
    pub fn reload_dynamic(
        &mut self,
        new_shared_library_path: impl AsRef<Path>,
    ) -> Result<(), AbiError> {
        if self.inner.backend.is_static() {
            return Err(AbiError::NotDynamic);
        }

        let mut guard = CLEVER_RUNTIME_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());

        let saved_state = self.inner.snapshot_state_for_reload_locked(&mut guard)?;
        let new_backend = DynamicBackend::load(new_shared_library_path.as_ref(), &mut guard)?;
        self.inner.unload_backend_locked(&guard);
        self.inner
            .install_replacement_locked(new_backend, &saved_state, &mut guard)?;
        drop(guard);
        Ok(())
    }
}
