//! Lock-held instance state: reusable Clever buffers, stepping, trap recovery, and teardown.

use std::ptr;

use super::backend::{AbiBackend, AbiVtable, DynamicBackend};
use super::error::AbiError;
use super::output::{StepOutput, frame_header_from_ffi, zeroed_ffi_header};
use crate::{CLEVER_RUNTIME_LOCK, RuntimeGenerations, current_gen_locked, ffi, reset_unit_locked};

pub(super) struct ClvBuffers {
    pub(super) state: *mut ffi::ClvBlock,
    pub(super) scene: *mut ffi::ClvBlock,
    paint_sink: *mut ffi::ClvBlock,
    platform_commands: *mut ffi::ClvBlock,
    a11y: *mut ffi::ClvBlock,
}

// Handles are owned exclusively by `CleverApp` and accessed under `CLEVER_RUNTIME_LOCK`.
unsafe impl Send for ClvBuffers {}

impl ClvBuffers {
    pub(super) fn all_non_null(&self) -> bool {
        !self.state.is_null()
            && !self.scene.is_null()
            && !self.paint_sink.is_null()
            && !self.platform_commands.is_null()
            && !self.a11y.is_null()
    }

    pub(super) fn clear_without_drop(&mut self) {
        self.state = ptr::null_mut();
        self.scene = ptr::null_mut();
        self.paint_sink = ptr::null_mut();
        self.platform_commands = ptr::null_mut();
        self.a11y = ptr::null_mut();
    }

    pub(super) fn alloc(vtable: &AbiVtable) -> Self {
        unsafe {
            Self {
                state: (vtable.clever_bytes_new)(0),
                scene: (vtable.clever_bytes_new)(0),
                paint_sink: (vtable.clever_bytes_new)(0),
                platform_commands: (vtable.clever_bytes_new)(0),
                a11y: (vtable.clever_bytes_new)(0),
            }
        }
    }

    pub(super) fn drop_with(&mut self, vtable: &AbiVtable) {
        let slots = [
            &mut self.state,
            &mut self.scene,
            &mut self.paint_sink,
            &mut self.platform_commands,
            &mut self.a11y,
        ];
        for slot in slots {
            if !slot.is_null() {
                unsafe { (vtable.clever_drop)(*slot) };
                *slot = ptr::null_mut();
            }
        }
    }
}

pub(super) struct AppInner {
    pub(super) backend: AbiBackend,
    pub(super) buffers: ClvBuffers,
    pub(super) buffers_generation: u64,
    pub(super) last_good_state: Vec<u8>,
    pub(super) scene_scratch: Vec<u8>,
    pub(super) paint_sink_scratch: Vec<u8>,
    pub(super) platform_commands_scratch: Vec<u8>,
    pub(super) a11y_scratch: Vec<u8>,
}

impl AppInner {
    pub(super) fn step_locked(
        &mut self,
        generations: &mut RuntimeGenerations,
        input_bytes: &[u8],
        render_mode: u32,
    ) -> Result<StepOutput<'_>, AbiError> {
        let vtable = self.backend.vtable()?;
        self.ensure_buffers_locked(&vtable, generations);

        let mut ffi_header = zeroed_ffi_header();
        let mut app_return_code = 0u32;
        let status = unsafe {
            (vtable.cuju_step)(
                self.last_good_state.as_ptr(),
                self.last_good_state.len() as u64,
                input_bytes.as_ptr(),
                input_bytes.len() as u64,
                render_mode,
                &raw mut ffi_header,
                &raw mut self.buffers.state,
                &raw mut self.buffers.scene,
                &raw mut self.buffers.paint_sink,
                &raw mut self.buffers.platform_commands,
                &raw mut self.buffers.a11y,
                &raw mut app_return_code,
            )
        };

        if status != 0 {
            self.handle_trap_locked(&vtable, generations);
            return Err(AbiError::Trap(status));
        }

        if app_return_code != 0 {
            return Err(AbiError::AppError {
                function: "cuju_step",
                code: app_return_code,
            });
        }

        copy_clv_bytes_into(&vtable, self.buffers.state, &mut self.last_good_state);
        copy_clv_bytes_into(&vtable, self.buffers.scene, &mut self.scene_scratch);
        copy_clv_bytes_into(
            &vtable,
            self.buffers.paint_sink,
            &mut self.paint_sink_scratch,
        );
        copy_clv_bytes_into(
            &vtable,
            self.buffers.platform_commands,
            &mut self.platform_commands_scratch,
        );
        copy_clv_bytes_into(&vtable, self.buffers.a11y, &mut self.a11y_scratch);

        Ok(StepOutput {
            header: frame_header_from_ffi(ffi_header),
            scene_bytes: &self.scene_scratch,
            paint_sink_bytes: &self.paint_sink_scratch,
            platform_commands_bytes: &self.platform_commands_scratch,
            a11y_bytes: &self.a11y_scratch,
        })
    }

    pub(super) fn ensure_buffers_locked(
        &mut self,
        vtable: &AbiVtable,
        generations: &RuntimeGenerations,
    ) {
        let current_generation = current_gen_locked(generations, vtable.clever_reset);
        if self.buffers_generation != current_generation {
            self.buffers.clear_without_drop();
            self.buffers_generation = current_generation;
        }
        if !self.buffers.all_non_null() {
            self.buffers.drop_with(vtable);
            self.buffers = ClvBuffers::alloc(vtable);
            self.buffers_generation = current_generation;
        }
    }

    pub(super) fn handle_trap_locked(
        &mut self,
        vtable: &AbiVtable,
        generations: &mut RuntimeGenerations,
    ) {
        self.buffers_generation = reset_unit_locked(generations, vtable.clever_reset);
        // `clv_reset()` invokes `clv_heap_reset()`, freeing every live ClvBlock in that unit.
        self.buffers.clear_without_drop();
    }

    /// Calls `cuju_save_state` and copies the snapshot out; `buffers` must be live for `vtable`.
    pub(super) fn save_state_locked(
        &mut self,
        vtable: &AbiVtable,
        generations: &mut RuntimeGenerations,
    ) -> Result<Vec<u8>, AbiError> {
        let mut app_return_code = 0u32;
        // Pass `last_good_state` as `stateIn` and `buffers.scene` as scratch `out` so pointers never alias.
        let status = unsafe {
            (vtable.cuju_save_state)(
                self.last_good_state.as_ptr(),
                self.last_good_state.len() as u64,
                &raw mut self.buffers.scene,
                &raw mut app_return_code,
            )
        };

        if status != 0 {
            self.handle_trap_locked(vtable, generations);
            return Err(AbiError::Trap(status));
        }

        if app_return_code != 0 {
            return Err(AbiError::AppError {
                function: "cuju_save_state",
                code: app_return_code,
            });
        }

        let mut output = Vec::new();
        copy_clv_bytes_into(vtable, self.buffers.scene, &mut output);
        Ok(output)
    }

    /// Snapshots state from the currently loaded dynamic library (if still loaded and its buffers
    /// were not already reclaimed by a shared-DSO `clv_reset()`), or falls back to `last_good_state`.
    pub(super) fn snapshot_state_for_reload_locked(
        &mut self,
        generations: &mut RuntimeGenerations,
    ) -> Result<Vec<u8>, AbiError> {
        let vtable = match &self.backend {
            #[cfg(feature = "static-app")]
            AbiBackend::Static => return Err(AbiError::NotDynamic),
            AbiBackend::Dynamic(old) => old.vtable,
            AbiBackend::Unloaded => return Ok(self.last_good_state.clone()),
        };
        let current_generation = current_gen_locked(generations, vtable.clever_reset);
        if self.buffers_generation != current_generation {
            self.buffers.clear_without_drop();
            self.buffers_generation = current_generation;
            Ok(self.last_good_state.clone())
        } else if self.buffers.all_non_null() {
            self.save_state_locked(&vtable, generations)
        } else {
            Ok(self.last_good_state.clone())
        }
    }

    /// Drops all still-live old `ClvBlock`s using the old backend's `clv_drop`, then unloads the
    /// old `.so`. Called strictly after the replacement `DynamicBackend` has been `dlopen`ed and
    /// ABI-validated so a broken/missing-symbol `.so` leaves the old backend running untouched.
    pub(super) fn unload_backend_locked(&mut self, generations: &RuntimeGenerations) {
        if let AbiBackend::Dynamic(old) = &self.backend {
            let current_generation = current_gen_locked(generations, old.vtable.clever_reset);
            if self.buffers_generation == current_generation {
                self.buffers.drop_with(&old.vtable);
            } else {
                self.buffers.clear_without_drop();
            }
        } else {
            self.buffers.clear_without_drop();
        }
        self.backend = AbiBackend::Unloaded;
    }

    /// Allocates fresh buffers on the already-validated replacement `DynamicBackend`, installs it,
    /// and restores `saved_state`.
    ///
    /// Once the library itself loads and passes ABI validation, it stays installed even if
    /// restoring the state fails.
    pub(super) fn install_replacement_locked(
        &mut self,
        new_backend: DynamicBackend,
        saved_state: &[u8],
        generations: &mut RuntimeGenerations,
    ) -> Result<(), AbiError> {
        let new_vtable = new_backend.vtable;
        let mut new_buffers = ClvBuffers::alloc(&new_vtable);
        let new_buffers_generation = current_gen_locked(generations, new_vtable.clever_reset);

        let mut app_return_code = 0u32;
        let status = unsafe {
            (new_vtable.cuju_load_state)(
                saved_state.as_ptr(),
                saved_state.len() as u64,
                &raw mut new_buffers.state,
                &raw mut app_return_code,
            )
        };
        if status != 0 {
            let reset_generation = reset_unit_locked(generations, new_vtable.clever_reset);
            new_buffers.clear_without_drop();
            self.buffers = new_buffers;
            self.buffers_generation = reset_generation;
            self.backend = AbiBackend::Dynamic(new_backend);
            return Err(AbiError::Trap(status));
        }
        if app_return_code != 0 {
            new_buffers.drop_with(&new_vtable);
            self.buffers = new_buffers;
            self.buffers_generation = new_buffers_generation;
            self.backend = AbiBackend::Dynamic(new_backend);
            return Err(AbiError::AppError {
                function: "cuju_load_state",
                code: app_return_code,
            });
        }

        copy_clv_bytes_into(&new_vtable, new_buffers.state, &mut self.last_good_state);
        self.buffers = new_buffers;
        self.buffers_generation = new_buffers_generation;
        self.backend = AbiBackend::Dynamic(new_backend);
        Ok(())
    }
}

impl Drop for AppInner {
    fn drop(&mut self) {
        let guard = CLEVER_RUNTIME_LOCK
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        if let Ok(vtable) = self.backend.vtable() {
            if self.buffers_generation == current_gen_locked(&guard, vtable.clever_reset) {
                self.buffers.drop_with(&vtable);
            } else {
                self.buffers.clear_without_drop();
            }
        } else {
            self.buffers.clear_without_drop();
        }
        drop(guard);
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn run_init_locked(
    vtable: &AbiVtable,
    generations: &mut RuntimeGenerations,
    buffers: &mut ClvBuffers,
    width_pixels: u32,
    height_pixels: u32,
    scale: f32,
    dark_mode: bool,
) -> Result<Vec<u8>, AbiError> {
    let mut app_return_code = 0u32;
    let status = unsafe {
        (vtable.cuju_init)(
            width_pixels,
            height_pixels,
            scale.to_bits(),
            u32::from(dark_mode),
            &raw mut buffers.state,
            &raw mut app_return_code,
        )
    };
    if status != 0 {
        reset_unit_locked(generations, vtable.clever_reset);
        return Err(AbiError::Trap(status));
    }
    if app_return_code != 0 {
        return Err(AbiError::AppError {
            function: "cuju_init",
            code: app_return_code,
        });
    }

    let mut output = Vec::new();
    copy_clv_bytes_into(vtable, buffers.state, &mut output);
    Ok(output)
}

pub(super) fn copy_clv_bytes_into(
    vtable: &AbiVtable,
    block: *mut ffi::ClvBlock,
    output: &mut Vec<u8>,
) {
    output.clear();
    if block.is_null() {
        return;
    }
    let length = unsafe { (vtable.clever_bytes_length)(block) };
    if length == 0 {
        return;
    }
    let data = unsafe { (vtable.clever_bytes_data)(block) };
    assert!(
        !data.is_null(),
        "non-empty ClvBlock returned null data pointer"
    );
    let slice = unsafe {
        std::slice::from_raw_parts(
            data,
            usize::try_from(length).expect("ClvBlock length exceeds usize"),
        )
    };
    output.extend_from_slice(slice);
}
