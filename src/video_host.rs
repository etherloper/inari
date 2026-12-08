//! A native child window that mpv draws the video into, on Windows.
//!
//! GPUI composites its scene above child windows (DirectComposition), so
//! with a transparent window background the controls float over mpv's own
//! GPU output. That keeps decoded frames on the GPU instead of copying each
//! one through the software renderer into a texture and redrawing the UI.
//! The host is disabled, so Windows sends the mouse to the GPUI window.

use anyhow::{Context as _, Result, bail};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DestroyWindow, HWND_BOTTOM, SWP_NOACTIVATE, SetWindowPos, WS_CHILD,
    WS_CLIPSIBLINGS, WS_DISABLED, WS_VISIBLE,
};

pub struct VideoHost {
    hwnd: HWND,
    size: (i32, i32),
}

impl VideoHost {
    pub fn new(parent: &impl HasWindowHandle) -> Result<Self> {
        let RawWindowHandle::Win32(handle) = parent
            .window_handle()
            .map_err(|e| anyhow::anyhow!("no native window handle: {e}"))?
            .as_raw()
        else {
            bail!("the video host needs a Win32 window");
        };
        let class: Vec<u16> = "STATIC\0".encode_utf16().collect();
        // SAFETY: the parent is GPUI's live window and "STATIC" is a system
        // window class; the strings outlive the call.
        let hwnd = unsafe {
            CreateWindowExW(
                0,
                class.as_ptr(),
                std::ptr::null(),
                WS_CHILD | WS_VISIBLE | WS_DISABLED | WS_CLIPSIBLINGS,
                0,
                0,
                1,
                1,
                handle.hwnd.get() as HWND,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null(),
            )
        };
        if hwnd.is_null() {
            return Err(std::io::Error::last_os_error()).context("creating the video window");
        }
        Ok(Self { hwnd, size: (0, 0) })
    }

    /// The handle to pass as mpv's `wid` option.
    pub fn wid(&self) -> i64 {
        self.hwnd as i64
    }

    /// Covers the window's client area, given in physical pixels.
    pub fn resize(&mut self, width: i32, height: i32) {
        if self.size == (width, height) {
            return;
        }
        self.size = (width, height);
        // SAFETY: hwnd is a live child window owned by this struct.
        unsafe {
            SetWindowPos(self.hwnd, HWND_BOTTOM, 0, 0, width, height, SWP_NOACTIVATE);
        }
    }
}

impl Drop for VideoHost {
    fn drop(&mut self) {
        // SAFETY: hwnd was created by this struct and is destroyed only here.
        unsafe {
            DestroyWindow(self.hwnd);
        }
    }
}
