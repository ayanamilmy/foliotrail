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

    use app_win::i18n::UiLang;
    use app_win::layout::HitTarget;
    use app_win::paint::{PaintError, ScenePainter};
    use core_model::{
        CloudStatus, DirectorySnapshot, DirectorySnapshotBuilder, EntryFlags, EntryKind, FileId,
        SnapshotEntryInput, VfsPath,
    };
    use core_state::{
        Action, AppState, HistoryBranchKind, HistoryBranchView, HistoryChangeCounts,
        HistoryDiffKind, HistoryDiffRow, HistoryFileRow, HistoryGcPlanView, HistoryGitCommitView,
        HistoryGitSummary, HistoryMode, HistoryNoteKind, HistoryNoteView, HistoryOverview,
        HistoryRecoveryView, HistoryRestorePlanView, HistoryStorageView, LoadToken, PaletteHit,
        PaneId, PreviewSnippet, SidebarEntry, SidebarIcon, SidebarSection, TabId, ToastLevel,
        TransferJobSummary, ViewMode, ViewModel,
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
        let driver = if std::env::args().any(|arg| arg == "--hardware") {
            windows::Win32::Graphics::Direct3D::D3D_DRIVER_TYPE_HARDWARE
        } else {
            D3D_DRIVER_TYPE_WARP
        };
        let levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0];
        unsafe {
            D3D11CreateDevice(
                None,
                driver,
                None,
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&levels),
                D3D11_SDK_VERSION,
                Some(&mut d3d_opt),
                None,
                None,
            )?;
        }
        let d3d_device = d3d_opt.ok_or("D3D11CreateDevice returned None")?;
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
            hardware: driver != D3D_DRIVER_TYPE_WARP,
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

        // 7-10. File history uses only the public ViewModel projection, exactly like app-win.
        env.painter.set_lang(UiLang::Zh);
        let vm_history = build_history_timeline_scenario(ThemeMode::Dark);
        env.render_png(
            &vm_history,
            Some(HitTarget::HistoryNote { snapshot_id: 4 }),
            1380.0,
            840.0,
            96.0,
            &out_dir.join("07_history_timeline_dark.png"),
        )?;

        let vm_branches = build_history_branches_scenario();
        env.render_png(
            &vm_branches,
            None,
            1380.0,
            840.0,
            96.0,
            &out_dir.join("08_history_branches_preview.png"),
        )?;

        let vm_compare = build_history_compare_scenario();
        env.render_png(
            &vm_compare,
            Some(HitTarget::HistoryCompareStep {
                side: core_state::HistoryCompareSide::From,
                delta: -1,
            }),
            1380.0,
            840.0,
            96.0,
            &out_dir.join("09_history_compare.png"),
        )?;

        let vm_restore = build_history_restore_impact_scenario();
        env.render_png(
            &vm_restore,
            Some(HitTarget::HistoryConfirmRestore),
            1380.0,
            840.0,
            96.0,
            &out_dir.join("10_history_restore_impact.png"),
        )?;

        let vm_history_light = build_history_timeline_scenario(ThemeMode::Light);
        env.render_png(
            &vm_history_light,
            None,
            1380.0,
            840.0,
            144.0,
            &out_dir.join("11_history_timeline_light_150.png"),
        )?;

        let vm_recovery = build_history_recovery_scenario();
        env.render_png(
            &vm_recovery,
            Some(HitTarget::HistoryRecoveryExport),
            1380.0,
            840.0,
            96.0,
            &out_dir.join("12_history_recovery_decision.png"),
        )?;
        let vm_gc_forget = build_history_gc_forget_scenario();
        env.render_png(
            &vm_gc_forget,
            Some(HitTarget::HistoryToggleGcForgetLinks),
            1380.0,
            840.0,
            96.0,
            &out_dir.join("13_history_gc_forget_links.png"),
        )?;
        let vm_git_readonly = build_history_git_readonly_scenario();
        env.render_png(
            &vm_git_readonly,
            None,
            1380.0,
            840.0,
            96.0,
            &out_dir.join("14_history_git_readonly.png"),
        )?;
        let vm_tutorial = build_history_tutorial_scenario();
        env.render_png(
            &vm_tutorial,
            Some(HitTarget::HistoryTutorialAdvance),
            1380.0,
            840.0,
            96.0,
            &out_dir.join("15_history_tutorial.png"),
        )?;
        let vm_dag_controls = build_history_graph_controls_scenario();
        env.render_png(
            &vm_dag_controls,
            Some(HitTarget::HistoryGraphZoomIn),
            1380.0,
            840.0,
            96.0,
            &out_dir.join("16_history_graph_controls.png"),
        )?;
        env.painter.set_lang(UiLang::En);

        let (comparison, assistant) = build_check_scenarios();
        env.render_png(
            &comparison,
            None,
            1380.0,
            840.0,
            96.0,
            &out_dir.join("17_check_en.png"),
        )?;
        env.render_png(
            &assistant,
            None,
            420.0,
            700.0,
            96.0,
            &out_dir.join("18_assistant_en.png"),
        )?;
        env.painter.set_lang(UiLang::Zh);
        env.render_png(
            &comparison,
            None,
            920.0,
            560.0,
            144.0,
            &out_dir.join("19_check_zh.png"),
        )?;
        env.render_png(
            &assistant,
            None,
            420.0,
            500.0,
            144.0,
            &out_dir.join("20_assistant_zh.png"),
        )?;
        let mut extra = assistant;
        let ui = &mut extra.dialog_assistant;
        ui.attached = ui.candidates.pop();
        ui.tab = core_state::AssistantTab::Staging;
        ui.staging = ui
            .browse
            .files
            .iter()
            .take(8)
            .map(|file| core_state::AssistantStagedFile {
                path: file.path.clone(),
                name: file.name.clone(),
                size: file.size,
                valid: Some(true),
                name_clash: false,
            })
            .collect();
        ui.selected_staged = Some(0);
        env.painter.set_lang(UiLang::En);
        env.render_png(
            &extra,
            None,
            420.0,
            500.0,
            96.0,
            &out_dir.join("21_staging_en.png"),
        )?;
        extra.dialog_assistant.tab = core_state::AssistantTab::Image;
        env.render_png(
            &extra,
            None,
            420.0,
            500.0,
            96.0,
            &out_dir.join("22_image_en.png"),
        )?;
        info!(dir = %out_dir.display(), count = 22, "Generated all ui-gallery PNG snapshots");
        Ok(())
    }

    struct RenderEnv {
        hardware: bool,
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
            let paint_res: Result<(), PaintError> = if vm.dialog_assistant.open {
                painter.paint_assistant_window(ctx, width_dip, height_dip, vm, None)
            } else {
                painter
                    .paint_scene(ctx, width_dip, height_dip, vm, hover, false)
                    .map(|_| ())
            };
            // SAFETY: Always pair `BeginDraw` with `EndDraw`.
            unsafe { ctx.EndDraw(None, None)? };
            paint_res?;

            if self.hardware {
                // Compatibility path for D3D implementations without WIC's D2D encoder.
                use windows::Win32::Graphics::Direct2D::{
                    D2D1_BITMAP_OPTIONS_CPU_READ, D2D1_MAP_OPTIONS_READ,
                };
                let read_props = D2D1_BITMAP_PROPERTIES1 {
                    bitmapOptions: D2D1_BITMAP_OPTIONS_CPU_READ | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
                    ..props
                };
                let mut pixels = Vec::with_capacity(width_px as usize * height_px as usize * 4);
                // SAFETY: detach the source after EndDraw. Both bitmaps have equal sizes
                // and BGRA format. Only read the reported pitch while mapped.
                unsafe {
                    ctx.SetTarget(None);
                    let staging = ctx.CreateBitmap(size, None, 0, &read_props)?;
                    staging.CopyFromBitmap(None, &bitmap, None)?;
                    let mapped = staging.Map(D2D1_MAP_OPTIONS_READ)?;
                    let row = width_px as usize * 4;
                    if mapped.bits.is_null() || (mapped.pitch as usize) < row {
                        staging.Unmap()?;
                        return Err("invalid mapped bitmap".into());
                    }
                    for y in 0..height_px as usize {
                        let ptr = mapped.bits.add(y * mapped.pitch as usize);
                        pixels.extend_from_slice(std::slice::from_raw_parts(ptr, row));
                    }
                    staging.Unmap()?;
                }
                for px in pixels.chunks_exact_mut(4) {
                    px.swap(0, 2);
                    if px[3] > 0 && px[3] < 255 {
                        let alpha = u16::from(px[3]);
                        for v in &mut px[..3] {
                            *v = ((u16::from(*v) * 255 + alpha / 2) / alpha).min(255) as u8;
                        }
                    }
                }
                image::save_buffer(path, &pixels, width_px, height_px, image::ColorType::Rgba8)?;
                return Ok(());
            }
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

    fn build_check_scenarios() -> (ViewModel, ViewModel) {
        use core_state::{
            AssistantAction, AssistantDialogInfo, AssistantDialogKind, CompareAction,
            CompareCategory, CompareCounts, CompareResultView, CompareRowView,
        };
        let (mut state, _) = AppState::new(
            VfsPath::from_raw("D:/Sample/old"),
            VfsPath::from_raw("D:/Sample/backup"),
            None,
        );
        state.dispatch(Action::Compare(CompareAction::Open));
        state.dispatch(Action::Compare(CompareAction::StartScan));
        let token = state.compare().map_or(0, |v| v.scan_token);
        let rows = (1..=1000)
            .map(|i| {
                let path = format!("/report-{i:04}.txt");
                let (category, target) = match i {
                    1..=600 => (CompareCategory::Same, Some(path.clone())),
                    601..=980 => (
                        CompareCategory::Relocated,
                        Some(format!("/rearranged/new-{i:04}.txt")),
                    ),
                    981..=990 => (CompareCategory::Different, Some(path.clone())),
                    _ => (CompareCategory::Missing, None),
                };
                CompareRowView {
                    path,
                    category,
                    target,
                    other_matches: vec![],
                    other_match_count: 0,
                    unknown: None,
                    same_identity: false,
                }
            })
            .collect();
        state.dispatch(Action::Compare(CompareAction::ScanReady {
            token,
            result: CompareResultView {
                rows,
                counts: CompareCounts {
                    total: 1000,
                    same: 600,
                    relocated: 380,
                    different: 10,
                    missing: 10,
                    unknown: 0,
                },
                shared_targets: vec![],
            },
        }));
        let comparison = state.view_model();
        state.dispatch(Action::Compare(CompareAction::Close));
        state.dispatch(Action::Assistant(AssistantAction::Open));
        state.dispatch(Action::Assistant(AssistantAction::SetEnabled(true)));
        let mut assistant = state.view_model();
        assistant
            .dialog_assistant
            .candidates
            .push(AssistantDialogInfo {
                window_id: 1,
                title: "Open".into(),
                process_name: "Example.exe".into(),
                pid: 42,
                kind: AssistantDialogKind::Open,
            });
        let ui = &mut assistant.dialog_assistant;
        ui.selected_place = Some(0);
        ui.browse.path = Some("D:/Sample/old".into());
        ui.browse.total = 1000;
        ui.browse.truncated = true;
        ui.browse.selected_file = Some(0);
        ui.browse.files = (1..=200)
            .map(|n| core_state::AssistantBrowseFile {
                path: format!("D:/Sample/old/report-{n:04}.txt"),
                name: format!("report-{n:04}.txt"),
                size: 19,
            })
            .collect();
        (comparison, assistant)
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

    // Gallery fixture builder: explicit fields keep each synthetic saved record easy to compare
    // against the real HistoryNoteView projection without hidden defaults.
    #[allow(clippy::too_many_arguments)]
    fn hist_note(
        id: u64,
        parents: &[u64],
        title: &str,
        subtitle: &str,
        time_label: &str,
        created_ms: i64,
        kind: HistoryNoteKind,
        is_current: bool,
        counts: HistoryChangeCounts,
    ) -> HistoryNoteView {
        HistoryNoteView {
            id,
            parents: parents.to_vec(),
            title: title.to_owned(),
            subtitle: subtitle.to_owned(),
            time_label: time_label.to_owned(),
            created_ms,
            kind,
            is_current,
            pinned: false,
            restored_from: None,
            auto_point: None,
            merged_from: None,
            counts,
        }
    }

    fn hist_counts(added: u32, removed: u32, modified: u32, renamed: u32) -> HistoryChangeCounts {
        HistoryChangeCounts {
            added,
            removed,
            modified,
            renamed,
            bytes_added: 86_400_000,
            bytes_removed: 12_000_000,
        }
    }

    fn sample_history_overview() -> HistoryOverview {
        HistoryOverview {
            root_label: "D:/整理照片".to_owned(),
            current_branch: 1,
            notes: vec![
                hist_note(
                    1,
                    &[],
                    "初始状态",
                    "开始记录这个文件夹",
                    "昨天 12:00",
                    1_000,
                    HistoryNoteKind::Initial,
                    false,
                    HistoryChangeCounts::default(),
                ),
                hist_note(
                    2,
                    &[1],
                    "导入照片",
                    "新增 328 · 手机与相机",
                    "昨天 20:00",
                    2_000,
                    HistoryNoteKind::Change,
                    false,
                    hist_counts(328, 0, 0, 0),
                ),
                hist_note(
                    3,
                    &[2],
                    "整理照片前",
                    "你手动收藏的还原点，随时可以回来",
                    "今天 14:00",
                    3_000,
                    HistoryNoteKind::RestorePoint,
                    false,
                    HistoryChangeCounts::default(),
                ),
                hist_note(
                    6,
                    &[3],
                    "另一种整理方案",
                    "按拍摄地点分类 · 移动或重命名 96",
                    "今天 15:50",
                    3_500,
                    HistoryNoteKind::Change,
                    false,
                    hist_counts(0, 0, 0, 96),
                ),
                hist_note(
                    4,
                    &[3],
                    "批量重命名",
                    "移动或重命名 350 · 添加拍摄日期",
                    "今天 15:20",
                    4_000,
                    HistoryNoteKind::Change,
                    false,
                    hist_counts(0, 0, 0, 350),
                ),
                hist_note(
                    5,
                    &[4],
                    "移动了 128 个文件",
                    "移动或重命名 128 · 修改 12",
                    "今天 16:30",
                    5_000,
                    HistoryNoteKind::Change,
                    true,
                    hist_counts(0, 0, 12, 128),
                ),
            ],
            branches: vec![
                HistoryBranchView {
                    id: 1,
                    name: String::new(),
                    kind: HistoryBranchKind::Main,
                    tip: 5,
                    created_ms: 1_000,
                },
                HistoryBranchView {
                    id: 2,
                    name: String::new(),
                    kind: HistoryBranchKind::Alternative,
                    tip: 6,
                    created_ms: 3_500,
                },
            ],
            storage: HistoryStorageView {
                total_disk_bytes: 8_400_000,
                content_bytes: 6_180_000,
                metadata_bytes: 2_220_000,
                logical_bytes: 24_000_000,
                saved_bytes: 15_600_000,
                snapshot_count: 6,
                blob_count: 418,
            },
        }
    }

    fn sample_history_preview_rows(snapshot_id: u64) -> Vec<HistoryFileRow> {
        let ts = 1_797_484_800_000i64;
        let alt = snapshot_id == 6;
        let rows: Vec<(&str, &str, bool, u64, i64)> = if alt {
            vec![
                ("海边", "海边", true, 0, ts),
                ("杭州", "杭州", true, 0, ts),
                ("成都", "成都", true, 0, ts),
                ("待整理", "待整理", true, 0, ts),
                ("西湖_01.jpg", "西湖_01.jpg", false, 5_420_000, ts - 100_000),
                ("西湖_02.jpg", "西湖_02.jpg", false, 5_120_000, ts - 120_000),
                (
                    "宽窄巷子.jpg",
                    "宽窄巷子.jpg",
                    false,
                    4_880_000,
                    ts - 140_000,
                ),
                (
                    "海边日落.jpg",
                    "海边日落.jpg",
                    false,
                    6_420_000,
                    ts - 160_000,
                ),
                ("旅行清单.md", "旅行清单.md", false, 2_184, ts - 180_000),
            ]
        } else {
            vec![
                ("2025-旅行", "2025-旅行", true, 0, ts),
                ("家庭", "家庭", true, 0, ts),
                ("工作", "工作", true, 0, ts),
                (
                    "IMG_2841_日落.jpg",
                    "IMG_2841_日落.jpg",
                    false,
                    6_420_000,
                    ts - 100_000,
                ),
                (
                    "IMG_2842_海边.jpg",
                    "IMG_2842_海边.jpg",
                    false,
                    5_180_000,
                    ts - 120_000,
                ),
                (
                    "IMG_2901.jpg",
                    "IMG_2901.jpg",
                    false,
                    4_820_000,
                    ts - 140_000,
                ),
                ("旅行清单.md", "旅行清单.md", false, 2_184, ts - 160_000),
                ("预算.xlsx", "预算.xlsx", false, 18_432, ts - 180_000),
                (
                    "video_001.mp4",
                    "video_001.mp4",
                    false,
                    148_920_320,
                    ts - 200_000,
                ),
                (
                    "合同扫描.pdf",
                    "合同扫描.pdf",
                    false,
                    4_820_192,
                    ts - 220_000,
                ),
            ]
        };
        rows.into_iter()
            .map(|(name, path, is_dir, size, modified_ms)| HistoryFileRow {
                name: name.to_owned(),
                path: path.to_owned(),
                is_dir,
                size,
                modified_ms,
            })
            .collect()
    }

    fn sample_compare_rows() -> Vec<HistoryDiffRow> {
        vec![
            HistoryDiffRow {
                kind: Some(HistoryDiffKind::Renamed),
                path: "按拍摄地点/海边/日落.jpg".into(),
                from_path: Some("未整理/IMG_2841.jpg".into()),
                size_before: Some(6_420_000),
                size_after: Some(6_420_000),
                is_dir: false,
            },
            HistoryDiffRow {
                kind: Some(HistoryDiffKind::Renamed),
                path: "按拍摄地点/成都/街头.jpg".into(),
                from_path: Some("未整理/IMG_2901.jpg".into()),
                size_before: Some(4_820_000),
                size_after: Some(4_820_000),
                is_dir: false,
            },
            HistoryDiffRow {
                kind: Some(HistoryDiffKind::Renamed),
                path: "按拍摄地点/杭州/西湖.jpg".into(),
                from_path: Some("未整理/IMG_3012.jpg".into()),
                size_before: Some(5_420_000),
                size_after: Some(5_420_000),
                is_dir: false,
            },
            HistoryDiffRow {
                kind: Some(HistoryDiffKind::Modified),
                path: "旅行清单.md".into(),
                from_path: None,
                size_before: Some(2_184),
                size_after: Some(2_408),
                is_dir: false,
            },
            HistoryDiffRow {
                kind: Some(HistoryDiffKind::Modified),
                path: "预算.xlsx".into(),
                from_path: None,
                size_before: Some(18_432),
                size_after: Some(19_016),
                is_dir: false,
            },
            HistoryDiffRow {
                kind: Some(HistoryDiffKind::Added),
                path: "按拍摄地点/杭州/西湖_02.jpg".into(),
                from_path: None,
                size_before: None,
                size_after: Some(5_120_000),
                is_dir: false,
            },
            HistoryDiffRow {
                kind: Some(HistoryDiffKind::Added),
                path: "按拍摄地点/上海/夜景.jpg".into(),
                from_path: None,
                size_before: None,
                size_after: Some(5_680_000),
                is_dir: false,
            },
            HistoryDiffRow {
                kind: Some(HistoryDiffKind::Added),
                path: "按拍摄地点/索引.txt".into(),
                from_path: None,
                size_before: None,
                size_after: Some(1_024),
                is_dir: false,
            },
            HistoryDiffRow {
                kind: Some(HistoryDiffKind::Removed),
                path: "重复/IMG_2841 副本.jpg".into(),
                from_path: None,
                size_before: Some(6_420_000),
                size_after: None,
                is_dir: false,
            },
            HistoryDiffRow {
                kind: Some(HistoryDiffKind::Removed),
                path: "缓存/缩略图.db".into(),
                from_path: None,
                size_before: Some(2_400_000),
                size_after: None,
                is_dir: false,
            },
        ]
    }

    fn counts_from_rows(rows: &[HistoryDiffRow]) -> HistoryChangeCounts {
        let mut counts = HistoryChangeCounts::default();
        for row in rows {
            match row.kind {
                Some(HistoryDiffKind::Added) => counts.added += 1,
                Some(HistoryDiffKind::Removed) => counts.removed += 1,
                Some(HistoryDiffKind::Modified) => counts.modified += 1,
                Some(HistoryDiffKind::Renamed) => counts.renamed += 1,
                None => {}
            }
        }
        counts
    }

    fn settle_history_preview(state: &mut AppState) {
        let Some((snapshot_id, token)) = state
            .history()
            .and_then(|ui| ui.selected_note.map(|id| (id, ui.preview_token)))
        else {
            return;
        };
        let _ = state.dispatch(Action::HistoryPreviewLoaded {
            snapshot_id,
            folder: String::new(),
            token,
            rows: sample_history_preview_rows(snapshot_id),
            total_files: 128,
            total_bytes: 1_860_000_000,
        });
    }

    fn base_history_state(theme: ThemeMode) -> AppState {
        let (mut state, _) = AppState::new(
            VfsPath::from_raw("D:/整理照片"),
            VfsPath::volumes_root(),
            None,
        );
        let _ = state.dispatch(Action::SetTheme(theme));
        let _ = state.dispatch(Action::SetSidebarEntries(sample_sidebar()));
        let _ = state.dispatch(Action::SnapshotLoaded {
            pane: PaneId::Left,
            tab_id: TabId(1),
            token: LoadToken(1),
            snapshot: rich_snapshot("D:/整理照片"),
            volume_free_bytes: Some(184_200_000_000),
            volume_total_bytes: Some(500_000_000_000),
        });
        let _ = state.dispatch(Action::OpenHistory);
        let _ = state.dispatch(Action::HistoryOverviewLoaded(Box::new(
            sample_history_overview(),
        )));
        settle_history_preview(&mut state);
        state
    }

    fn build_history_timeline_scenario(theme: ThemeMode) -> ViewModel {
        let mut state = base_history_state(theme);
        settle_history_preview(&mut state);
        state.view_model()
    }

    fn build_history_branches_scenario() -> ViewModel {
        let mut state = base_history_state(ThemeMode::Dark);
        let _ = state.dispatch(Action::SetHistoryMode(HistoryMode::Branches));
        let _ = state.dispatch(Action::HistorySelectNote(6));
        settle_history_preview(&mut state);
        state.view_model()
    }

    fn build_history_compare_scenario() -> ViewModel {
        let mut state = base_history_state(ThemeMode::Dark);
        let _ = state.dispatch(Action::SetHistoryMode(HistoryMode::Compare));
        let _ = state.dispatch(Action::HistoryCompareStep {
            side: core_state::HistoryCompareSide::From,
            delta: -2,
        });
        let rows = sample_compare_rows();
        let counts = counts_from_rows(&rows);
        let Some(token) = state.history().map(|ui| ui.compare_token) else {
            return state.view_model();
        };
        let _ = state.dispatch(Action::HistoryCompareLoaded {
            token,
            from: 3,
            to: 5,
            rows,
            counts,
        });
        state.view_model()
    }

    fn build_history_restore_impact_scenario() -> ViewModel {
        let mut state = base_history_state(ThemeMode::Dark);
        let _ = state.dispatch(Action::HistorySelectNote(3));
        settle_history_preview(&mut state);
        let _ = state.dispatch(Action::HistoryRequestRestore { target: 3 });
        let rows = sample_compare_rows();
        let _ = state.dispatch(Action::HistoryRestorePlanReady(Box::new(
            HistoryRestorePlanView {
                plan_token: "gallery-preview".into(),
                selected_paths: Vec::new(),
                target: 3,
                target_title: "整理照片前".into(),
                target_time: "今天 14:00".into(),
                target_kind: HistoryNoteKind::RestorePoint,
                target_is_auto_point: false,
                rows,
                counts: HistoryChangeCounts {
                    added: 12,
                    removed: 8,
                    modified: 5,
                    renamed: 128,
                    bytes_added: 86_400_000,
                    bytes_removed: 12_000_000,
                },
                unchanged: 2_740,
                target_file_count: 3_286,
                target_bytes: 6_840_000_000,
                required_bytes: 86_400_000,
                available_bytes: Some(184_200_000_000),
                unknown_paths: Vec::new(),
                backup_dir: "D:/AppData/FolioTrail/recovery/gallery/backup".into(),
            },
        )));
        state.view_model()
    }

    fn build_history_recovery_scenario() -> ViewModel {
        let mut state = base_history_state(ThemeMode::Dark);
        let rows = sample_compare_rows().into_iter().take(4).collect();
        let _ = state.dispatch(Action::HistoryRecoveryViewLoaded(Box::new(
            HistoryRecoveryView {
                transaction_id: "4db3f5ea-restore".into(),
                kind: "restore".into(),
                phase: "recovery_required".into(),
                baseline_snapshot: 5,
                backup_dir: "…\\FolioTrail\\history\\8b54…\\recovery\\4db3f5ea\\backup".into(),
                changes: rows,
                retained: vec![
                    "ambiguous  ·  a.txt".into(),
                    "backed_up  ·  旧版预算.xlsx".into(),
                ],
                ambiguous: vec![
                    "a.txt contains data written after the crash; kept it and its original backup"
                        .into(),
                ],
                errors: Vec::new(),
            },
        )));
        state.view_model()
    }

    fn build_history_gc_forget_scenario() -> ViewModel {
        let mut state = base_history_state(ThemeMode::Dark);
        let _ = state.dispatch(Action::HistoryRequestGc);
        let _ = state.dispatch(Action::HistoryGcPlanReady(Box::new(HistoryGcPlanView {
            reclaimable_bytes: 12_845_056,
            snapshots: 4,
            trees: 3,
            blobs: 5,
            cleared_undo_links: 2,
            forget_undo_links: true,
        })));
        state.view_model()
    }

    fn build_history_git_readonly_scenario() -> ViewModel {
        let mut state = base_history_state(ThemeMode::Dark);
        let _ = state.dispatch(Action::HistoryGitProbeFinished {
            summary: Some(Box::new(HistoryGitSummary {
                branch: Some("main".into()),
                head_short: "9f2c1ab4".into(),
                staged: 2,
                unstaged: 1,
                untracked: 1,
                conflicted: 0,
                recent: vec![HistoryGitCommitView {
                    id_short: "9f2c1ab4".into(),
                    summary: "整理夏日旅行照片".into(),
                }],
            })),
            error: None,
        });
        state.view_model()
    }

    fn build_history_tutorial_scenario() -> ViewModel {
        let mut state = base_history_state(ThemeMode::Dark);
        let _ = state.dispatch(Action::HistoryTutorialStart);
        let _ = state.dispatch(Action::HistoryTutorialAdvance);
        state.view_model()
    }

    fn build_history_graph_controls_scenario() -> ViewModel {
        let mut state = base_history_state(ThemeMode::Dark);
        let _ = state.dispatch(Action::SetHistoryMode(HistoryMode::Branches));
        let _ = state.dispatch(Action::HistoryGraphZoom { delta: 0.15 });
        let _ = state.dispatch(Action::HistorySelectNote(6));
        settle_history_preview(&mut state);
        state.view_model()
    }
}
