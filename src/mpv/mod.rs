//! Safe wrapper around a libmpv player handle.

mod ffi;
pub mod render;

use std::ffi::{CStr, CString, c_char, c_int, c_void};
use std::ptr::{self, NonNull};
use std::sync::{Arc, Mutex};

use anyhow::{Result, anyhow, bail};

use ffi::Api;

/// Typed value of an observed property.
#[derive(Debug, Clone, PartialEq)]
pub enum PropertyValue {
    /// The property is unavailable (e.g. `duration` with nothing loaded).
    None,
    Flag(bool),
    Int(i64),
    Double(f64),
    String(String),
}

#[derive(Debug, Clone, Copy)]
pub enum Format {
    /// Only report that the property changed; read it explicitly.
    None,
    Flag,
    Int,
    Double,
    String,
}

impl Format {
    fn raw(self) -> c_int {
        match self {
            Format::None => ffi::FORMAT_NONE,
            Format::Flag => ffi::FORMAT_FLAG,
            Format::Int => ffi::FORMAT_INT64,
            Format::Double => ffi::FORMAT_DOUBLE,
            Format::String => ffi::FORMAT_STRING,
        }
    }
}

#[derive(Debug, Clone)]
pub enum Event {
    Shutdown,
    StartFile,
    FileLoaded,
    EndFile { error: Option<String> },
    VideoReconfig,
    PropertyChange { id: u64, value: PropertyValue },
    Log { level: String, prefix: String, text: String },
}

type Callback = Box<dyn Fn() + Send + Sync>;

pub struct Mpv {
    api: Arc<Api>,
    handle: NonNull<ffi::Handle>,
    // Boxed twice so the pointer handed to mpv stays stable.
    wakeup: Mutex<Option<Box<Callback>>>,
}

// SAFETY: the libmpv client API is documented as fully thread-safe; only the
// render API has extra threading rules, which `render::SwRenderer` enforces.
unsafe impl Send for Mpv {}
unsafe impl Sync for Mpv {}

fn cstring(value: &str) -> Result<CString> {
    CString::new(value).map_err(|_| anyhow!("string contains a NUL byte: {value:?}"))
}

/// Copies a C string owned by mpv into a Rust `String`.
///
/// # Safety
/// `ptr` must be null or point to a valid NUL-terminated string.
unsafe fn read_cstr(ptr: *const c_char) -> String {
    if ptr.is_null() {
        String::new()
    } else {
        // SAFETY: guaranteed by the caller.
        unsafe { CStr::from_ptr(ptr) }.to_string_lossy().into_owned()
    }
}

impl Mpv {
    /// Creates an uninitialised handle, applies `options` (which must include
    /// anything that has to be set before `mpv_initialize`, such as `vo`), and
    /// initialises it.
    pub fn new(options: &[(&str, &str)]) -> Result<Self> {
        let api = Arc::new(Api::load()?);
        // SAFETY: plain constructor call.
        let handle =
            NonNull::new(unsafe { (api.create)() }).ok_or_else(|| anyhow!("mpv_create failed"))?;
        let mpv = Self { api, handle, wakeup: Mutex::new(None) };
        for (name, value) in options {
            let (c_name, c_value) = (cstring(name)?, cstring(value)?);
            // SAFETY: handle is valid and not yet initialised; strings outlive the call.
            let err = unsafe {
                (mpv.api.set_option_string)(mpv.handle.as_ptr(), c_name.as_ptr(), c_value.as_ptr())
            };
            mpv.check(err).map_err(|e| anyhow!("setting mpv option {name}={value}: {e}"))?;
        }
        // SAFETY: handle is valid.
        let err = unsafe { (mpv.api.initialize)(mpv.handle.as_ptr()) };
        mpv.check(err).map_err(|e| anyhow!("mpv_initialize: {e}"))?;
        Ok(mpv)
    }

    fn check(&self, err: c_int) -> Result<()> {
        if err >= 0 {
            return Ok(());
        }
        // SAFETY: mpv_error_string returns a static string for any code.
        bail!("{}", unsafe { read_cstr((self.api.error_string)(err)) })
    }

    pub(crate) fn api(&self) -> &Arc<Api> {
        &self.api
    }

    pub(crate) fn raw(&self) -> *mut ffi::Handle {
        self.handle.as_ptr()
    }

    fn with_args<T>(args: &[&str], f: impl FnOnce(*mut *const c_char) -> T) -> Result<T> {
        let owned = args.iter().map(|a| cstring(a)).collect::<Result<Vec<_>>>()?;
        let mut ptrs: Vec<*const c_char> = owned.iter().map(|s| s.as_ptr()).collect();
        ptrs.push(ptr::null());
        Ok(f(ptrs.as_mut_ptr()))
    }

    /// Runs a command synchronously, e.g. `["loadfile", path, "replace"]`.
    pub fn command(&self, args: &[&str]) -> Result<()> {
        // SAFETY: args is a NULL-terminated array of valid strings that outlives the call.
        let err = Self::with_args(args, |argv| unsafe { (self.api.command)(self.raw(), argv) })?;
        self.check(err).map_err(|e| anyhow!("mpv command {args:?}: {e}"))
    }

    /// Queues a command without waiting for it; errors arrive as events.
    pub fn command_async(&self, args: &[&str]) -> Result<()> {
        // SAFETY: as in `command`; mpv copies the arguments before returning.
        let err =
            Self::with_args(args, |argv| unsafe { (self.api.command_async)(self.raw(), 0, argv) })?;
        self.check(err)
    }

    pub fn set_property_string(&self, name: &str, value: &str) -> Result<()> {
        let (c_name, c_value) = (cstring(name)?, cstring(value)?);
        // SAFETY: valid handle and strings.
        let err = unsafe {
            (self.api.set_property_string)(self.raw(), c_name.as_ptr(), c_value.as_ptr())
        };
        self.check(err).map_err(|e| anyhow!("setting {name}={value}: {e}"))
    }

    pub fn set_property_double(&self, name: &str, mut value: f64) -> Result<()> {
        let c_name = cstring(name)?;
        // SAFETY: data points to a f64, matching FORMAT_DOUBLE.
        let err = unsafe {
            (self.api.set_property)(
                self.raw(),
                c_name.as_ptr(),
                ffi::FORMAT_DOUBLE,
                (&raw mut value).cast::<c_void>(),
            )
        };
        self.check(err).map_err(|e| anyhow!("setting {name}={value}: {e}"))
    }

    pub fn set_property_flag(&self, name: &str, value: bool) -> Result<()> {
        let c_name = cstring(name)?;
        let mut flag: c_int = value.into();
        // SAFETY: data points to an int, matching FORMAT_FLAG.
        let err = unsafe {
            (self.api.set_property)(
                self.raw(),
                c_name.as_ptr(),
                ffi::FORMAT_FLAG,
                (&raw mut flag).cast::<c_void>(),
            )
        };
        self.check(err).map_err(|e| anyhow!("setting {name}={value}: {e}"))
    }

    pub fn get_property_string(&self, name: &str) -> Option<String> {
        let c_name = cstring(name).ok()?;
        // SAFETY: valid handle; the result is freed with mpv_free below.
        let raw = unsafe { (self.api.get_property_string)(self.raw(), c_name.as_ptr()) };
        if raw.is_null() {
            return None;
        }
        // SAFETY: raw is a valid string allocated by mpv.
        let value = unsafe { read_cstr(raw) };
        // SAFETY: raw came from mpv and is freed exactly once.
        unsafe { (self.api.free)(raw.cast()) };
        Some(value)
    }

    pub fn get_property_int(&self, name: &str) -> Option<i64> {
        let c_name = cstring(name).ok()?;
        let mut value: i64 = 0;
        // SAFETY: data points to an i64, matching FORMAT_INT64.
        let err = unsafe {
            (self.api.get_property)(
                self.raw(),
                c_name.as_ptr(),
                ffi::FORMAT_INT64,
                (&raw mut value).cast::<c_void>(),
            )
        };
        (err >= 0).then_some(value)
    }

    pub fn get_property_double(&self, name: &str) -> Option<f64> {
        let c_name = cstring(name).ok()?;
        let mut value: f64 = 0.0;
        // SAFETY: data points to a f64, matching FORMAT_DOUBLE.
        let err = unsafe {
            (self.api.get_property)(
                self.raw(),
                c_name.as_ptr(),
                ffi::FORMAT_DOUBLE,
                (&raw mut value).cast::<c_void>(),
            )
        };
        (err >= 0).then_some(value)
    }

    pub fn get_property_flag(&self, name: &str) -> Option<bool> {
        let c_name = cstring(name).ok()?;
        let mut value: c_int = 0;
        // SAFETY: data points to an int, matching FORMAT_FLAG.
        let err = unsafe {
            (self.api.get_property)(
                self.raw(),
                c_name.as_ptr(),
                ffi::FORMAT_FLAG,
                (&raw mut value).cast::<c_void>(),
            )
        };
        (err >= 0).then_some(value != 0)
    }

    pub fn observe_property(&self, id: u64, name: &str, format: Format) -> Result<()> {
        let c_name = cstring(name)?;
        // SAFETY: valid handle and string.
        let err =
            unsafe { (self.api.observe_property)(self.raw(), id, c_name.as_ptr(), format.raw()) };
        self.check(err).map_err(|e| anyhow!("observing {name}: {e}"))
    }

    pub fn request_log_messages(&self, min_level: &str) -> Result<()> {
        let level = cstring(min_level)?;
        // SAFETY: valid handle and string.
        let err = unsafe { (self.api.request_log_messages)(self.raw(), level.as_ptr()) };
        self.check(err)
    }

    /// Registers a callback that mpv invokes (from any thread) when new events
    /// are available. It must not call back into mpv; it should only signal
    /// the thread that drains events with [`Mpv::next_event`].
    pub fn set_wakeup_callback(&self, callback: impl Fn() + Send + Sync + 'static) {
        let boxed: Box<Callback> = Box::new(Box::new(callback));
        let data = (&raw const *boxed).cast_mut().cast::<c_void>();
        // SAFETY: `data` stays valid until the callback is replaced or the handle
        // is destroyed, because the box is stored in `self.wakeup`.
        unsafe { (self.api.set_wakeup_callback)(self.raw(), Some(trampoline), data) };
        let previous = self.wakeup.lock().map(|mut slot| slot.replace(boxed));
        // The old callback is no longer referenced by mpv once replaced above.
        drop(previous);
    }

    /// Returns the next pending event without blocking, or `None` when the
    /// queue is empty.
    pub fn next_event(&self) -> Option<Event> {
        loop {
            // SAFETY: valid handle; the returned event lives until the next wait_event call.
            let event = unsafe { &*(self.api.wait_event)(self.raw(), 0.0) };
            let parsed = match event.event_id {
                ffi::EVENT_NONE => return None,
                ffi::EVENT_SHUTDOWN => Event::Shutdown,
                ffi::EVENT_START_FILE => Event::StartFile,
                ffi::EVENT_FILE_LOADED => Event::FileLoaded,
                ffi::EVENT_VIDEO_RECONFIG => Event::VideoReconfig,
                ffi::EVENT_END_FILE => {
                    // SAFETY: END_FILE events carry an mpv_event_end_file.
                    let end = unsafe { &*event.data.cast::<ffi::EventEndFile>() };
                    let error = (end.reason == ffi::END_FILE_REASON_ERROR).then(|| {
                        // SAFETY: mpv_error_string returns a static string.
                        unsafe { read_cstr((self.api.error_string)(end.error)) }
                    });
                    Event::EndFile { error }
                }
                ffi::EVENT_PROPERTY_CHANGE => {
                    // SAFETY: PROPERTY_CHANGE events carry an mpv_event_property.
                    let prop = unsafe { &*event.data.cast::<ffi::EventProperty>() };
                    // SAFETY: data matches the reported format.
                    let value = unsafe { read_property(prop) };
                    Event::PropertyChange { id: event.reply_userdata, value }
                }
                ffi::EVENT_LOG_MESSAGE => {
                    // SAFETY: LOG_MESSAGE events carry an mpv_event_log_message.
                    let log = unsafe { &*event.data.cast::<ffi::EventLogMessage>() };
                    // SAFETY: all three fields are valid strings.
                    unsafe {
                        Event::Log {
                            level: read_cstr(log.level),
                            prefix: read_cstr(log.prefix),
                            text: read_cstr(log.text).trim_end().to_owned(),
                        }
                    }
                }
                _ => continue,
            };
            return Some(parsed);
        }
    }
}

/// # Safety
/// `prop.data` must match `prop.format` as documented in mpv/client.h.
unsafe fn read_property(prop: &ffi::EventProperty) -> PropertyValue {
    if prop.data.is_null() {
        return PropertyValue::None;
    }
    // SAFETY: guaranteed by the caller for each format.
    unsafe {
        match prop.format {
            ffi::FORMAT_FLAG => PropertyValue::Flag(*prop.data.cast::<c_int>() != 0),
            ffi::FORMAT_INT64 => PropertyValue::Int(*prop.data.cast::<i64>()),
            ffi::FORMAT_DOUBLE => PropertyValue::Double(*prop.data.cast::<f64>()),
            ffi::FORMAT_STRING => {
                PropertyValue::String(read_cstr(*prop.data.cast::<*const c_char>()))
            }
            _ => PropertyValue::None,
        }
    }
}

unsafe extern "C" fn trampoline(data: *mut c_void) {
    // SAFETY: data was created from a `Box<Callback>` that outlives the registration.
    let callback = unsafe { &*data.cast_const().cast::<Callback>() };
    callback();
}

impl Drop for Mpv {
    fn drop(&mut self) {
        // SAFETY: valid handle. Clearing the callback first guarantees mpv no
        // longer touches the boxed closure, then the player is shut down.
        unsafe {
            (self.api.set_wakeup_callback)(self.raw(), None, ptr::null_mut());
            (self.api.terminate_destroy)(self.raw());
        }
    }
}
