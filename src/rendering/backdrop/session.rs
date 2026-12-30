//! 单窗口 WGC 会话和帧回调。采集线程负责启动，独立回收线程负责关闭。

use super::cleanup::{self, Teardown};
use super::regions::{intersect, outside_damage, source_strip, DAMAGE_LIMIT};
use super::{retirement, Captures, Latest, Shared, Strip, NO_BORDERLESS, WM_BACKDROP};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, Sender};
use std::sync::{Arc, Mutex};
use windows::core::{IInspectable, Interface};
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::{Direct3D11CaptureFramePool, GraphicsCaptureItem};
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Win32::Foundation::{HWND, LPARAM, RECT, WPARAM};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::System::WinRT::Direct3D11::IDirect3DDxgiInterfaceAccess;
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;
use windows::Win32::UI::WindowsAndMessaging::PostMessageW;

#[derive(Clone)]
pub(super) struct Closer {
    pub(super) tx: Sender<cleanup::Work>,
    gate: Arc<retirement::Gate>,
}

fn notify_frame(notify: isize, pending: &AtomicBool, urgent: bool) {
    if !pending.swap(true, Ordering::AcqRel) || urgent {
        // SAFETY: 只异步投递整数消息，不传递线程局部指针。窗口可能已关闭。
        if unsafe { PostMessageW(HWND(notify as *mut _), WM_BACKDROP, WPARAM(if urgent { 3 } else { 0 }), LPARAM(0)) }
            .is_err()
        {
            pending.store(false, Ordering::Release);
        }
    }
}

pub(super) struct Cap {
    live: Option<Teardown>,
    pub(super) latest: Arc<Mutex<Latest>>,
    pub(super) rect: RECT, // the window on screen when its crop was read
    pub(super) crop: Option<Strip>,
    closer: Closer,
}

/// Close() waits on a lock inside GraphicsCapture.dll that a frame callback in flight can hold for good (hang.log,
/// 3 Dec 2026). Each worker stops its captures on a closer thread of its own, so a stuck Close() holds up neither
/// the worker's next job nor, once that worker is replaced, the next worker's.
pub(super) fn spawn_closer(shared: Arc<Shared>, notify: isize, pending: &Arc<AtomicBool>) -> Option<Closer> {
    let (tx, rx) = channel::<cleanup::Work>();
    let pending = Arc::downgrade(pending);
    let gate = retirement::Gate::new(move || {
        if let Some(pending) = pending.upgrade() {
            notify_frame(notify, &pending, false);
        }
    });
    std::thread::Builder::new()
        .name("capture-close".into())
        .spawn(move || {
            shared.closer.store(unsafe { GetCurrentThreadId() }, Ordering::Relaxed);
            crate::hang::register("capture-close");
            let _com = crate::platform::com::mta();
            cleanup::run(rx);
        })
        .ok()?;
    Some(Closer { tx, gate })
}

impl Drop for Cap {
    fn drop(&mut self) {
        if let Some(t) = self.live.take() {
            let _ = self.closer.tx.send(cleanup::Work::Close(t, self.closer.gate.retire()));
        }
    }
}

impl Captures {
    pub(super) fn start(&self, h: isize, bounds: RECT) -> Option<Cap> {
        if NO_BORDERLESS.load(Ordering::Relaxed) || !self.closer.gate.may_start() {
            return None;
        }
        unsafe {
            // SAFETY: 当前线程持有 COM 守卫。只借用 HWND 创建采集项，窗口失效时按失败路径撤销。
            let interop = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>().ok()?;
            let item: GraphicsCaptureItem = interop.CreateForWindow(HWND(h as *mut _)).ok()?;
            let size = item.Size().ok()?;
            let fmt = DirectXPixelFormat::B8G8R8A8UIntNormalized;
            // Panels have fixed screen bounds. Copy only the intersecting rectangle
            // into our texture. Dock sources keep their full frame for motion.
            let clip = if self.panel { Some(intersect(&bounds, &self.region)?) } else { None };
            let count = 2; // keep a buffer available while the callback consumes a frame
            let device = self.rt.resolve().ok()?;
            let pool = Direct3D11CaptureFramePool::CreateFreeThreaded(&device, fmt, count, size).ok()?;
            let latest = Arc::new(Mutex::new(Latest { view: source_strip(bounds, self.region), ..Latest::default() }));
            // 回收线程被驱动阻塞时，不再保留旧源的整窗纹理或继续拷贝新帧。
            let (l2, dev, ctx, rt) = (Arc::downgrade(&latest), self.dev.clone(), self.ctx.clone(), self.rt.clone());
            let (pending, notify) = (self.pending.clone(), self.notify);
            let first = AtomicBool::new(!self.panel);
            let resized = cleanup::ResizeSignal::new(self.closer.tx.clone());
            let handler = TypedEventHandler::<Direct3D11CaptureFramePool, IInspectable>::new(move |pool, _| {
                let (Some(pool), Some(l2)) = (pool.as_ref(), l2.upgrade()) else {
                    return Ok(());
                };
                let frame = pool.TryGetNextFrame()?;
                let size = frame.ContentSize()?;
                let src: ID3D11Texture2D = frame.Surface()?.cast::<IDirect3DDxgiInterfaceAccess>()?.GetInterface()?;
                let mut desc = D3D11_TEXTURE2D_DESC::default();
                src.GetDesc(&mut desc);
                let (w, h) = ((size.Width.max(1) as u32).min(desc.Width), (size.Height.max(1) as u32).min(desc.Height));
                let mut tex_replaced = false;
                {
                    let (x, y, w, h) = if let Some(r) = clip {
                        let x = (r.left - bounds.left) as u32;
                        let y = (r.top - bounds.top) as u32;
                        (
                            x,
                            y,
                            w.saturating_sub(x).min((r.right - r.left) as u32),
                            h.saturating_sub(y).min((r.bottom - r.top) as u32),
                        )
                    } else {
                        (0, 0, w, h)
                    };
                    if w > 0 && h > 0 {
                        let mut l = l2.lock().unwrap_or_else(|e| e.into_inner());
                        let resized = size.Width as u32 != desc.Width || size.Height as u32 != desc.Height;
                        if let Some(tex) = l.tex.as_ref().filter(|_| !resized && (l.w, l.h) == (w, h)) {
                            if let Ok(dirty) = frame.DirtyRegions() {
                                let n = dirty.Size().unwrap_or(0);
                                let mut boxes = [D3D11_BOX::default(); DAMAGE_LIMIT];
                                if outside_damage(
                                    l.view,
                                    desc.Width,
                                    desc.Height,
                                    n,
                                    |i| dirty.GetAt(i).ok(),
                                    &mut boxes,
                                ) {
                                    // A moving window can expose any source pixel without ever
                                    // emitting another frame. Keep those pixels on the GPU, but
                                    // don't map, notify, or consume an earlier pending change.
                                    if clip.is_none() {
                                        for bx in &boxes[..n as usize] {
                                            ctx.CopySubresourceRegion(tex, 0, bx.left, bx.top, 0, &src, 0, Some(bx));
                                        }
                                    }
                                    return Ok(());
                                }
                            }
                        }
                        if l.tex.is_none() || (l.w, l.h) != (w, h) {
                            let d = D3D11_TEXTURE2D_DESC {
                                Width: w,
                                Height: h,
                                MipLevels: 1,
                                ArraySize: 1,
                                Format: DXGI_FORMAT_B8G8R8A8_UNORM,
                                SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
                                Usage: D3D11_USAGE_DEFAULT,
                                ..Default::default()
                            };
                            let mut t = None;
                            dev.CreateTexture2D(&d, None, Some(&mut t))?;
                            tex_replaced = l.tex.is_some();
                            (l.tex, l.w, l.h) = (t, w, h);
                        }
                        if let Some(t) = &l.tex {
                            let bx = D3D11_BOX { left: x, top: y, front: 0, right: x + w, bottom: y + h, back: 1 };
                            ctx.CopySubresourceRegion(t, 0, 0, 0, 0, &src, 0, Some(&bx));
                        }
                        l.fresh = true;
                    }
                }
                drop(src);
                drop(frame);
                if size.Width as u32 != desc.Width || size.Height as u32 != desc.Height {
                    pool.Recreate(&rt.resolve()?, DirectXPixelFormat::B8G8R8A8UIntNormalized, count, size)?;
                    resized.notify(&ctx);
                } else if tex_replaced {
                    // 即使帧池本身未 Recreate，被替换的旧纹理也通过 200ms 批量回收通道触发 Flush，防止驱动延迟回收堆积。
                    resized.notify(&ctx);
                }
                let urgent = first.swap(false, Ordering::Relaxed);
                notify_frame(notify, &pending, urgent);
                Ok(())
            });
            // Windows 10 has no borderless capture (IsBorderRequired is Windows 11 / 20348+): every captured window
            // would get a yellow frame. Skip live capture there; the dock keeps its wallpaper glass.
            let mut cap = Cap {
                live: Some(Teardown { context: self.ctx.clone(), pool, session: None, token: None }),
                latest,
                rect: bounds,
                crop: None,
                closer: self.closer.clone(),
            };
            let live = cap.live.as_mut()?;
            live.session = Some(live.pool.CreateCaptureSession(&item).ok()?);
            let session = live.session.as_ref()?;
            if session.SetIsBorderRequired(false).is_err() {
                NO_BORDERLESS.store(true, Ordering::Relaxed);
                return None;
            }
            let _ = session.SetIsCursorCaptureEnabled(false);
            // Pace the source too, before WGC copies any full-window textures.
            // Older systems still use the Dock's consumer-side frame governor.
            // TimeSpan 的单位是 100 ns。保持原有面板 80 ms、Dock 50 ms 的采集请求间隔。
            let _ = session.SetMinUpdateInterval(windows::Foundation::TimeSpan {
                Duration: if self.panel { 800_000 } else { 500_000 },
            });
            live.token = Some(live.pool.FrameArrived(&handler).ok()?);
            session.StartCapture().ok()?;
            Some(cap)
        }
    }
}
