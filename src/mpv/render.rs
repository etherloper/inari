//! mpv's software renderer (`MPV_RENDER_API_TYPE_SW`): mpv scales and
//! converts each video frame, with subtitles composited, into a CPU buffer.

use std::ffi::{CStr, c_int, c_void};
use std::marker::PhantomData;
use std::ptr::{self, NonNull};
use std::sync::Arc;

use anyhow::{Result, anyhow, bail};

use super::Mpv;
use super::ffi::{self, RenderParam};

type Callback = Box<dyn Fn() + Send + Sync>;

/// Owns an mpv render context. libmpv forbids calling the render API from
/// several threads at once, so this type is deliberately `!Send` and `!Sync`:
/// create it on the thread that renders.
pub struct SwRenderer {
    mpv: Arc<Mpv>,
    ctx: NonNull<ffi::RenderContext>,
    update_callback: Option<Box<Callback>>,
    _not_send: PhantomData<*const ()>,
}

impl SwRenderer {
    pub fn new(mpv: Arc<Mpv>) -> Result<Self> {
        let mut api_type = *b"sw\0";
        let mut params = [
            RenderParam { kind: ffi::RENDER_PARAM_API_TYPE, data: api_type.as_mut_ptr().cast() },
            RenderParam { kind: ffi::RENDER_PARAM_INVALID, data: ptr::null_mut() },
        ];
        let mut ctx = ptr::null_mut();
        // SAFETY: params is a valid, INVALID-terminated array; mpv copies what it needs.
        let err = unsafe {
            (mpv.api().render_context_create)(&raw mut ctx, mpv.raw(), params.as_mut_ptr())
        };
        if err < 0 {
            bail!("mpv_render_context_create failed ({err}); is the vo option set to libmpv?");
        }
        let ctx = NonNull::new(ctx).ok_or_else(|| anyhow!("mpv returned a null render context"))?;
        Ok(Self { mpv, ctx, update_callback: None, _not_send: PhantomData })
    }

    /// Called by mpv (from its own threads) whenever a new frame should be
    /// drawn. Like the wakeup callback, it must only signal the render thread.
    pub fn set_update_callback(&mut self, callback: impl Fn() + Send + Sync + 'static) {
        let boxed: Box<Callback> = Box::new(Box::new(callback));
        let data = (&raw const *boxed).cast_mut().cast::<c_void>();
        // SAFETY: the box is kept in self.update_callback for as long as it is registered.
        unsafe {
            (self.mpv.api().render_context_set_update_callback)(
                self.ctx.as_ptr(),
                Some(trampoline),
                data,
            );
        }
        self.update_callback = Some(boxed);
    }

    /// Returns true when mpv has a new frame that should be rendered.
    pub fn has_new_frame(&self) -> bool {
        // SAFETY: valid context, used from its owning thread.
        let flags = unsafe { (self.mpv.api().render_context_update)(self.ctx.as_ptr()) };
        flags & ffi::RENDER_UPDATE_FRAME != 0
    }

    /// Renders the current frame into `pixels`, which must hold at least
    /// `stride * height` bytes in the given mpv pixel `format`.
    pub fn render(
        &self,
        width: u32,
        height: u32,
        stride: usize,
        format: &CStr,
        pixels: &mut [u8],
    ) -> Result<()> {
        if pixels.len() < stride * height as usize {
            bail!("render buffer too small");
        }
        let mut size: [c_int; 2] = [
            c_int::try_from(width).map_err(|_| anyhow!("width too large"))?,
            c_int::try_from(height).map_err(|_| anyhow!("height too large"))?,
        ];
        let mut stride = stride;
        let mut params = [
            RenderParam { kind: ffi::RENDER_PARAM_SW_SIZE, data: size.as_mut_ptr().cast() },
            RenderParam {
                kind: ffi::RENDER_PARAM_SW_FORMAT,
                data: format.as_ptr().cast_mut().cast(),
            },
            RenderParam { kind: ffi::RENDER_PARAM_SW_STRIDE, data: (&raw mut stride).cast() },
            RenderParam { kind: ffi::RENDER_PARAM_SW_POINTER, data: pixels.as_mut_ptr().cast() },
            RenderParam { kind: ffi::RENDER_PARAM_INVALID, data: ptr::null_mut() },
        ];
        // SAFETY: every parameter points to live data of the documented type, and
        // the buffer is large enough for stride * height bytes.
        let err = unsafe {
            (self.mpv.api().render_context_render)(self.ctx.as_ptr(), params.as_mut_ptr())
        };
        if err < 0 {
            bail!("mpv_render_context_render failed ({err})");
        }
        Ok(())
    }
}

unsafe extern "C" fn trampoline(data: *mut c_void) {
    // SAFETY: data points to a live `Callback` (see set_update_callback).
    let callback = unsafe { &*data.cast_const().cast::<Callback>() };
    callback();
}

impl Drop for SwRenderer {
    fn drop(&mut self) {
        // SAFETY: valid context. Unregister the callback before freeing so mpv
        // can't call into a dropped closure; freeing must precede destroying
        // the mpv handle, which `self.mpv` (an Arc) guarantees.
        unsafe {
            (self.mpv.api().render_context_set_update_callback)(
                self.ctx.as_ptr(),
                None,
                ptr::null_mut(),
            );
            (self.mpv.api().render_context_free)(self.ctx.as_ptr());
        }
    }
}
