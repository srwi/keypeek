use keypeek_core::Heatmap;
use keypeek_presentation::{add_phosphor_to_fonts, DesktopOverlayApp, OverlayHost, SettingsStore};
use keypeek_protocol::{DiscoveredDevice, UiWake};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

struct EframeHost<'a> {
    ctx: &'a egui::Context,
}

impl OverlayHost for EframeHost<'_> {
    fn set_passthrough(&mut self, enabled: bool) {
        self.ctx
            .send_viewport_cmd(egui::ViewportCommand::MousePassthrough(enabled));
    }

    fn request_close(&mut self) {
        self.ctx.send_viewport_cmd(egui::ViewportCommand::Close);
    }
}

struct EframeApp {
    app: DesktopOverlayApp,
    heatmap: Arc<Heatmap>,
    heatmap_path: Option<PathBuf>,
    editor_was_open: bool,
    _tray: super::tray::Tray,
    // Undecorated transparent windows don't reliably honor `with_maximized`, so we
    // size to the monitor explicitly once known. Linux never WM-maximizes at all,
    // since Mutter drops always-on-top on a maximized window.
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    sized_to_monitor: bool,
    // winit's always-on-top request is sent before the window is mapped, which
    // EWMH WMs like Mutter ignore, so re-assert it for a few frames after mapping.
    #[cfg(target_os = "linux")]
    x11_above_ticks: u32,
    // Windows can drop the overlay out of the topmost band, or cover it, while it
    // runs; this puts it back (see `keep_on_top`).
    #[cfg(target_os = "windows")]
    keep_on_top: Option<super::keep_on_top::KeepOnTop>,
}

impl eframe::App for EframeApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        self.app.clear_color().to_array()
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = ui.ctx().clone();

        // Re-assert always-on-top now that the window is mapped (see field docs).
        #[cfg(target_os = "linux")]
        if self.x11_above_ticks > 0 {
            self.x11_above_ticks -= 1;
            ctx.send_viewport_cmd(egui::ViewportCommand::Maximized(false));
            ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(
                egui::WindowLevel::AlwaysOnTop,
            ));
            ctx.request_repaint();
        }

        #[cfg(any(target_os = "macos", target_os = "linux"))]
        if !self.sized_to_monitor {
            if let Some(monitor_size) = ctx.input(|i| i.viewport().monitor_size) {
                ctx.send_viewport_cmd(egui::ViewportCommand::OuterPosition(egui::pos2(0.0, 0.0)));
                ctx.send_viewport_cmd(egui::ViewportCommand::InnerSize(monitor_size));
                self.sized_to_monitor = true;
            }
        }

        let mut host = EframeHost { ctx: &ctx };
        self.app.ui(&ctx, &mut host);

        let editor_open = self.app.editor.is_open();
        if self.heatmap.take_flush_now() {
            super::heatmap_file::flush_heatmap_now(&self.heatmap, self.heatmap_path.as_deref());
        } else if self.editor_was_open && !editor_open {
            super::heatmap_file::flush_heatmap_if_dirty(
                &self.heatmap,
                self.heatmap_path.as_deref(),
            );
        }
        self.editor_was_open = editor_open;

        #[cfg(target_os = "windows")]
        if let Some(keep_on_top) = &mut self.keep_on_top {
            keep_on_top.update(self.app.is_overlay_visible());
        }
    }
}

// Keep the overlay visible when switching Spaces or using fullscreen apps.
#[cfg(target_os = "macos")]
fn show_on_all_spaces(cc: &eframe::CreationContext<'_>) {
    use objc2_app_kit::{NSView, NSWindowCollectionBehavior};
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let Ok(handle) = cc.window_handle() else {
        return;
    };
    if let RawWindowHandle::AppKit(handle) = handle.as_raw() {
        let view = unsafe { handle.ns_view.cast::<NSView>().as_ref() };
        if let Some(window) = view.window() {
            window.setCollectionBehavior(
                NSWindowCollectionBehavior::CanJoinAllSpaces
                    | NSWindowCollectionBehavior::FullScreenAuxiliary,
            );
        }
    }
}

// DWM only composites a window's per-pixel alpha when asked to via
// `DwmEnableBlurBehindWindow`; otherwise the overlay can render opaque (black)
// on some systems. See https://github.com/srwi/keypeek/issues/16
#[cfg(target_os = "windows")]
fn enable_dwm_per_pixel_alpha(cc: &eframe::CreationContext<'_>) {
    use raw_window_handle::{HasWindowHandle, RawWindowHandle};
    use windows::core::BOOL;
    use windows::Win32::Foundation::HWND;
    use windows::Win32::Graphics::Dwm::{
        DwmEnableBlurBehindWindow, DWM_BB_BLURREGION, DWM_BB_ENABLE, DWM_BLURBEHIND,
    };
    use windows::Win32::Graphics::Gdi::{CreateRectRgn, DeleteObject, HGDIOBJ};

    let Ok(RawWindowHandle::Win32(handle)) = cc.window_handle().map(|h| h.as_raw()) else {
        return;
    };
    let hwnd = HWND(handle.hwnd.get() as *mut core::ffi::c_void);

    // A region covering the whole window makes DWM honor the window's alpha.
    let region = unsafe { CreateRectRgn(0, 0, -1, -1) };
    let blur_behind = DWM_BLURBEHIND {
        dwFlags: DWM_BB_ENABLE | DWM_BB_BLURREGION,
        fEnable: BOOL(1),
        hRgnBlur: region,
        ..Default::default()
    };
    unsafe {
        let _ = DwmEnableBlurBehindWindow(hwnd, &blur_behind);
        let _ = DeleteObject(HGDIOBJ(region.0));
    }
}

// `force_x11` (Linux only) makes winit use XWayland instead of native Wayland,
// since Mutter honors always-on-top for XWayland clients but not native ones.
pub fn run(
    settings_store: Arc<dyn SettingsStore>,
    devices: Vec<DiscoveredDevice>,
    heatmap: Arc<Heatmap>,
    heatmap_path: Option<PathBuf>,
    #[cfg_attr(not(target_os = "linux"), allow(unused_variables))] force_x11: bool,
) -> Result<(), eframe::Error> {
    #[cfg(target_os = "linux")]
    if force_x11 {
        match run_inner(
            settings_store.clone(),
            devices.clone(),
            Arc::clone(&heatmap),
            heatmap_path.clone(),
            true,
        ) {
            Ok(()) => return Ok(()),
            Err(e) => {
                eprintln!(
                    "KeyPeek: XWayland/X11 backend unavailable ({e}); \
                     retrying on Wayland (overlay will not stay always-on-top)."
                );
            }
        }
    }
    run_inner(settings_store, devices, heatmap, heatmap_path, false)
}

fn run_inner(
    settings_store: Arc<dyn SettingsStore>,
    devices: Vec<DiscoveredDevice>,
    heatmap: Arc<Heatmap>,
    heatmap_path: Option<PathBuf>,
    #[cfg_attr(not(target_os = "linux"), allow(unused_variables))] force_x11: bool,
) -> Result<(), eframe::Error> {
    #[allow(unused_mut)]
    let mut viewport = egui::ViewportBuilder::default()
        .with_decorations(false)
        .with_taskbar(false)
        .with_maximized(true)
        .with_transparent(true)
        .with_has_shadow(false)
        .with_always_on_top();

    #[cfg(target_os = "linux")]
    {
        viewport = viewport.with_window_type(egui::X11WindowType::Utility);
    }

    #[allow(unused_mut)]
    let mut options = eframe::NativeOptions {
        renderer: eframe::Renderer::Glow, // Glow is required for a transparent background (https://github.com/emilk/egui/issues/4451)
        viewport,
        ..Default::default()
    };

    // Hide from the macOS dock so the app only appears as a tray icon.
    #[cfg(target_os = "macos")]
    {
        options.event_loop_builder = Some(Box::new(|builder| {
            use winit::platform::macos::{ActivationPolicy, EventLoopBuilderExtMacOS};
            builder.with_activation_policy(ActivationPolicy::Accessory);
        }));
    }

    // Force XWayland so always-on-top is honored on GNOME (see `run`).
    #[cfg(target_os = "linux")]
    if force_x11 {
        options.event_loop_builder = Some(Box::new(|builder| {
            use winit::platform::x11::EventLoopBuilderExtX11;
            builder.with_x11();
        }));
    }

    eframe::run_native(
        "KeyPeek",
        options,
        Box::new(move |cc| {
            #[cfg(target_os = "macos")]
            show_on_all_spaces(cc);
            #[cfg(target_os = "windows")]
            enable_dwm_per_pixel_alpha(cc);
            #[cfg(target_os = "windows")]
            let keep_on_top = super::keep_on_top::KeepOnTop::new(cc);

            egui_extras::install_image_loaders(&cc.egui_ctx);

            let ctx = cc.egui_ctx.clone();
            let ui_wake = UiWake::new(Arc::new(move || ctx.request_repaint()));
            let settings_requested = Arc::new(AtomicBool::new(false));
            let tray_icon = super::tray::create_tray_icon(
                {
                    let settings_requested = settings_requested.clone();
                    let ui_wake = ui_wake.clone();
                    Arc::new(move || {
                        settings_requested.store(true, Ordering::Relaxed);
                        ui_wake.request_repaint();
                    })
                },
                {
                    let heatmap = Arc::clone(&heatmap);
                    let heatmap_path = heatmap_path.clone();
                    Arc::new(move || {
                        super::heatmap_file::flush_heatmap_if_dirty(
                            &heatmap,
                            heatmap_path.as_deref(),
                        );
                    })
                },
            );

            let mut fonts = egui::FontDefinitions::default();
            add_phosphor_to_fonts(&mut fonts);
            cc.egui_ctx.set_fonts(fonts);

            let app = DesktopOverlayApp::new(settings_requested, ui_wake, settings_store, devices)
                .with_heatmap(Some(Arc::clone(&heatmap)));
            Ok(Box::new(EframeApp {
                app,
                heatmap,
                heatmap_path,
                editor_was_open: false,
                _tray: tray_icon,
                #[cfg(any(target_os = "macos", target_os = "linux"))]
                sized_to_monitor: false,
                #[cfg(target_os = "linux")]
                x11_above_ticks: 10,
                #[cfg(target_os = "windows")]
                keep_on_top,
            }))
        }),
    )
}
