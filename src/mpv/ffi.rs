//! Minimal hand-written bindings to the parts of libmpv's client and render
//! APIs that Inari uses. The library is loaded at runtime so the app builds
//! without mpv import libraries and can report a friendly error when the
//! shared library is missing.

use std::ffi::{c_char, c_double, c_int, c_void};
use std::path::PathBuf;

use anyhow::{Context as _, Result, anyhow};
use libloading::Library;

pub type Handle = c_void;
pub type RenderContext = c_void;

pub const FORMAT_NONE: c_int = 0;
pub const FORMAT_STRING: c_int = 1;
pub const FORMAT_FLAG: c_int = 3;
pub const FORMAT_INT64: c_int = 4;
pub const FORMAT_DOUBLE: c_int = 5;

pub const EVENT_NONE: c_int = 0;
pub const EVENT_SHUTDOWN: c_int = 1;
pub const EVENT_LOG_MESSAGE: c_int = 2;
pub const EVENT_START_FILE: c_int = 6;
pub const EVENT_END_FILE: c_int = 7;
pub const EVENT_FILE_LOADED: c_int = 8;
pub const EVENT_VIDEO_RECONFIG: c_int = 17;
pub const EVENT_PROPERTY_CHANGE: c_int = 22;

pub const END_FILE_REASON_ERROR: c_int = 4;

pub const RENDER_PARAM_INVALID: c_int = 0;
pub const RENDER_PARAM_API_TYPE: c_int = 1;
pub const RENDER_PARAM_SW_SIZE: c_int = 17;
pub const RENDER_PARAM_SW_FORMAT: c_int = 18;
pub const RENDER_PARAM_SW_STRIDE: c_int = 19;
pub const RENDER_PARAM_SW_POINTER: c_int = 20;

pub const RENDER_UPDATE_FRAME: u64 = 1;

#[repr(C)]
pub struct Event {
    pub event_id: c_int,
    pub error: c_int,
    pub reply_userdata: u64,
    pub data: *mut c_void,
}

#[repr(C)]
pub struct EventProperty {
    pub name: *const c_char,
    pub format: c_int,
    pub data: *mut c_void,
}

#[repr(C)]
pub struct EventLogMessage {
    pub prefix: *const c_char,
    pub level: *const c_char,
    pub text: *const c_char,
    pub log_level: c_int,
}

#[repr(C)]
pub struct EventEndFile {
    pub reason: c_int,
    pub error: c_int,
}

#[repr(C)]
pub struct RenderParam {
    pub kind: c_int,
    pub data: *mut c_void,
}

pub type WakeupCallback = unsafe extern "C" fn(*mut c_void);

/// Function table resolved from the libmpv shared library.
pub struct Api {
    pub create: unsafe extern "C" fn() -> *mut Handle,
    pub initialize: unsafe extern "C" fn(*mut Handle) -> c_int,
    pub terminate_destroy: unsafe extern "C" fn(*mut Handle),
    pub error_string: unsafe extern "C" fn(c_int) -> *const c_char,
    pub free: unsafe extern "C" fn(*mut c_void),
    pub set_option_string: unsafe extern "C" fn(*mut Handle, *const c_char, *const c_char) -> c_int,
    pub command: unsafe extern "C" fn(*mut Handle, *mut *const c_char) -> c_int,
    pub command_async: unsafe extern "C" fn(*mut Handle, u64, *mut *const c_char) -> c_int,
    pub set_property: unsafe extern "C" fn(*mut Handle, *const c_char, c_int, *mut c_void) -> c_int,
    pub set_property_string:
        unsafe extern "C" fn(*mut Handle, *const c_char, *const c_char) -> c_int,
    pub get_property: unsafe extern "C" fn(*mut Handle, *const c_char, c_int, *mut c_void) -> c_int,
    pub get_property_string: unsafe extern "C" fn(*mut Handle, *const c_char) -> *mut c_char,
    pub observe_property: unsafe extern "C" fn(*mut Handle, u64, *const c_char, c_int) -> c_int,
    pub request_log_messages: unsafe extern "C" fn(*mut Handle, *const c_char) -> c_int,
    pub wait_event: unsafe extern "C" fn(*mut Handle, c_double) -> *mut Event,
    pub set_wakeup_callback: unsafe extern "C" fn(*mut Handle, Option<WakeupCallback>, *mut c_void),
    pub render_context_create:
        unsafe extern "C" fn(*mut *mut RenderContext, *mut Handle, *mut RenderParam) -> c_int,
    pub render_context_set_update_callback:
        unsafe extern "C" fn(*mut RenderContext, Option<WakeupCallback>, *mut c_void),
    pub render_context_update: unsafe extern "C" fn(*mut RenderContext) -> u64,
    pub render_context_render: unsafe extern "C" fn(*mut RenderContext, *mut RenderParam) -> c_int,
    pub render_context_free: unsafe extern "C" fn(*mut RenderContext),
    // Keeps the function pointers above valid; must be dropped last.
    _library: Library,
}

#[cfg(target_os = "windows")]
const LIBRARY_NAMES: &[&str] = &["libmpv-2.dll", "mpv-2.dll", "mpv-1.dll"];
#[cfg(target_os = "macos")]
const LIBRARY_NAMES: &[&str] = &["libmpv.2.dylib", "libmpv.dylib"];
#[cfg(not(any(target_os = "windows", target_os = "macos")))]
const LIBRARY_NAMES: &[&str] = &["libmpv.so.2", "libmpv.so"];

/// Places to look for libmpv besides the system search path: next to the
/// executable first (how a shipped build bundles it), then common
/// package-manager locations on macOS.
fn candidate_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Some(dir) = std::env::current_exe().ok().and_then(|exe| exe.parent().map(PathBuf::from))
    {
        for name in LIBRARY_NAMES {
            paths.push(dir.join(name));
            if cfg!(target_os = "macos") {
                paths.push(dir.join("../Frameworks").join(name));
            }
        }
    }
    if cfg!(target_os = "macos") {
        for prefix in ["/opt/homebrew/lib", "/usr/local/lib", "/opt/local/lib"] {
            for name in LIBRARY_NAMES {
                paths.push(PathBuf::from(prefix).join(name));
            }
        }
    }
    paths.extend(LIBRARY_NAMES.iter().map(PathBuf::from));
    paths
}

fn open_library() -> Result<Library> {
    let mut last_error = None;
    for path in candidate_paths() {
        // SAFETY: loading libmpv runs only its own initialisers.
        match unsafe { Library::new(&path) } {
            Ok(library) => return Ok(library),
            Err(err) => last_error = Some(err),
        }
    }
    Err(anyhow!(
        "could not load libmpv (tried {}): {}",
        LIBRARY_NAMES.join(", "),
        last_error.map_or_else(|| "no candidates".to_owned(), |e| e.to_string())
    ))
}

macro_rules! sym {
    ($lib:expr, $name:literal) => {{
        // SAFETY: the field type matches the C prototype in mpv/client.h or mpv/render.h.
        let symbol = unsafe { $lib.get(concat!($name, "\0").as_bytes()) }
            .with_context(|| format!("libmpv is missing symbol {}", $name))?;
        *symbol
    }};
}

impl Api {
    pub fn load() -> Result<Self> {
        let lib = open_library()?;
        Ok(Self {
            create: sym!(lib, "mpv_create"),
            initialize: sym!(lib, "mpv_initialize"),
            terminate_destroy: sym!(lib, "mpv_terminate_destroy"),
            error_string: sym!(lib, "mpv_error_string"),
            free: sym!(lib, "mpv_free"),
            set_option_string: sym!(lib, "mpv_set_option_string"),
            command: sym!(lib, "mpv_command"),
            command_async: sym!(lib, "mpv_command_async"),
            set_property: sym!(lib, "mpv_set_property"),
            set_property_string: sym!(lib, "mpv_set_property_string"),
            get_property: sym!(lib, "mpv_get_property"),
            get_property_string: sym!(lib, "mpv_get_property_string"),
            observe_property: sym!(lib, "mpv_observe_property"),
            request_log_messages: sym!(lib, "mpv_request_log_messages"),
            wait_event: sym!(lib, "mpv_wait_event"),
            set_wakeup_callback: sym!(lib, "mpv_set_wakeup_callback"),
            render_context_create: sym!(lib, "mpv_render_context_create"),
            render_context_set_update_callback: sym!(lib, "mpv_render_context_set_update_callback"),
            render_context_update: sym!(lib, "mpv_render_context_update"),
            render_context_render: sym!(lib, "mpv_render_context_render"),
            render_context_free: sym!(lib, "mpv_render_context_free"),
            _library: lib,
        })
    }
}
