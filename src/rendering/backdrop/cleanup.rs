//! D3D11 可以延迟销毁帧池资源。仅在关闭或重建后，由已有的回收线程合并提交。
//! 无任务时阻塞收信，不轮询。批次从第一条请求计时，连续拖动也不会无限延后回收。

use super::retirement;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, Sender};
use std::sync::Arc;
use std::time::{Duration, Instant};
use windows::Graphics::Capture::{Direct3D11CaptureFramePool, GraphicsCaptureSession};
use windows::Win32::Graphics::Direct3D11::ID3D11DeviceContext;

const BATCH_WINDOW: Duration = Duration::from_millis(200);

/// 会话创建或订阅失败也要释放已经创建的帧池。
pub(super) struct Teardown {
    pub(super) context: ID3D11DeviceContext,
    pub(super) pool: Direct3D11CaptureFramePool,
    pub(super) session: Option<GraphicsCaptureSession>,
    pub(super) token: Option<windows::Foundation::EventRegistrationToken>,
}

impl Teardown {
    fn close(self) -> ID3D11DeviceContext {
        if let Some(token) = self.token {
            let _ = self.pool.RemoveFrameArrived(token);
        }
        if let Some(session) = self.session {
            let _ = session.Close();
        }
        let _ = self.pool.Close();
        self.context
    }
}

pub(super) enum Work {
    Close(Teardown, retirement::Retirement),
    Resized(ID3D11DeviceContext, Arc<AtomicBool>),
}

/// 每个源最多一条未处理的重建通知。即使驱动卡住，也不能让鼠标拖动撑大队列。
pub(super) struct ResizeSignal {
    tx: Sender<Work>,
    pending: Arc<AtomicBool>,
}

impl ResizeSignal {
    pub(super) fn new(tx: Sender<Work>) -> Self {
        Self { tx, pending: Arc::default() }
    }

    pub(super) fn notify(&self, context: &ID3D11DeviceContext) {
        if !self.pending.swap(true, Ordering::AcqRel) {
            let _ = self.tx.send(Work::Resized(context.clone(), self.pending.clone()));
        }
    }
}

pub(super) fn run(rx: Receiver<Work>) -> usize {
    let mut submissions = 0;
    let mut contexts = Vec::new();
    let mut resized = Vec::new();
    while let Ok(first) = rx.recv() {
        let deadline = Instant::now() + BATCH_WINDOW;
        let mut next = Some(first);
        while let Some(work) = next {
            let context = match work {
                Work::Close(teardown, retirement) => {
                    let context = teardown.close();
                    drop(retirement);
                    context
                }
                Work::Resized(context, pending) => {
                    resized.push(pending);
                    context
                }
            };
            if !contexts.contains(&context) {
                contexts.push(context);
            }
            next = deadline.checked_duration_since(Instant::now()).and_then(|wait| rx.recv_timeout(wait).ok());
        }

        // 先允许新的请求入队，避免 Flush 期间发生的下一次重建丢失。
        for pending in resized.drain(..) {
            pending.store(false, Ordering::Release);
        }
        for context in contexts.drain(..) {
            // SAFETY: 仅使用已确认启用多线程保护的采集上下文。这里不持有业务锁，
            // 不触碰动画设备，不等待 GPU 完成，也不会阻塞 UI 对采集 worker 的替换。
            unsafe { context.Flush() };
            submissions += 1;
        }
    }
    submissions
}
