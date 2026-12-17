//! Deterministic offscreen Direct2D + WIC PNG visual regression gate (`DESIGN_SYSTEM.md` §7).
//!
//! Usage:
//! ```powershell
//! cargo run -p ui-gallery -- --out target/ui-snapshots/
//! ```

#[cfg(not(windows))]
fn main() {
    tracing_subscriber::fmt::init();
    tracing::warn!("ui-gallery offscreen Direct2D renderer requires Windows");
}

#[cfg(windows)]
fn main() {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| tracing_subscriber::EnvFilter::new("info")),
        )
        .init();

    if let Err(err) = gallery::run() {
        tracing::error!(error = %err, "ui-gallery failed");
        std::process::exit(1);
    }
}

#[cfg(windows)]
mod gallery {
    use std::path::{Path, PathBuf};
    use std::sync::Arc;

    use app_win::layout::HitTarget;
    use app_win::paint::{PaintError, ScenePainter};
    use core_model::{
        CloudStatus, DirectorySnapshot, DirectorySnapshotBuilder, EntryFlags, EntryKind, FileId,
        SnapshotEntryInput, VfsPath,
    };
    use core_state::{
        Action, AppState, LoadToken, PaletteHit, PaneId, PreviewSnippet, SidebarEntry, SidebarIcon,
        SidebarSection, TabId, ToastLevel, TransferJobSummary, ViewMode, ViewModel,
    };
    use tracing::info;
    use ui_tokens::{RowDensity, ThemeMode};
    use windows::core::{Interface, HSTRING};
    use windows::Win32::Foundation::GENERIC_WRITE;
    use windows::Win32::Graphics::Direct2D::Common::{
        D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT,
    };
    use windows::Win32::Graphics::Direct2D::{
        D2D1CreateFactory, ID2D1Bitmap1, ID2D1Device, ID2D1DeviceContext, ID2D1Factory1,
        D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1,
        D2D1_DEVICE_CONTEXT_OPTIONS_NONE, D2D1_FACTORY_TYPE_SINGLE_THREADED,
    };
    use windows::Win32::Graphics::Direct3D::{
        D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
    };
    use windows::Win32::Graphics::Direct3D11::{
        D3D11CreateDevice, ID3D11Device, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION,
    };
    use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM;
    use windows::Win32::Graphics::Dxgi::IDXGIDevice;
    use windows::Win32::Graphics::Imaging::D2D::IWICImagingFactory2;
    use windows::Win32::Graphics::Imaging::{
        CLSID_WICImagingFactory2, GUID_ContainerFormatPng, WICBitmapEncoderNoCache,
        WICImageParameters,
    };
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER,
        COINIT_APARTMENTTHREADED,
    };

    struct ComSta;
    impl ComSta {
        fn init() -> Result<Self, windows::core::Error> {
            // SAFETY: STA COM init on the ui-gallery main thread.
            unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.ok()?;
            Ok(Self)
        }
    }
    impl Drop for ComSta {
        fn drop(&mut self) {
            // SAFETY: Pairs with `CoInitializeEx`.
            unsafe { CoUninitialize() };
        }
    }

    pub(crate) fn run() -> Result<(), Box<dyn std::error::Error>> {
        let _com = ComSta::init()?;
        let out_dir = parse_out_dir();
        std::fs::create_dir_all(&out_dir)?;

        // SAFETY: Deterministic WARP D3D11 device ensures identical offscreen renders on any machine/CI.
        let mut d3d_opt: Option<ID3D11Device> = None;
        let levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0];
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_WARP,
                None,
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&levels),
                D3D11_SDK_VERSION,
                Some(&mut d3d_opt),
                None,
                None,
            )?;
        }
        let d3d_device = d3d_opt.ok_or("WARP D3D11CreateDevice returned None")?;
        let dxgi_device: IDXGIDevice = d3d_device.cast()?;

        // SAFETY: Single-threaded D2D factory + device + context.
        let d2d_factory: ID2D1Factory1 =
            unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None) }?;
        let d2d_device: ID2D1Device = unsafe { d2d_factory.CreateDevice(&dxgi_device) }?;
        let d2d_ctx: ID2D1DeviceContext =
            unsafe { d2d_device.CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE) }?;
        // SAFETY: WIC factory for encoding D2D bitmaps directly to PNG files.
        let wic: IWICImagingFactory2 =
            unsafe { CoCreateInstance(&CLSID_WICImagingFactory2, None, CLSCTX_INPROC_SERVER) }?;

        let mut env = RenderEnv {
            d2d_device,
            ctx: d2d_ctx,
            wic,
            painter: ScenePainter::new()?,
        };

        // 1. Main window (Dark, 100% DPI)
        let vm_dark = build_main_scenario(ThemeMode::Dark, false);
        env.render_png(
            &vm_dark,
            Some(HitTarget::NavUp),
            1380.0,
            840.0,
            96.0,
            &out_dir.join("01_main_dark_100.png"),
        )?;

        // 2. Main window (Light, 150% DPI)
        let vm_light = build_main_scenario(ThemeMode::Light, false);
        env.render_png(
            &vm_light,
            None,
            1380.0,
            840.0,
            144.0,
            &out_dir.join("02_main_light_150.png"),
        )?;

        // 3. Dual-pane split view (active accent selection vs dimmed inactive selection + cut 50% opacity)
        let vm_dual = build_dual_pane_scenario();
        env.render_png(
            &vm_dual,
            None,
            1380.0,
            840.0,
            96.0,
            &out_dir.join("03_dual_pane_focus.png"),
        )?;

        // 4. Long CJK + Latin + Emoji + tnum + flattened Context Menu + inline rename IME caret
        let vm_cjk = build_cjk_context_rename_scenario();
        env.render_png(
            &vm_cjk,
            None,
            1380.0,
            840.0,
            96.0,
            &out_dir.join("04_cjk_tnum_context_rename.png"),
        )?;

        // 5. Media Grid view + Preview Pane + bottom floating Transfer Queue capsule
        let vm_grid = build_media_grid_transfer_scenario();
        env.render_png(
            &vm_grid,
            None,
            1380.0,
            840.0,
            96.0,
            &out_dir.join("05_media_grid_transfer.png"),
        )?;

        // 6. Ctrl+K Global Instant Search Command Palette + real async Folder Sizes in Details view
        let vm_palette = build_command_palette_scenario();
        env.render_png(
            &vm_palette,
            None,
            1380.0,
            840.0,
            96.0,
            &out_dir.join("06_command_palette_folder_sizes.png"),
        )?;

        info!(dir = %out_dir.display(), count = 6, "Generated all ui-gallery PNG snapshots");
        Ok(())
    }

    struct RenderEnv {
        d2d_device: ID2D1Device,
        ctx: ID2D1DeviceContext,
        wic: IWICImagingFactory2,
        painter: ScenePainter,
    }

    impl RenderEnv {
        fn render_png(
            &mut self,
            vm: &ViewModel,
            hover: Option<HitTarget>,
            width_dip: f32,
            height_dip: f32,
            dpi: f32,
            path: &Path,
        ) -> Result<(), Box<dyn std::error::Error>> {
            let d2d_device = &self.d2d_device;
            let ctx = &self.ctx;
            let wic = &self.wic;
            let painter = &mut self.painter;
            let scale = dpi / 96.0;
            let width_px = (width_dip * scale).round() as u32;
            let height_px = (height_dip * scale).round() as u32;

            let props = D2D1_BITMAP_PROPERTIES1 {
                pixelFormat: D2D1_PIXEL_FORMAT {
                    format: DXGI_FORMAT_B8G8R8A8_UNORM,
                    alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                },
                dpiX: dpi,
                dpiY: dpi,
                bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                ..Default::default()
            };
            let size = windows::Win32::Graphics::Direct2D::Common::D2D_SIZE_U {
                width: width_px,
                height: height_px,
            };
            // SAFETY: Creates offscreen render-target D2D bitmap of exact pixel dimensions.
            let bitmap: ID2D1Bitmap1 = unsafe { ctx.CreateBitmap(size, None, 0, &props) }?;
            unsafe {
                ctx.SetTarget(&bitmap);
                ctx.SetDpi(dpi, dpi);
                ctx.BeginDraw();
            }
            let paint_res: Result<_, PaintError> =
                painter.paint_scene(ctx, width_dip, height_dip, vm, hover, false);
            // SAFETY: Always pair `BeginDraw` with `EndDraw`.
            unsafe { ctx.EndDraw(None, None)? };
            paint_res?;

            // Encode via WIC IWICImageEncoder directly from the Direct2D bitmap -> PNG file.
            let wide_path = HSTRING::from(path.to_string_lossy().as_ref());
            // SAFETY: Standard WIC PNG encoding pipeline on STA thread.
            unsafe {
                let stream = wic.CreateStream()?;
                stream.InitializeFromFilename(&wide_path, GENERIC_WRITE.0)?;
                let encoder = wic.CreateEncoder(&GUID_ContainerFormatPng, std::ptr::null())?;
                encoder.Initialize(&stream, WICBitmapEncoderNoCache)?;
                let mut frame = None;
                encoder.CreateNewFrame(&mut frame, std::ptr::null_mut())?;
                let frame = frame.ok_or("WIC CreateNewFrame returned None")?;
                frame.Initialize(None)?;
                let img_encoder = wic.CreateImageEncoder(d2d_device)?;
                let img_params = WICImageParameters {
                    PixelFormat: D2D1_PIXEL_FORMAT {
                        format: DXGI_FORMAT_B8G8R8A8_UNORM,
                        alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
                    },
                    DpiX: dpi,
                    DpiY: dpi,
                    Top: 0.0,
                    Left: 0.0,
                    PixelWidth: width_px,
                    PixelHeight: height_px,
                };
                img_encoder.WriteFrame(&bitmap, &frame, &img_params)?;
                frame.Commit()?;
                encoder.Commit()?;
                ctx.SetTarget(None);
            }

            info!(file = %path.display(), width_px, height_px, dpi, "Saved snapshot");
            Ok(())
        }
    }

    fn parse_out_dir() -> PathBuf {
        let mut args = std::env::args().skip(1);
        while let Some(arg) = args.next() {
            if arg == "--out" {
                if let Some(p) = args.next() {
                    return PathBuf::from(p);
                }
            }
        }
        PathBuf::from("target/ui-snapshots")
    }

    fn sample_sidebar() -> Vec<SidebarEntry> {
        vec![
            SidebarEntry {
                section: SidebarSection::Pinned,
                label: "Home".to_owned(),
                path: VfsPath::from_raw("C:/Users/Dev"),
                icon: SidebarIcon::Home,
                online: true,
                total_bytes: None,
                free_bytes: None,
            },
            SidebarEntry {
                section: SidebarSection::Pinned,
                label: "Projects".to_owned(),
                path: VfsPath::from_raw("D:/Projects/FolioTrail"),
                icon: SidebarIcon::Folder,
                online: true,
                total_bytes: None,
                free_bytes: None,
            },
            SidebarEntry {
                section: SidebarSection::Pinned,
                label: "Downloads".to_owned(),
                path: VfsPath::from_raw("C:/Users/Dev/Downloads"),
                icon: SidebarIcon::Downloads,
                online: true,
                total_bytes: None,
                free_bytes: None,
            },
            SidebarEntry {
                section: SidebarSection::Drives,
                label: "System (C:)".to_owned(),
                path: VfsPath::from_raw("C:/"),
                icon: SidebarIcon::Drive,
                online: true,
                total_bytes: Some(500_000_000_000),
                free_bytes: Some(184_200_000_000),
            },
            SidebarEntry {
                section: SidebarSection::Drives,
                label: "Projects (D:)".to_owned(),
                path: VfsPath::from_raw("D:/"),
                icon: SidebarIcon::Drive,
                online: true,
                total_bytes: Some(1_000_000_000_000),
                free_bytes: Some(110_000_000_000), // 89% -> warning amber
            },
            SidebarEntry {
                section: SidebarSection::Drives,
                label: "Archive (E:)".to_owned(),
                path: VfsPath::from_raw("E:/"),
                icon: SidebarIcon::RemovableDrive,
                online: true,
                total_bytes: Some(2_000_000_000_000),
                free_bytes: Some(60_000_000_000), // 97% -> danger red
            },
            SidebarEntry {
                section: SidebarSection::CloudAndNetwork,
                label: "OneDrive".to_owned(),
                path: VfsPath::from_raw("C:/Users/Dev/OneDrive"),
                icon: SidebarIcon::Cloud,
                online: true,
                total_bytes: None,
                free_bytes: None,
            },
            SidebarEntry {
                section: SidebarSection::CloudAndNetwork,
                label: "Studio NAS".to_owned(),
                path: VfsPath::from_raw("//studio-nas/media"),
                icon: SidebarIcon::Network,
                online: false, // Offline-resilient muted bookmark
                total_bytes: None,
                free_bytes: None,
            },
            SidebarEntry {
                section: SidebarSection::CloudAndNetwork,
                label: "WSL Ubuntu".to_owned(),
                path: VfsPath::from_raw("//wsl.localhost/Ubuntu"),
                icon: SidebarIcon::Wsl,
                online: true,
                total_bytes: None,
                free_bytes: None,
            },
        ]
    }

    fn rich_snapshot(path: &str) -> Arc<DirectorySnapshot> {
        let mut b = DirectorySnapshotBuilder::with_capacity(VfsPath::from_raw(path), 12);
        let ts = 1_797_484_800_000_000_000i64; // 2026-12-17
        let items: &[(&str, EntryKind, u64, i64, CloudStatus)] = &[
            (
                "crates",
                EntryKind::Directory,
                0,
                ts - 120_000_000_000,
                CloudStatus::Local,
            ),
            (
                "docs",
                EntryKind::Directory,
                0,
                ts - 3_600_000_000_000,
                CloudStatus::Local,
            ),
            (
                "tests",
                EntryKind::Directory,
                0,
                ts - 7_200_000_000_000,
                CloudStatus::Local,
            ),
            (
                "AGENTS.md",
                EntryKind::File,
                12_426,
                ts - 60_000_000_000,
                CloudStatus::Local,
            ),
            (
                "Cargo.toml",
                EntryKind::File,
                2_184,
                ts - 180_000_000_000,
                CloudStatus::Local,
            ),
            (
                "DESIGN_SYSTEM.md",
                EntryKind::File,
                11_230,
                ts - 300_000_000_000,
                CloudStatus::Pinned,
            ),
            (
                "PARITY_MATRIX.md",
                EntryKind::File,
                10_095,
                ts - 900_000_000_000,
                CloudStatus::Local,
            ),
            (
                "quarterly_financial_report_2026_final_review.pdf",
                EntryKind::File,
                4_820_192,
                ts - 86_400_000_000_000,
                CloudStatus::Dehydrated,
            ),
            (
                "2026_年度产品路线图_设计定稿_🚀.pptx",
                EntryKind::File,
                28_411_904,
                ts - 172_800_000_000_000,
                CloudStatus::Local,
            ),
            (
                "release_bundle_v2.0.zip",
                EntryKind::File,
                148_920_320,
                ts - 259_200_000_000_000,
                CloudStatus::Local,
            ),
            (
                "hero_architecture_4k.png",
                EntryKind::File,
                6_410_240,
                ts - 345_600_000_000_000,
                CloudStatus::Local,
            ),
            (
                "main.rs",
                EntryKind::File,
                18_432,
                ts - 432_000_000_000_000,
                CloudStatus::Local,
            ),
        ];

        for (i, &(name, kind, size, mtime, cloud)) in items.iter().enumerate() {
            b.push(SnapshotEntryInput {
                name,
                file_id: FileId::new(1, (i + 1) as u128),
                kind,
                size,
                modified_ns: mtime,
                created_ns: mtime,
                flags: EntryFlags::empty(),
                cloud_status: cloud,
            });
        }
        Arc::new(b.build())
    }

    fn build_main_scenario(theme: ThemeMode, dual: bool) -> ViewModel {
        let (mut state, _) = AppState::new(
            VfsPath::from_raw("D:/Projects/FolioTrail"),
            VfsPath::from_raw("C:/Users/Dev/Downloads"),
            None,
        );
        let _ = state.dispatch(Action::SetTheme(theme));
        if !dual {
            let _ = state.dispatch(Action::ToggleDualPane);
        }
        let _ = state.dispatch(Action::SetSidebarEntries(sample_sidebar()));
        let _ = state.dispatch(Action::Navigate {
            pane: PaneId::Left,
            path: VfsPath::from_raw("D:/Projects/FolioTrail"),
        });
        let _ = state.dispatch(Action::SnapshotLoaded {
            pane: PaneId::Left,
            tab_id: TabId(1),
            token: state.left.active().map_or(LoadToken(1), |t| t.load_token),
            snapshot: rich_snapshot("D:/Projects/FolioTrail"),
            volume_free_bytes: Some(184_200_000_000),
            volume_total_bytes: Some(500_000_000_000),
        });
        let _ = state.dispatch(Action::ClickRow {
            pane: PaneId::Left,
            row: 5,
            ctrl: false,
            shift: false,
        });
        let _ = state.dispatch(Action::ClickRow {
            pane: PaneId::Left,
            row: 7,
            ctrl: true,
            shift: false,
        });
        state.view_model()
    }

    fn build_dual_pane_scenario() -> ViewModel {
        let (mut state, _) = AppState::new(
            VfsPath::from_raw("D:/Projects/FolioTrail"),
            VfsPath::from_raw("C:/Users/Dev/Downloads"),
            None,
        );
        let _ = state.dispatch(Action::SetSidebarEntries(sample_sidebar()));
        let _ = state.dispatch(Action::SnapshotLoaded {
            pane: PaneId::Left,
            tab_id: TabId(1),
            token: LoadToken(1),
            snapshot: rich_snapshot("D:/Projects/FolioTrail"),
            volume_free_bytes: Some(110_000_000_000),
            volume_total_bytes: Some(1_000_000_000_000),
        });
        let _ = state.dispatch(Action::SnapshotLoaded {
            pane: PaneId::Right,
            tab_id: TabId(2),
            token: LoadToken(2),
            snapshot: rich_snapshot("C:/Users/Dev/Downloads"),
            volume_free_bytes: Some(184_200_000_000),
            volume_total_bytes: Some(500_000_000_000),
        });
        // Select rows in Right pane (will dim when Left pane is focused)
        let _ = state.dispatch(Action::ClickRow {
            pane: PaneId::Right,
            row: 4,
            ctrl: false,
            shift: false,
        });
        let _ = state.dispatch(Action::ClickRow {
            pane: PaneId::Right,
            row: 5,
            ctrl: true,
            shift: false,
        });
        // Activate Left pane, select & cut row 6 (50% opacity), focus row 7
        let _ = state.dispatch(Action::ClickRow {
            pane: PaneId::Left,
            row: 6,
            ctrl: false,
            shift: false,
        });
        let _ = state.dispatch(Action::CutSelection(PaneId::Left));
        let _ = state.dispatch(Action::ClickRow {
            pane: PaneId::Left,
            row: 7,
            ctrl: false,
            shift: false,
        });
        state.view_model()
    }

    fn build_cjk_context_rename_scenario() -> ViewModel {
        let (mut state, _) = AppState::new(
            VfsPath::from_raw("D:/Projects/FolioTrail"),
            VfsPath::from_raw("C:/Users/Dev"),
            None,
        );
        let _ = state.dispatch(Action::ToggleDualPane);
        let _ = state.dispatch(Action::SetDensity(RowDensity::Compact));
        let _ = state.dispatch(Action::SetSidebarEntries(sample_sidebar()));
        let _ = state.dispatch(Action::SnapshotLoaded {
            pane: PaneId::Left,
            tab_id: TabId(1),
            token: LoadToken(1),
            snapshot: rich_snapshot("D:/Projects/FolioTrail"),
            volume_free_bytes: Some(184_200_000_000),
            volume_total_bytes: Some(500_000_000_000),
        });
        let _ = state.dispatch(Action::ClickRow {
            pane: PaneId::Left,
            row: 8, // CJK + Emoji item
            ctrl: false,
            shift: false,
        });
        let _ = state.dispatch(Action::StartInlineRename(PaneId::Left));
        let _ = state.dispatch(Action::SetImeComposition("重命名".to_owned()));
        // Also display flattened context menu to the right so both are verified cleanly
        let mut vm = state.view_model();
        let mut state_menu = state;
        let _ = state_menu.dispatch(Action::OpenContextMenu {
            x: 780.0,
            y: 220.0,
            pane: PaneId::Left,
            row: Some(8),
        });
        vm.context_menu = state_menu.view_model().context_menu;
        vm
    }

    fn build_media_grid_transfer_scenario() -> ViewModel {
        let (mut state, _) = AppState::new(
            VfsPath::from_raw("D:/Projects/FolioTrail"),
            VfsPath::from_raw("C:/Users/Dev"),
            None,
        );
        let _ = state.dispatch(Action::ToggleDualPane);
        let _ = state.dispatch(Action::SetViewMode(ViewMode::Grid));
        let _ = state.dispatch(Action::TogglePreviewPane);
        let _ = state.dispatch(Action::SetSidebarEntries(sample_sidebar()));
        let _ = state.dispatch(Action::SnapshotLoaded {
            pane: PaneId::Left,
            tab_id: TabId(1),
            token: LoadToken(1),
            snapshot: rich_snapshot("D:/Projects/FolioTrail"),
            volume_free_bytes: Some(184_200_000_000),
            volume_total_bytes: Some(500_000_000_000),
        });
        let _ = state.dispatch(Action::ClickRow {
            pane: PaneId::Left,
            row: 9,
            ctrl: false,
            shift: false,
        });
        let _ = state.dispatch(Action::SetPreviewSnippet(Some(PreviewSnippet { image:None,
            path: VfsPath::from_raw("D:/Projects/FolioTrail/PARITY_MATRIX.md"),
            text: "# PARITY_MATRIX.md\n\n## Domain 1: Navigation\n- NAV-01: Back / Forward / Up\n- NAV-02: Multi-tab + Ctrl+Shift+T\n- NAV-03: Address bar cmd/wt/pwsh\n- OPS-01: Cut 50% opacity + Esc\n- OPS-02: F2 stem + Tab chain\n- OPS-05: WAL Ctrl+Z / Ctrl+Y\n".to_owned(),
        })));
        let _ = state.dispatch(Action::ShowToast {
            level: ToastLevel::Success,
            text: "Copied 248 items — Ctrl+Z to undo".to_owned(),
        });
        let _ = state.dispatch(Action::SetTransferJobs(vec![
            TransferJobSummary {
                id: 1,
                title: "Copying 248 items to Archive (E:)".to_owned(),
                subtitle: "hero_architecture_4k.png  ·  1.4 GB / 2.1 GB".to_owned(),
                progress: 0.67,
                bytes_per_sec: 482_000_000,
                paused: false,
            },
            TransferJobSummary {
                id: 2,
                title: "Verifying SHA-256 checksums".to_owned(),
                subtitle: "release_bundle_v2.0.zip  ·  WAL Journal active".to_owned(),
                progress: 0.34,
                bytes_per_sec: 910_000_000,
                paused: false,
            },
        ]));
        let _ = state.dispatch(Action::ToggleTransferDrawer);
        state.view_model()
    }

    fn build_command_palette_scenario() -> ViewModel {
        let (mut state, _) = AppState::new(
            VfsPath::from_raw("D:/Projects/FolioTrail"),
            VfsPath::from_raw("C:/Users/Dev"),
            None,
        );
        let _ = state.dispatch(Action::ToggleDualPane);
        let _ = state.dispatch(Action::SetSidebarEntries(sample_sidebar()));
        let _ = state.dispatch(Action::SnapshotLoaded {
            pane: PaneId::Left,
            tab_id: TabId(1),
            token: LoadToken(1),
            snapshot: rich_snapshot("D:/Projects/FolioTrail"),
            volume_free_bytes: Some(184_200_000_000),
            volume_total_bytes: Some(500_000_000_000),
        });
        // Real async folder sizes populated into Details Size column (`VIEW-03`)
        for (name, bytes) in [
            ("crates", 48_620_000u64),
            ("docs", 4_180_000u64),
            ("tests", 1_940_000u64),
        ] {
            let _ = state.dispatch(Action::FolderSizeComputed {
                pane: PaneId::Left,
                tab_id: TabId(1),
                dir_path: VfsPath::from_raw("D:/Projects/FolioTrail"),
                folder_name: name.to_owned(),
                size_bytes: bytes,
            });
        }
        let _ = state.dispatch(Action::OpenCommandPalette {
            backend_label: "Everything IPC".to_owned(),
        });
        let _ = state.dispatch(Action::UpdatePaletteQuery("paint".to_owned()));
        let token = state.command_palette.as_ref().map_or(1, |p| p.token);
        let _ = state.dispatch(Action::SetPaletteResults {
            token,
            backend_label: "Everything IPC".to_owned(),
            results: vec![
                PaletteHit {
                    path: VfsPath::from_raw("D:/Projects/FolioTrail/crates/app-win/src/paint.rs"),
                    is_dir: false,
                    size: 74_820,
                },
                PaletteHit {
                    path: VfsPath::from_raw("D:/Projects/FolioTrail/crates/app-win/src/icons.rs"),
                    is_dir: false,
                    size: 16_410,
                },
                PaletteHit {
                    path: VfsPath::from_raw("D:/Projects/FolioTrail/crates/ui-tokens"),
                    is_dir: true,
                    size: 0,
                },
                PaletteHit {
                    path: VfsPath::from_raw("D:/Projects/FolioTrail/DESIGN_SYSTEM.md"),
                    is_dir: false,
                    size: 11_230,
                },
            ],
        });
        let _ = state.dispatch(Action::MovePaletteSelection(0));
        state.view_model()
    }
}
