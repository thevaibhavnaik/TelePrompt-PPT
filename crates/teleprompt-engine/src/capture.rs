use anyhow::{Context, Result};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use windows::core::Interface;
use windows::Foundation::TypedEventHandler;
use windows::Graphics::Capture::{
    Direct3D11CaptureFramePool, GraphicsCaptureItem, GraphicsCaptureSession,
};
use windows::Graphics::DirectX::Direct3D11::IDirect3DDevice;
use windows::Graphics::DirectX::DirectXPixelFormat;
use windows::Graphics::SizeInt32;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct3D11::ID3D11Texture2D;
use windows::Win32::System::WinRT::Direct3D11::IDirect3DDxgiInterfaceAccess;
use windows::Win32::System::WinRT::Graphics::Capture::IGraphicsCaptureItemInterop;

pub struct WindowCapture {
    _item: GraphicsCaptureItem,
    frame_pool: Direct3D11CaptureFramePool,
    session: GraphicsCaptureSession,
    winrt_device: IDirect3DDevice,
    last_size: SizeInt32,
    pub frame_ready: Arc<AtomicBool>,
    pub item_closed: Arc<AtomicBool>,
}

impl WindowCapture {
    pub fn is_supported() -> bool {
        GraphicsCaptureSession::IsSupported().unwrap_or(false)
    }

    pub fn start(hwnd: HWND, winrt_device: &IDirect3DDevice) -> Result<Self> {
        if !Self::is_supported() {
            anyhow::bail!("Windows Graphics Capture is not supported on this version of Windows.");
        }

        let interop = windows::core::factory::<GraphicsCaptureItem, IGraphicsCaptureItemInterop>()
            .context("Failed to get IGraphicsCaptureItemInterop factory")?;
        let item: GraphicsCaptureItem = unsafe {
            interop
                .CreateForWindow(hwnd)
                .context("Failed to create GraphicsCaptureItem for PowerPoint slideshow window")?
        };

        let size = item.Size().context("Failed to query capture item size")?;
        let safe_size = SizeInt32 {
            Width: size.Width.max(1),
            Height: size.Height.max(1),
        };

        let frame_pool = Direct3D11CaptureFramePool::CreateFreeThreaded(
            winrt_device,
            DirectXPixelFormat::B8G8R8A8UIntNormalized,
            2,
            safe_size,
        )
        .context("Failed to create Direct3D11CaptureFramePool")?;

        let session = frame_pool
            .CreateCaptureSession(&item)
            .context("Failed to create GraphicsCaptureSession")?;

        // Best-effort: hide cursor and yellow capture border if supported by OS
        let _ = session.SetIsCursorCaptureEnabled(false);
        let _ = session.SetIsBorderRequired(false);

        let frame_ready = Arc::new(AtomicBool::new(false));
        let item_closed = Arc::new(AtomicBool::new(false));

        let ready_clone = frame_ready.clone();
        frame_pool.FrameArrived(&TypedEventHandler::<Direct3D11CaptureFramePool, _>::new(
            move |_, _| {
                ready_clone.store(true, Ordering::Release);
                Ok(())
            },
        ))?;

        let closed_clone = item_closed.clone();
        item.Closed(&TypedEventHandler::<GraphicsCaptureItem, _>::new(
            move |_, _| {
                closed_clone.store(true, Ordering::Release);
                Ok(())
            },
        ))?;

        session
            .StartCapture()
            .context("Failed to start Windows Graphics Capture session")?;

        Ok(Self {
            _item: item,
            frame_pool,
            session,
            winrt_device: winrt_device.clone(),
            last_size: safe_size,
            frame_ready,
            item_closed,
        })
    }

    /// Polls for the latest captured D3D11 texture without CPU copies.
    /// Returns `Ok(Some((texture, width, height)))` if a new frame was available.
    pub fn try_acquire_latest_texture(&mut self) -> Result<Option<(ID3D11Texture2D, u32, u32)>> {
        if self.item_closed.load(Ordering::Acquire) {
            anyhow::bail!("Capture target window was closed");
        }

        self.frame_ready.store(false, Ordering::Release);

        // Drain to the most recent frame to minimize capture-to-output latency
        let mut latest_frame = None;
        while let Ok(frame) = self.frame_pool.TryGetNextFrame() {
            latest_frame = Some(frame);
        }

        let Some(frame) = latest_frame else {
            return Ok(None);
        };

        let content_size = frame.ContentSize()?;
        if content_size.Width > 0
            && content_size.Height > 0
            && (content_size.Width != self.last_size.Width
                || content_size.Height != self.last_size.Height)
        {
            self.last_size = content_size;
            let _ = self.frame_pool.Recreate(
                &self.winrt_device,
                DirectXPixelFormat::B8G8R8A8UIntNormalized,
                2,
                content_size,
            );
        }

        let surface = frame.Surface()?;
        let access: IDirect3DDxgiInterfaceAccess = surface.cast()?;
        let tex: ID3D11Texture2D = unsafe { access.GetInterface()? };

        let w = content_size.Width.max(1) as u32;
        let h = content_size.Height.max(1) as u32;
        Ok(Some((tex, w, h)))
    }
}

impl Drop for WindowCapture {
    fn drop(&mut self) {
        let _ = self.session.Close();
        let _ = self.frame_pool.Close();
    }
}
