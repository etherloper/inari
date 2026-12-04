//! Background thread that turns mpv frames into BGRA buffers for the UI.
//!
//! mpv tells us when a frame is due; this thread renders it with the software
//! renderer at a size that fits the on-screen video area (never upscaling, so
//! a 4K file in a small window stays cheap), and parks it in a single-slot
//! mailbox. Only the newest frame is kept, so a slow UI drops frames rather
//! than queueing them.

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex};
use std::thread::JoinHandle;

use anyhow::{Context as _, Result};

use crate::mpv::Mpv;
use crate::mpv::render::SwRenderer;

/// A rendered frame in BGRA order with opaque alpha, tightly packed.
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

enum Signal {
    /// mpv has (possibly) a new frame.
    Update,
    /// The target size changed; re-render even if the frame did not.
    Redraw,
    Quit,
}

/// Rows must be a multiple of 64 bytes for mpv's fast SIMD paths, i.e. a
/// multiple of 16 BGRA pixels.
const WIDTH_ALIGN: u32 = 16;

pub struct VideoOutput {
    signals: Sender<Signal>,
    /// Packed (width << 32 | height) of the area the video is drawn into, in
    /// physical pixels.
    target: Arc<AtomicU64>,
    latest: Arc<Mutex<Option<Frame>>>,
    thread: Option<JoinHandle<()>>,
}

impl VideoOutput {
    /// Starts the render thread. `on_frame` is called from that thread each
    /// time a new frame is ready to be taken with [`VideoOutput::take_frame`].
    pub fn spawn(mpv: Arc<Mpv>, on_frame: impl Fn() + Send + 'static) -> Result<Self> {
        let (signals, receiver) = mpsc::channel();
        let target = Arc::new(AtomicU64::new(pack(1280, 720)));
        let latest = Arc::new(Mutex::new(None));
        let (ready_tx, ready_rx) = mpsc::channel::<Result<()>>();

        let thread = std::thread::Builder::new()
            .name("inari-video".into())
            .spawn({
                let signals = signals.clone();
                let target = target.clone();
                let latest = latest.clone();
                move || {
                    let mut renderer = match SwRenderer::new(mpv.clone()) {
                        Ok(renderer) => {
                            let _ = ready_tx.send(Ok(()));
                            renderer
                        }
                        Err(err) => {
                            let _ = ready_tx.send(Err(err));
                            return;
                        }
                    };
                    renderer.set_update_callback(move || {
                        let _ = signals.send(Signal::Update);
                    });
                    render_loop(&renderer, &mpv, &receiver, &target, &latest, &on_frame);
                }
            })
            .context("spawning video thread")?;

        ready_rx.recv().context("video thread exited during startup")??;
        Ok(Self { signals, target, latest, thread: Some(thread) })
    }

    /// A cloneable handle for reporting the on-screen video size, usable from
    /// layout callbacks that can't borrow the player.
    pub fn target_size(&self) -> TargetSize {
        TargetSize { target: self.target.clone(), signals: self.signals.clone() }
    }

    pub fn take_frame(&self) -> Option<Frame> {
        self.latest.lock().ok()?.take()
    }
}

#[derive(Clone)]
pub struct TargetSize {
    target: Arc<AtomicU64>,
    signals: Sender<Signal>,
}

impl TargetSize {
    /// Tells the renderer how big the video area is on screen, in physical
    /// pixels. Re-renders the current frame if the size changed.
    pub fn set(&self, width: u32, height: u32) {
        let packed = pack(width.max(1), height.max(1));
        if self.target.swap(packed, Ordering::Relaxed) != packed {
            let _ = self.signals.send(Signal::Redraw);
        }
    }
}

impl Drop for VideoOutput {
    fn drop(&mut self) {
        let _ = self.signals.send(Signal::Quit);
        if let Some(thread) = self.thread.take()
            && thread.join().is_err()
        {
            eprintln!("inari: video thread panicked");
        }
    }
}

fn pack(width: u32, height: u32) -> u64 {
    (u64::from(width) << 32) | u64::from(height)
}

fn unpack(packed: u64) -> (u32, u32) {
    // Truncation is the point: the halves were packed from u32s.
    ((packed >> 32) as u32, packed as u32)
}

/// Size to render a `video` frame at so it fits inside `target` without
/// upscaling, keeping the aspect ratio.
pub fn fit_size(video: (u32, u32), target: (u32, u32)) -> (u32, u32) {
    let (vw, vh) = (f64::from(video.0.max(1)), f64::from(video.1.max(1)));
    let scale = (f64::from(target.0) / vw).min(f64::from(target.1) / vh).min(1.0);
    // Values are bounded by the u32 inputs, so the casts can't overflow.
    let width = ((vw * scale).round() as u32).max(WIDTH_ALIGN);
    let width = width - width % WIDTH_ALIGN;
    // Derive the height from the aligned width so the buffer keeps the
    // video's shape; otherwise mpv letterboxes inside it and thin black
    // bars show even when the window matches the video exactly.
    let height = ((f64::from(width) * vh / vw).round() as u32).max(2);
    (width, height)
}

fn render_loop(
    renderer: &SwRenderer,
    mpv: &Mpv,
    receiver: &Receiver<Signal>,
    target: &AtomicU64,
    latest: &Mutex<Option<Frame>>,
    on_frame: &impl Fn(),
) {
    // "bgra" is not in mpv's documented list, so fall back to "bgr0" (whose
    // padding byte is garbage) and fix the alpha channel ourselves.
    let mut bgra_supported = true;
    while let Ok(first) = receiver.recv() {
        let mut redraw = false;
        for signal in std::iter::once(first).chain(receiver.try_iter()) {
            match signal {
                Signal::Quit => return,
                Signal::Redraw => redraw = true,
                Signal::Update => {}
            }
        }
        // has_new_frame must be called on every update signal, even when
        // redrawing anyway, so mpv's frame timing stays correct.
        if !renderer.has_new_frame() && !redraw {
            continue;
        }
        let (Some(vw), Some(vh)) =
            (mpv.get_property_int("dwidth"), mpv.get_property_int("dheight"))
        else {
            continue;
        };
        let (Ok(vw), Ok(vh)) = (u32::try_from(vw), u32::try_from(vh)) else { continue };
        if vw == 0 || vh == 0 {
            continue;
        }
        let (width, height) = fit_size((vw, vh), unpack(target.load(Ordering::Relaxed)));
        let stride = width as usize * 4;
        let mut pixels = vec![0u8; stride * height as usize];

        let mut rendered = false;
        if bgra_supported {
            match renderer.render(width, height, stride, c"bgra", &mut pixels) {
                Ok(()) => rendered = true,
                Err(_) => bgra_supported = false,
            }
        }
        if !rendered {
            if let Err(err) = renderer.render(width, height, stride, c"bgr0", &mut pixels) {
                eprintln!("inari: {err:#}");
                continue;
            }
            for alpha in pixels.iter_mut().skip(3).step_by(4) {
                *alpha = 0xff;
            }
        }

        if let Ok(mut slot) = latest.lock() {
            *slot = Some(Frame { width, height, pixels });
        }
        on_frame();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn never_upscales() {
        assert_eq!(fit_size((640, 360), (1920, 1080)), (640, 360));
    }

    #[test]
    fn downscales_to_fit_and_aligns_width() {
        let (w, h) = fit_size((3840, 2160), (1000, 1000));
        assert_eq!(w % WIDTH_ALIGN, 0);
        assert!(w <= 1000 && h <= 1000);
        assert_eq!((w, h), (992, 558));
    }

    #[test]
    fn fits_tall_video_by_height() {
        let (w, h) = fit_size((1080, 1920), (1920, 960));
        assert_eq!(w, 528);
        assert_eq!(h, 939);
    }

    #[test]
    fn pack_round_trips() {
        assert_eq!(unpack(pack(1920, 1080)), (1920, 1080));
    }
}
