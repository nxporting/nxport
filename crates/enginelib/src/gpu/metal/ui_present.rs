// While the editor's workspace is open the window is refreshed at the display's rate, not the game's: the game's present
// draws its picture into a canvas the size of the window, and a thread of its own presents the window every refresh,
// the canvas with the workspace's windows drawn over it. Its handles then follow the mouse at the display's rate when
// the game runs at 30 frames a second or stands frozen.
//
// Dear ImGui allows one context in the process, and it lives on the thread that draws the overlay: the game's present
// thread draws it while the workspace is closed, this thread while it is open. OWNER says whose it is; each side drops
// its context before handing over, as the startup indicator does (present.rs).

use super::*;
use objc2::rc::Retained;
use objc2::Message;
use objc2::runtime::ProtocolObject;
use objc2_metal::{MTLBlitCommandEncoder, MTLCommandBuffer, MTLCommandEncoder, MTLCommandQueue, MTLDevice, MTLTexture};
use objc2_quartz_core::{CAMetalDrawable, CAMetalLayer};

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Mutex;

/// Who draws the overlay (and so holds the imgui context): the game's present, or this module's thread.
const PRESENT: u8 = 0;
/// The present thread has let go of its context; this thread may make its own.
const HANDED: u8 = 1;
const UI: u8 = 2;
/// This thread has let go of its context; the present thread may make its own.
const RETURNED: u8 = 3;
static OWNER: AtomicU8 = AtomicU8::new(PRESENT);
/// Wakes the refreshing thread when the overlay is handed to it.
static HANDOVER: (Mutex<()>, std::sync::Condvar) = (Mutex::new(()), std::sync::Condvar::new());

type Texture = Retained<ProtocolObject<dyn MTLTexture>>;

/// The game's latest picture, laid out as the window shows it (the size of the window's drawables).
struct Canvas(Texture);
unsafe impl Send for Canvas {}
static CANVAS: Mutex<Option<Canvas>> = Mutex::new(None);

/// Whether the window is refreshed by this module: the workspace is open and the game is not presented through a display
/// link of its own (that mode hands out the layer's drawables itself).
fn wanted() -> bool {
    crate::host::workspace::is_active() && crate::host::live::present_mode() != crate::settings::PresentMode::DisplayLink
}

/// Called by the game's present before it draws: whether it draws into the canvas (true) or the window. Hands the imgui
/// context over as the workspace opens or closes; starts the refreshing thread.
pub(super) fn takes_window(layer: &CAMetalLayer) -> bool {
    // Given back by the refreshing thread: the present's again (and handed over again below if the workspace reopened).
    let _ = OWNER.compare_exchange(RETURNED, PRESENT, Ordering::AcqRel, Ordering::Acquire);
    match (OWNER.load(Ordering::Acquire), wanted()) {
        (PRESENT, true) => {
            crate::host::overlay::drop_thread_state();
            {
                let _g = HANDOVER.0.lock().unwrap();
                OWNER.store(HANDED, Ordering::Release);
                HANDOVER.1.notify_all();
            }
            start(layer);
            true
        }
        (PRESENT, false) => false,
        _ => true,
    }
}

/// The canvas the game's present draws into, the size of the window's drawables (a new one when that changes: shown once
/// the picture is in it, `drawn`).
pub(super) fn canvas(device: &ProtocolObject<dyn MTLDevice>, layer: &CAMetalLayer) -> Option<Texture> {
    let size = layer.drawableSize();
    let (w, h) = (size.width.max(1.0) as usize, size.height.max(1.0) as usize);
    if let Some(c) = CANVAS.lock().unwrap().as_ref().filter(|t| t.0.width() == w && t.0.height() == h) {
        return Some(c.0.clone());
    }
    let d = unsafe { MTLTextureDescriptor::texture2DDescriptorWithPixelFormat_width_height_mipmapped(layer.pixelFormat(), w, h, false) };
    d.setUsage(MTLTextureUsage::RenderTarget | MTLTextureUsage::ShaderRead);
    d.setStorageMode(MTLStorageMode::Private);
    device.newTextureWithDescriptor(&d)
}

/// The game's picture is in `canvas` (its drawing is committed): the window shows it from now on.
pub(super) fn drawn(canvas: Texture) {
    *CANVAS.lock().unwrap() = Some(Canvas(canvas));
}

struct Layer(Retained<CAMetalLayer>);
unsafe impl Send for Layer {}

/// The refreshing thread (once): while the workspace is open, every refresh: the canvas and the overlay into the
/// window's next drawable. When it closes, the thread gives the overlay back and waits to be wanted again.
fn start(layer: &CAMetalLayer) {
    static STARTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
    if STARTED.swap(true, Ordering::AcqRel) {
        return;
    }
    let layer = Layer(layer.retain());
    let _ = std::thread::Builder::new().name("ui-present".into()).spawn(move || {
        let layer = layer;
        loop {
            {
                // Parked until the game's present hands the overlay over.
                let mut g = HANDOVER.0.lock().unwrap();
                while !matches!(OWNER.load(Ordering::Acquire), HANDED | UI) {
                    g = HANDOVER.1.wait(g).unwrap();
                }
            }
            if !wanted() {
                crate::host::overlay::drop_thread_state();
                OWNER.store(RETURNED, Ordering::Release);
                continue;
            }
            OWNER.store(UI, Ordering::Release);
            let started = std::time::Instant::now();
            objc2::rc::autoreleasepool(|_| refresh(&layer.0));
            // A refresh at most per display period (the drawable queue would let a few go ahead of the display). Before
            // the display's rate is known, the layer's drawables pace the loop: nextDrawable waits for one the display
            // has released.
            if let Some(period) = super::present::display_period() {
                std::thread::sleep(std::time::Duration::from_secs_f64(period).saturating_sub(started.elapsed()));
            }
        }
    });
}

/// One refresh: the canvas copied into the next drawable, the overlay over it, presented.
fn refresh(layer: &CAMetalLayer) {
    let Some(g) = GFX.get() else { return };
    let Some(canvas) = CANVAS.lock().unwrap().as_ref().map(|c| c.0.clone()) else { return };
    let Some(drawable) = layer.nextDrawable() else { return };
    let target = drawable.texture();
    // The window changed size and the game has not drawn its picture at the new one: what the window shows stays.
    if target.width() != canvas.width() || target.height() != canvas.height() {
        return;
    }
    let Some(cb) = g.queue.commandBuffer() else { return };
    let Some(blit) = cb.blitCommandEncoder() else { return };
    unsafe { blit.copyFromTexture_toTexture(&canvas, &target) };
    blit.endEncoding();
    crate::host::overlay::render(&g.device, &cb, &target);
    cb.presentDrawable(ProtocolObject::<dyn objc2_metal::MTLDrawable>::from_ref(&*drawable));
    cb.commit();
}
