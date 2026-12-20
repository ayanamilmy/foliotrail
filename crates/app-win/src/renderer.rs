//! DXGI SwapChain + Direct2D device host for `app-win` delegating drawing to `ScenePainter`.

#![cfg(windows)]

use app_win::assistant_layout::AssistantHit;
use app_win::i18n::UiLang;
use app_win::layout::{HitTarget, WindowLayout};
use app_win::paint::{PaintError, ScenePainter};
use core_state::ViewModel;
use thiserror::Error;
use tracing::{info, warn};
use windows::core::Interface;
use windows::Win32::Foundation::HWND;
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1CreateFactory, ID2D1Bitmap1, ID2D1Device, ID2D1DeviceContext, ID2D1Factory1,
    D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1,
    D2D1_DEVICE_CONTEXT_OPTIONS_NONE, D2D1_FACTORY_TYPE_SINGLE_THREADED,
};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN, D3D_DRIVER_TYPE_WARP,
    D3D_FEATURE_LEVEL_10_0, D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11Device, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_IGNORE, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory2, IDXGIAdapter1, IDXGIDevice, IDXGIDevice1, IDXGIFactory2, IDXGIFactory6,
    IDXGISurface, IDXGISwapChain1, DXGI_CREATE_FACTORY_FLAGS, DXGI_GPU_PREFERENCE_MINIMUM_POWER,
    DXGI_MWA_NO_ALT_ENTER, DXGI_PRESENT, DXGI_SCALING_STRETCH, DXGI_SWAP_CHAIN_DESC1,
    DXGI_SWAP_CHAIN_FLAG, DXGI_SWAP_EFFECT_FLIP_DISCARD, DXGI_USAGE_RENDER_TARGET_OUTPUT,
};

#[derive(Debug, Error)]
pub(crate) enum RenderError {
    #[error("Win32 graphics error: {0}")]
    Win32(#[from] windows::core::Error),
    #[error("Scene paint error: {0}")]
    Paint(#[from] PaintError),
}

pub(crate) struct D2DRenderer {
    _d3d_device: ID3D11Device,
    _d2d_factory: ID2D1Factory1,
    _d2d_device: ID2D1Device,
    d2d_ctx: ID2D1DeviceContext,
    swap_chain: IDXGISwapChain1,
    target_bitmap: Option<ID2D1Bitmap1>,
    painter: ScenePainter,
    dpi: f32,
    width_px: u32,
    height_px: u32,
}

impl D2DRenderer {
    pub(crate) fn new(
        hwnd: HWND,
        width_px: u32,
        height_px: u32,
        dpi: f32,
    ) -> Result<Self, RenderError> {
        let width_px = width_px.max(1);
        let height_px = height_px.max(1);

        // SAFETY: Creates DXGI factory on the STA UI thread.
        let dxgi_factory: IDXGIFactory2 =
            unsafe { CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0)) }?;
        let d3d_device = create_low_power_d3d11_device(&dxgi_factory)?;
        let dxgi_device: IDXGIDevice = d3d_device.cast()?;
        // Minimize cursor-to-photon lag on flip-discard swap chains (default is 3 queued frames).
        if let Ok(dxgi_dev1) = d3d_device.cast::<IDXGIDevice1>() {
            // SAFETY: Valid DXGI device on the STA UI thread.
            let _ = unsafe { dxgi_dev1.SetMaximumFrameLatency(1) };
        }

        // SAFETY: Single-threaded D2D1 factory bound exclusively to the UI thread.
        let d2d_factory: ID2D1Factory1 =
            unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None) }?;
        // SAFETY: `dxgi_device` belongs to `d3d_device`.
        let d2d_device = unsafe { d2d_factory.CreateDevice(&dxgi_device) }?;
        // SAFETY: Creates device context for immediate on-demand painting.
        let d2d_ctx = unsafe { d2d_device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE) }?;

        let sc_desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: width_px,
            Height: height_px,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            Stereo: false.into(),
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_STRETCH,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
            AlphaMode: DXGI_ALPHA_MODE_IGNORE,
            Flags: 0,
        };

        // SAFETY: `hwnd` is a valid top-level window handle on the UI thread.
        let swap_chain = unsafe {
            dxgi_factory.CreateSwapChainForHwnd(&d3d_device, hwnd, &sc_desc, None, None)
        }?;
        // SAFETY: Disable DXGI Alt+Enter hijack.
        let _ = unsafe { dxgi_factory.MakeWindowAssociation(hwnd, DXGI_MWA_NO_ALT_ENTER) };

        let painter = ScenePainter::new()?;
        let mut renderer = Self {
            _d3d_device: d3d_device,
            _d2d_factory: d2d_factory,
            _d2d_device: d2d_device,
            d2d_ctx,
            swap_chain,
            target_bitmap: None,
            painter,
            dpi,
            width_px,
            height_px,
        };
        renderer.attach_backbuffer()?;
        Ok(renderer)
    }

    pub(crate) fn set_lang(&mut self, lang: UiLang) {
        self.painter.set_lang(lang);
    }

    pub(crate) fn dpi(&self) -> f32 {
        self.dpi
    }

    pub(crate) fn viewport_dips(&self) -> (f32, f32) {
        let scale = (self.dpi / 96.0).max(1.0);
        (self.width_px as f32 / scale, self.height_px as f32 / scale)
    }

    pub(crate) fn resize(
        &mut self,
        width_px: u32,
        height_px: u32,
        dpi: f32,
    ) -> Result<(), RenderError> {
        let width_px = width_px.max(1);
        let height_px = height_px.max(1);
        if width_px == self.width_px && height_px == self.height_px && (dpi - self.dpi).abs() < 0.1
        {
            return Ok(());
        }
        self.width_px = width_px;
        self.height_px = height_px;
        self.dpi = dpi;

        // SAFETY: Release target bitmap prior to resizing swap chain buffers.
        unsafe { self.d2d_ctx.SetTarget(None) };
        self.target_bitmap = None;

        // SAFETY: All outstanding references to backbuffer are released.
        unsafe {
            self.swap_chain.ResizeBuffers(
                0,
                width_px,
                height_px,
                DXGI_FORMAT_B8G8R8A8_UNORM,
                DXGI_SWAP_CHAIN_FLAG(0),
            )?;
        }
        self.attach_backbuffer()?;
        Ok(())
    }

    fn attach_backbuffer(&mut self) -> Result<(), RenderError> {
        // SAFETY: Backbuffer 0 exists on a valid swap chain.
        let surface: IDXGISurface = unsafe { self.swap_chain.GetBuffer(0) }?;
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: DXGI_FORMAT_B8G8R8A8_UNORM,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: self.dpi,
            dpiY: self.dpi,
            bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
            ..Default::default()
        };
        // SAFETY: Surface format matches bitmap properties.
        let bitmap = unsafe {
            self.d2d_ctx
                .CreateBitmapFromDxgiSurface(&surface, Some(&props))
        }?;
        // SAFETY: Binds target bitmap and DPI to the UI thread's device context.
        unsafe {
            self.d2d_ctx.SetTarget(&bitmap);
            self.d2d_ctx.SetDpi(self.dpi, self.dpi);
        }
        self.target_bitmap = Some(bitmap);
        Ok(())
    }

    /// Renders only the standalone dialog-assistant window (its own swap chain and
    /// scene painter). The main window scene is not involved in any way.
    pub(crate) fn render_assistant(
        &mut self,
        vm: &ViewModel,
        hover: Option<AssistantHit>,
    ) -> Result<(), RenderError> {
        let (w_dip, h_dip) = self.viewport_dips();
        // SAFETY: `BeginDraw` / `EndDraw` bracket all D2D commands on the UI thread.
        unsafe { self.d2d_ctx.BeginDraw() };
        if let Err(err) =
            self.painter
                .paint_assistant_window(&self.d2d_ctx, w_dip, h_dip, vm, hover)
        {
            // SAFETY: Always balance BeginDraw even when the paint pass fails.
            let _ = unsafe { self.d2d_ctx.EndDraw(None, None) };
            return Err(err.into());
        }
        // SAFETY: Ends D2D frame and presents immediately on demand.
        unsafe {
            self.d2d_ctx.EndDraw(None, None)?;
            self.swap_chain.Present(0, DXGI_PRESENT(0)).ok()?;
        }
        Ok(())
    }

    pub(crate) fn render(
        &mut self,
        vm: &ViewModel,
        hover: Option<HitTarget>,
    ) -> Result<WindowLayout, RenderError> {
        let (w_dip, h_dip) = self.viewport_dips();
        // SAFETY: `BeginDraw` / `EndDraw` bracket all D2D commands on the UI thread.
        unsafe { self.d2d_ctx.BeginDraw() };
        let layout = self
            .painter
            .paint_scene(&self.d2d_ctx, w_dip, h_dip, vm, hover, false)?;
        // SAFETY: Ends D2D frame and presents immediately on demand (0% idle GPU usage).
        unsafe {
            self.d2d_ctx.EndDraw(None, None)?;
            self.swap_chain.Present(0, DXGI_PRESENT(0)).ok()?;
        }
        Ok(layout)
    }
}

fn create_low_power_d3d11_device(factory: &IDXGIFactory2) -> Result<ID3D11Device, RenderError> {
    let levels = [
        D3D_FEATURE_LEVEL_11_1,
        D3D_FEATURE_LEVEL_11_0,
        D3D_FEATURE_LEVEL_10_1,
        D3D_FEATURE_LEVEL_10_0,
    ];
    let flags = D3D11_CREATE_DEVICE_BGRA_SUPPORT;

    if let Ok(factory6) = factory.cast::<IDXGIFactory6>() {
        // SAFETY: Enumerates adapter 0 preferring minimum-power integrated GPU.
        if let Ok(adapter) = unsafe {
            factory6
                .EnumAdapterByGpuPreference::<IDXGIAdapter1>(0, DXGI_GPU_PREFERENCE_MINIMUM_POWER)
        } {
            if let Ok(desc) = unsafe { adapter.GetDesc1() } {
                let len = desc
                    .Description
                    .iter()
                    .position(|&c| c == 0)
                    .unwrap_or(desc.Description.len());
                let name = String::from_utf16_lossy(&desc.Description[..len]);
                info!(adapter = %name, "Selected minimum-power GPU adapter via DXGI");
            }
            let mut device = None;
            // SAFETY: Creating D3D11 device on explicit adapter requires `D3D_DRIVER_TYPE_UNKNOWN`.
            let res = unsafe {
                D3D11CreateDevice(
                    &adapter,
                    D3D_DRIVER_TYPE_UNKNOWN,
                    None,
                    flags,
                    Some(&levels),
                    D3D11_SDK_VERSION,
                    Some(&mut device),
                    None,
                    None,
                )
            };
            if res.is_ok() {
                if let Some(dev) = device {
                    return Ok(dev);
                }
            }
        }
    }

    for driver in [D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP] {
        let mut device = None;
        // SAFETY: Fallback D3D11 device creation.
        let res = unsafe {
            D3D11CreateDevice(
                None,
                driver,
                None,
                flags,
                Some(&levels),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None,
                None,
            )
        };
        if res.is_ok() {
            if let Some(dev) = device {
                warn!(?driver, "Used fallback D3D11 driver");
                return Ok(dev);
            }
        }
    }

    Err(RenderError::Win32(windows::core::Error::from_win32()))
}
