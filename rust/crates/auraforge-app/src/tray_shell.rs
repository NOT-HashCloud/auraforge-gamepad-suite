//! DirectX 12 Window-Destroy System Tray Shell (`auraforge-app::tray_shell`):
//! - Renders egui via `egui-wgpu` (`wgpu` DX12 backend, Vulkan fallback) with synchronous
//!   DXGI swapchain resizing so live border dragging stays crisp and tear-free (#61).
//! - Requests `PowerPreference::LowPower` so hybrid laptops stay on the integrated GPU.
//! - Attaches the supersampled AURAForge icon to the Win32 Window, Taskbar, Alt+Tab, and System Tray.
//! - Syncs the native Windows 11 DWM titlebar color & dark mode seamlessly with the active surface theme.
//! - Caps active UI rendering at 60 FPS (`WaitUntil(16ms)`) and drops `HWND` + DX12 `Device`/`Surface`
//!   completely (`0 MB VRAM`) when closed/hidden to tray while gaming.

use std::ffi::c_void;
use std::future::Future;
use std::pin::pin;
use std::ptr::null;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};
use std::thread::{self, JoinHandle, Thread};
use std::time::{Duration, Instant};

use auraforge_engine::supervisor::EngineCommand;
use auraforge_engine::EngineSupervisor;
use egui_wgpu::wgpu;
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use tray_icon::menu::{Menu, MenuEvent, MenuItem};
use tray_icon::{
    MouseButton as TrayMouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
};
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::window::{Window, WindowId};

use crate::battery_alerts::{
    format_tray_tooltip, send_windows_low_battery_notification, BatteryAlertMonitor,
};
use crate::gui::{
    open_modal_profile_export_dialog, open_modal_profile_import_dialog, render_workspace_ui,
    AppUiState,
};
use crate::icon::{build_tray_icon, build_winit_window_icon};
use crate::theme::{apply_unslop_style, build_palette, install_fonts, Palette, UiThemeConfig};

#[link(name = "dwmapi")]
extern "system" {
    fn DwmSetWindowAttribute(
        hwnd: *mut c_void,
        dw_attribute: u32,
        pv_attribute: *const c_void,
        cb_attribute: u32,
    ) -> i32;
}

#[link(name = "kernel32")]
extern "system" {
    fn CreateMutexW(
        lp_mutex_attributes: *const c_void,
        b_initial_owner: i32,
        lp_name: *const u16,
    ) -> *mut c_void;
    fn CreateEventW(
        lp_event_attributes: *const c_void,
        b_manual_reset: i32,
        b_initial_state: i32,
        lp_name: *const u16,
    ) -> *mut c_void;
    fn OpenEventW(dw_desired_access: u32, b_inherit_handle: i32, lp_name: *const u16)
        -> *mut c_void;
    fn SetEvent(h_event: *mut c_void) -> i32;
    fn WaitForSingleObject(h_handle: *mut c_void, dw_milliseconds: u32) -> u32;
    fn CloseHandle(h_object: *mut c_void) -> i32;
    fn GetLastError() -> u32;
}

const ERROR_ALREADY_EXISTS_CODE: u32 = 183;
const EVENT_MODIFY_STATE_ACCESS: u32 = 0x0002;

fn wide_z(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

struct ThreadParkWaker(Thread);

impl Wake for ThreadParkWaker {
    fn wake(self: Arc<Self>) {
        self.0.unpark();
    }

    fn wake_by_ref(self: &Arc<Self>) {
        self.0.unpark();
    }
}

fn block_on<F: Future>(fut: F) -> F::Output {
    let waker = Waker::from(Arc::new(ThreadParkWaker(thread::current())));
    let mut cx = Context::from_waker(&waker);
    let mut fut = pin!(fut);
    loop {
        match fut.as_mut().poll(&mut cx) {
            Poll::Ready(out) => return out,
            Poll::Pending => thread::park(),
        }
    }
}

// FIX #22: Single-instance mutex & wake event so a 2nd launch opens the running tray app
// instead of touching hidhide_state.json or uncloaking active controllers.
struct SingleInstanceGuard {
    mutex_handle: *mut c_void,
    wake_event: *mut c_void,
    running: Arc<AtomicBool>,
    listener: Option<JoinHandle<()>>,
}

impl SingleInstanceGuard {
    fn acquire_or_wake_existing() -> Option<Self> {
        let mutex_name = wide_z("Local\\AURAForge_SingleInstance_v3");
        let wake_name = wide_z("Local\\AURAForge_WakeEvent_v3");
        let h_mutex = unsafe { CreateMutexW(null(), 0, mutex_name.as_ptr()) };
        if h_mutex.is_null() {
            return None;
        }
        let err = unsafe { GetLastError() };
        if err == ERROR_ALREADY_EXISTS_CODE {
            let h_wake =
                unsafe { OpenEventW(EVENT_MODIFY_STATE_ACCESS, 0, wake_name.as_ptr()) };
            if !h_wake.is_null() {
                unsafe {
                    let _ = SetEvent(h_wake);
                    let _ = CloseHandle(h_wake);
                }
            }
            unsafe {
                let _ = CloseHandle(h_mutex);
            }
            return None;
        }

        let h_wake = unsafe { CreateEventW(null(), 0, 0, wake_name.as_ptr()) };
        Some(Self {
            mutex_handle: h_mutex,
            wake_event: h_wake,
            running: Arc::new(AtomicBool::new(true)),
            listener: None,
        })
    }

    fn start_wake_listener(&mut self, proxy: EventLoopProxy<TrayAction>) {
        if self.wake_event.is_null() {
            return;
        }
        let wake_addr = self.wake_event as usize;
        let run_flag = Arc::clone(&self.running);
        self.listener = Some(thread::spawn(move || {
            let h = wake_addr as *mut c_void;
            while run_flag.load(Ordering::Relaxed) {
                let rc = unsafe { WaitForSingleObject(h, 250) };
                if rc == 0 && run_flag.load(Ordering::Relaxed) {
                    let _ = proxy.send_event(TrayAction::OpenWindow);
                }
            }
        }));
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        self.running.store(false, Ordering::SeqCst);
        if !self.wake_event.is_null() {
            unsafe {
                let _ = SetEvent(self.wake_event);
            }
        }
        if let Some(jh) = self.listener.take() {
            let _ = jh.join();
        }
        unsafe {
            if !self.wake_event.is_null() {
                let _ = CloseHandle(self.wake_event);
            }
            if !self.mutex_handle.is_null() {
                let _ = CloseHandle(self.mutex_handle);
            }
        }
    }
}

fn extract_win32_hwnd(window: &Window) -> *mut c_void {
    let Ok(handle) = window.window_handle() else {
        return std::ptr::null_mut();
    };
    match handle.as_raw() {
        RawWindowHandle::Win32(win_h) => win_h.hwnd.get() as *mut c_void,
        _ => std::ptr::null_mut(),
    }
}

fn apply_win11_titlebar_style(window: &Window, theme_cfg: &UiThemeConfig) {
    let Ok(handle) = window.window_handle() else {
        return;
    };
    let RawWindowHandle::Win32(win_h) = handle.as_raw() else {
        return;
    };
    let hwnd = win_h.hwnd.get() as *mut c_void;
    let pal = build_palette(theme_cfg);
    let dark_mode: i32 = if pal.is_light { 0 } else { 1 };
    // Win32 COLORREF is 0x00BBGGRR
    let caption_color: u32 =
        (pal.sidebar.r() as u32) | ((pal.sidebar.g() as u32) << 8) | ((pal.sidebar.b() as u32) << 16);

    unsafe {
        // DWMWA_USE_IMMERSIVE_DARK_MODE (20) & DWMWA_CAPTION_COLOR (35) on Windows 11
        let _ = DwmSetWindowAttribute(
            hwnd,
            20,
            (&dark_mode as *const i32) as *const c_void,
            std::mem::size_of::<i32>() as u32,
        );
        let _ = DwmSetWindowAttribute(
            hwnd,
            35,
            (&caption_color as *const u32) as *const c_void,
            std::mem::size_of::<u32>() as u32,
        );
    }
}

fn srgb_u8_to_linear_f64(c: u8) -> f64 {
    let s = (c as f64) / 255.0;
    if s <= 0.04045 {
        s / 12.92
    } else {
        ((s + 0.055) / 1.055).powf(2.4)
    }
}

#[derive(Debug, Clone, Copy)]
enum TrayAction {
    OpenWindow,
    QuitApp,
}

// Field drop order: renderer -> surface -> queue -> device -> instance -> window (0 MB VRAM on tray hide).
pub struct GuiWindowHost {
    renderer: egui_wgpu::Renderer,
    surface: wgpu::Surface<'static>,
    surface_config: wgpu::SurfaceConfiguration,
    queue: wgpu::Queue,
    device: wgpu::Device,
    _instance: wgpu::Instance,
    pub window: Arc<Window>,
    pub egui_ctx: egui::Context,
    egui_winit: egui_winit::State,
    cached_pal: Palette,
    surface_dirty: bool,
    last_rendered_size: (u32, u32),
}

impl GuiWindowHost {
    fn create(event_loop: &ActiveEventLoop, theme_cfg: &UiThemeConfig) -> Result<Self, String> {
        let mut attrs = Window::default_attributes()
            .with_title("AURAForge")
            .with_inner_size(winit::dpi::LogicalSize::new(1240.0, 800.0))
            .with_min_inner_size(winit::dpi::LogicalSize::new(1060.0, 680.0));
        if let Some(ico) = build_winit_window_icon() {
            attrs = attrs.with_window_icon(Some(ico));
        }

        let window = Arc::new(
            event_loop
                .create_window(attrs)
                .map_err(|e| format!("create_window failed: {e}"))?,
        );
        apply_win11_titlebar_style(&window, theme_cfg);

        // FIX #61: Prefer DirectX 12 on Windows 11 for synchronous DXGI swapchain resizing.
        let mut instance_desc = wgpu::InstanceDescriptor::new_with_display_handle(Box::new(
            event_loop.owned_display_handle(),
        ));
        instance_desc.backends = wgpu::Backends::DX12 | wgpu::Backends::VULKAN;
        let instance = wgpu::Instance::new(instance_desc);

        let surface = instance
            .create_surface(Arc::clone(&window))
            .map_err(|e| format!("wgpu create_surface failed: {e}"))?;

        let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::LowPower,
            compatible_surface: Some(&surface),
            ..Default::default()
        }))
        .or_else(|_| {
            block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
                power_preference: wgpu::PowerPreference::None,
                compatible_surface: Some(&surface),
                ..Default::default()
            }))
        })
        .map_err(|e| format!("wgpu request_adapter failed: {e}"))?;

        let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("auraforge-dx12-device"),
            required_features: wgpu::Features::empty(),
            required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
            memory_hints: wgpu::MemoryHints::MemoryUsage,
            ..Default::default()
        }))
        .map_err(|e| format!("wgpu request_device failed: {e}"))?;

        let caps = surface.get_capabilities(&adapter);
        let surface_format = egui_wgpu::preferred_framebuffer_format(&caps.formats)
            .map_err(|e| format!("preferred_framebuffer_format failed: {e}"))?;
        // Non-blocking DXGI Flip presentation prevents VSync stalls during live border drag,
        // while our event loop keeps steady-state UI capped at 60 FPS (16 ms).
        let present_mode = if caps.present_modes.contains(&wgpu::PresentMode::Mailbox) {
            wgpu::PresentMode::Mailbox
        } else if caps.present_modes.contains(&wgpu::PresentMode::Immediate) {
            wgpu::PresentMode::Immediate
        } else {
            wgpu::PresentMode::Fifo
        };
        let alpha_mode = if caps.alpha_modes.contains(&wgpu::CompositeAlphaMode::Opaque) {
            wgpu::CompositeAlphaMode::Opaque
        } else {
            caps.alpha_modes
                .first()
                .copied()
                .unwrap_or(wgpu::CompositeAlphaMode::Opaque)
        };

        let size = window.inner_size();
        let init_w = size.width.max(1);
        let init_h = size.height.max(1);
        let mut surface_config = surface
            .get_default_config(&adapter, init_w, init_h)
            .ok_or_else(|| "Surface is not supported by selected GPU adapter".to_string())?;
        surface_config.usage = wgpu::TextureUsages::RENDER_ATTACHMENT;
        surface_config.format = surface_format;
        surface_config.present_mode = present_mode;
        surface_config.desired_maximum_frame_latency = 1;
        surface_config.alpha_mode = alpha_mode;
        surface_config.view_formats = Vec::new();
        surface.configure(&device, &surface_config);

        let renderer = egui_wgpu::Renderer::new(
            &device,
            surface_format,
            egui_wgpu::RendererOptions {
                msaa_samples: 1,
                depth_stencil_format: None,
                dithering: false,
                ..Default::default()
            },
        );

        let egui_ctx = egui::Context::default();
        install_fonts(&egui_ctx);

        let viewport_id = egui_ctx.viewport_id();
        let egui_winit = egui_winit::State::new(
            egui_ctx.clone(),
            viewport_id,
            window.as_ref(),
            Some(window.scale_factor() as f32),
            None,
            None,
        );
        let cached_pal = apply_unslop_style(&egui_ctx, theme_cfg);

        Ok(Self {
            renderer,
            surface,
            surface_config,
            queue,
            device,
            _instance: instance,
            window,
            egui_ctx,
            egui_winit,
            cached_pal,
            surface_dirty: false,
            last_rendered_size: (init_w, init_h),
        })
    }

    fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        let max_dim = self.device.limits().max_texture_dimension_2d.max(1);
        let w = width.min(max_dim);
        let h = height.min(max_dim);
        if self.surface_config.width != w || self.surface_config.height != h || self.surface_dirty {
            self.surface_config.width = w;
            self.surface_config.height = h;
            self.surface.configure(&self.device, &self.surface_config);
            self.surface_dirty = false;
        }
    }

    fn render_frame(
        &mut self,
        supervisor: &EngineSupervisor,
        ui_state: &mut AppUiState,
        theme_cfg: &mut UiThemeConfig,
    ) -> bool {
        self.render_frame_at_size(supervisor, ui_state, theme_cfg, None)
    }

    fn render_frame_at_size(
        &mut self,
        supervisor: &EngineSupervisor,
        ui_state: &mut AppUiState,
        theme_cfg: &mut UiThemeConfig,
        explicit_size: Option<(u32, u32)>,
    ) -> bool {
        let (phys_w, phys_h) = explicit_size.unwrap_or_else(|| {
            let s = self.window.inner_size();
            (s.width, s.height)
        });
        if phys_w == 0 || phys_h == 0 {
            return false;
        }
        self.resize(phys_w, phys_h);

        let dims = [self.surface_config.width, self.surface_config.height];
        let mut raw_input = self.egui_winit.take_egui_input(self.window.as_ref());
        let win_ppp = self.window.scale_factor() as f32;
        raw_input.screen_rect = Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2((dims[0] as f32) / win_ppp, (dims[1] as f32) / win_ppp),
        ));

        let snap = supervisor.snapshot();
        let mut close_to_tray_clicked = false;
        let mut theme_changed = false;
        let mut pending_import_xml: Option<bool> = None;

        let pal = self.cached_pal;
        let mut full_output = self.egui_ctx.run_ui(raw_input, |root_ui| {
            let res = render_workspace_ui(root_ui, pal, &snap, supervisor, ui_state, theme_cfg);
            close_to_tray_clicked = res.close_to_tray_requested;
            theme_changed = res.theme_changed;
            pending_import_xml = res.pending_profile_import_xml;
        });

        if theme_changed {
            self.cached_pal = apply_unslop_style(&self.egui_ctx, theme_cfg);
            theme_cfg.save(&auraforge_engine::profiles::get_appdata_auraforge_dir());
            apply_win11_titlebar_style(&self.window, theme_cfg);
        }

        self.egui_winit
            .handle_platform_output(self.window.as_ref(), full_output.platform_output);

        for (id, image_deltas) in &full_output.textures_delta.set {
            for image_delta in image_deltas {
                self.renderer
                    .update_texture(&self.device, &self.queue, *id, image_delta);
            }
        }

        let clipped = self
            .egui_ctx
            .tessellate(full_output.shapes, full_output.pixels_per_point);
        let screen_descriptor = egui_wgpu::ScreenDescriptor {
            size_in_pixels: dims,
            pixels_per_point: full_output.pixels_per_point,
        };

        let frame_opt = match self.surface.get_current_texture() {
            wgpu::CurrentSurfaceTexture::Success(tex) => Some(tex),
            wgpu::CurrentSurfaceTexture::Suboptimal(tex) => {
                self.surface_dirty = true;
                Some(tex)
            }
            wgpu::CurrentSurfaceTexture::Outdated | wgpu::CurrentSurfaceTexture::Lost => {
                self.surface.configure(&self.device, &self.surface_config);
                match self.surface.get_current_texture() {
                    wgpu::CurrentSurfaceTexture::Success(tex)
                    | wgpu::CurrentSurfaceTexture::Suboptimal(tex) => Some(tex),
                    _ => None,
                }
            }
            wgpu::CurrentSurfaceTexture::Timeout
            | wgpu::CurrentSurfaceTexture::Occluded
            | wgpu::CurrentSurfaceTexture::Validation => None,
        };

        if let Some(frame) = frame_opt {
            let canvas = self.cached_pal.canvas;
            let clear_color = if self.surface_config.format.is_srgb() {
                wgpu::Color {
                    r: srgb_u8_to_linear_f64(canvas.r()),
                    g: srgb_u8_to_linear_f64(canvas.g()),
                    b: srgb_u8_to_linear_f64(canvas.b()),
                    a: 1.0,
                }
            } else {
                wgpu::Color {
                    r: (canvas.r() as f64) / 255.0,
                    g: (canvas.g() as f64) / 255.0,
                    b: (canvas.b() as f64) / 255.0,
                    a: 1.0,
                }
            };

            let mut encoder = self
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("auraforge-egui-encoder"),
                });
            let user_cmds = self.renderer.update_buffers(
                &self.device,
                &self.queue,
                &mut encoder,
                &clipped,
                &screen_descriptor,
            );

            let view = frame
                .texture
                .create_view(&wgpu::TextureViewDescriptor::default());
            {
                let rpass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: Some("auraforge-egui-pass"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: &view,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(clear_color),
                            store: wgpu::StoreOp::Store,
                        },
                        depth_slice: None,
                    })],
                    depth_stencil_attachment: None,
                    timestamp_writes: None,
                    occlusion_query_set: None,
                    multiview_mask: None,
                });
                let mut rpass = rpass.forget_lifetime();
                self.renderer
                    .render(&mut rpass, &clipped, &screen_descriptor);
            }

            self.queue
                .submit(user_cmds.into_iter().chain(std::iter::once(encoder.finish())));
            self.window.pre_present_notify();
            self.queue.present(frame);
            self.last_rendered_size = (dims[0], dims[1]);
        }

        for id in &full_output.textures_delta.free {
            self.renderer.free_texture(id);
        }
        full_output.textures_delta.clear();

        if self.surface_dirty {
            self.surface.configure(&self.device, &self.surface_config);
            self.surface_dirty = false;
        }

        if let Some(xml_mode) = pending_import_xml {
            let hwnd = extract_win32_hwnd(&self.window);
            if let Some(chosen) = open_modal_profile_import_dialog(hwnd, xml_mode) {
                supervisor.send_command(EngineCommand::ImportProfileFromPath(chosen));
            }
            self.window.focus_window();
            self.window.request_redraw();
        }

        if let Some(export_idx) = ui_state.pending_profile_export_idx.take() {
            if let Some(prof) = snap.profiles.get(export_idx) {
                let default_file =
                    auraforge_engine::profiles::sanitize_profile_filename(&prof.name);
                let hwnd = extract_win32_hwnd(&self.window);
                if let Some(chosen) = open_modal_profile_export_dialog(hwnd, &default_file) {
                    supervisor.send_command(EngineCommand::ExportProfileToPath {
                        profile_idx: export_idx,
                        path: chosen,
                    });
                }
                self.window.focus_window();
                self.window.request_redraw();
            }
        }

        close_to_tray_clicked
    }
}

const TRAY_BATTERY_POLL_MS: u64 = 2500;

struct AuraForgeApp {
    supervisor: EngineSupervisor,
    theme_cfg: UiThemeConfig,
    ui_state: AppUiState,
    gui: Option<GuiWindowHost>,
    tray: Option<TrayIcon>,
    battery_monitor: BatteryAlertMonitor,
    last_tray_tooltip: String,
    last_tray_poll: Instant,
    start_minimized_to_tray: bool,
    last_frame: Instant,
}

impl AuraForgeApp {
    // FIX #63: Keeps tray tooltip battery % live and fires <= 20% Windows alerts even in 0-VRAM tray mode.
    fn sync_tray_and_battery_alerts(&mut self) {
        let now = Instant::now();
        if now.duration_since(self.last_tray_poll) < Duration::from_millis(TRAY_BATTERY_POLL_MS) {
            return;
        }
        self.last_tray_poll = now;
        let snap = self.supervisor.snapshot();

        let next_tip = format_tray_tooltip(&snap, self.theme_cfg.low_battery_threshold_pct);
        if next_tip != self.last_tray_tooltip {
            if let Some(tray) = self.tray.as_ref() {
                let _ = tray.set_tooltip(Some(next_tip.as_str()));
            }
            self.last_tray_tooltip = next_tip;
        }

        let alerts = self.battery_monitor.evaluate(
            &snap,
            self.theme_cfg.low_battery_alerts_enabled,
            self.theme_cfg.low_battery_threshold_pct,
        );
        for alert in alerts {
            send_windows_low_battery_notification(&alert.controller_label, alert.battery_pct);
        }
    }
}

impl ApplicationHandler<TrayAction> for AuraForgeApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.gui.is_none() && !self.start_minimized_to_tray {
            if let Ok(host) = GuiWindowHost::create(event_loop, &self.theme_cfg) {
                self.supervisor.set_ui_visible(true);
                host.window.request_redraw();
                self.gui = Some(host);
            }
        } else if self.gui.is_none() {
            self.supervisor.set_ui_visible(false);
        }
        self.start_minimized_to_tray = false;
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: TrayAction) {
        match event {
            TrayAction::OpenWindow => {
                self.supervisor.set_ui_visible(true);
                if self.gui.is_none() {
                    if let Ok(host) = GuiWindowHost::create(event_loop, &self.theme_cfg) {
                        host.window.request_redraw();
                        self.gui = Some(host);
                    }
                } else if let Some(host) = self.gui.as_ref() {
                    // FIX #33: Restore minimized window when opened from tray or 2nd launch.
                    host.window.set_minimized(false);
                    host.window.set_visible(true);
                    host.window.focus_window();
                    host.window.request_redraw();
                }
            }
            TrayAction::QuitApp => {
                self.supervisor.set_ui_visible(false);
                self.gui = None;
                self.supervisor.shutdown();
                event_loop.exit();
            }
        }
    }

    fn window_event(
        &mut self,
        event_loop: &ActiveEventLoop,
        window_id: WindowId,
        event: WindowEvent,
    ) {
        let Some(host) = self.gui.as_mut() else {
            return;
        };
        if host.window.id() != window_id {
            return;
        }

        let is_resize = matches!(event, WindowEvent::Resized(_));
        let resp = host.egui_winit.on_window_event(host.window.as_ref(), &event);
        if resp.repaint && !is_resize {
            host.window.request_redraw();
        }

        match event {
            WindowEvent::Resized(sz) => {
                if sz.width > 0 && sz.height > 0 && host.window.is_minimized() != Some(true) {
                    host.resize(sz.width, sz.height);
                    if (sz.width, sz.height) != host.last_rendered_size {
                        self.last_frame = Instant::now();
                        // FIX #61: Synchronous DX12 swapchain resize + immediate frame present.
                        let _ = host.render_frame_at_size(
                            &self.supervisor,
                            &mut self.ui_state,
                            &mut self.theme_cfg,
                            Some((sz.width, sz.height)),
                        );
                    }
                }
            }
            WindowEvent::CloseRequested => {
                // Drop HWND & DX12 Device/Surface completely -> 0 MB VRAM while gaming in tray
                self.supervisor.set_ui_visible(false);
                self.gui = None;
                event_loop.set_control_flow(ControlFlow::WaitUntil(
                    Instant::now() + Duration::from_millis(TRAY_BATTERY_POLL_MS),
                ));
            }
            WindowEvent::RedrawRequested => {
                // FIX #33 & #54: Pause GPU redraws and 60 Hz UI snapshot clones while minimized.
                if host.window.is_minimized() == Some(true) {
                    self.supervisor.set_ui_visible(false);
                    event_loop.set_control_flow(ControlFlow::WaitUntil(
                        Instant::now() + Duration::from_millis(TRAY_BATTERY_POLL_MS),
                    ));
                    return;
                }
                self.supervisor.set_ui_visible(true);
                self.last_frame = Instant::now();
                let close_tray =
                    host.render_frame(&self.supervisor, &mut self.ui_state, &mut self.theme_cfg);
                if close_tray {
                    self.supervisor.set_ui_visible(false);
                    self.gui = None;
                    event_loop.set_control_flow(ControlFlow::WaitUntil(
                        Instant::now() + Duration::from_millis(TRAY_BATTERY_POLL_MS),
                    ));
                } else {
                    event_loop.set_control_flow(ControlFlow::WaitUntil(
                        self.last_frame + Duration::from_millis(16),
                    ));
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        self.sync_tray_and_battery_alerts();

        if let Some(host) = self.gui.as_ref() {
            if host.window.is_minimized() == Some(true) {
                event_loop.set_control_flow(ControlFlow::WaitUntil(
                    Instant::now() + Duration::from_millis(TRAY_BATTERY_POLL_MS),
                ));
                return;
            }
            let now = Instant::now();
            if now.duration_since(self.last_frame) >= Duration::from_millis(16) {
                host.window.request_redraw();
            }
            event_loop.set_control_flow(ControlFlow::WaitUntil(
                self.last_frame + Duration::from_millis(16),
            ));
        } else {
            event_loop.set_control_flow(ControlFlow::WaitUntil(
                Instant::now() + Duration::from_millis(TRAY_BATTERY_POLL_MS),
            ));
        }
    }
}

pub fn run_tray_app(start_tray: bool) -> Result<(), String> {
    // FIX #22: Acquire single-instance lock BEFORE starting EngineSupervisor / HidHide.
    let Some(mut instance_guard) = SingleInstanceGuard::acquire_or_wake_existing() else {
        return Ok(());
    };

    let appdata_dir = auraforge_engine::profiles::get_appdata_auraforge_dir();
    let theme_cfg = UiThemeConfig::load(&appdata_dir);

    let event_loop = EventLoop::<TrayAction>::with_user_event()
        .build()
        .map_err(|e| format!("EventLoop::build failed: {e}"))?;
    event_loop.set_control_flow(if start_tray {
        ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(TRAY_BATTERY_POLL_MS))
    } else {
        ControlFlow::WaitUntil(Instant::now() + Duration::from_millis(16))
    });
    let proxy = event_loop.create_proxy();
    instance_guard.start_wake_listener(proxy.clone());

    let menu = Menu::new();
    let open_item = MenuItem::new("Open AURAForge", true, None);
    let quit_item = MenuItem::new("Quit AURAForge", true, None);
    let open_id = open_item.id().clone();
    let quit_id = quit_item.id().clone();
    let _ = menu.append(&open_item);
    let _ = menu.append(&quit_item);

    let proxy_menu = proxy.clone();
    MenuEvent::set_event_handler(Some(move |ev: MenuEvent| {
        if ev.id == open_id {
            let _ = proxy_menu.send_event(TrayAction::OpenWindow);
        } else if ev.id == quit_id {
            let _ = proxy_menu.send_event(TrayAction::QuitApp);
        }
    }));

    // FIX #53: Left-click or double-click on tray icon immediately opens/restores AURAForge;
    // right-click opens the context menu.
    TrayIconEvent::set_event_handler(Some(move |ev: TrayIconEvent| match ev {
        TrayIconEvent::Click {
            button: TrayMouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        }
        | TrayIconEvent::DoubleClick {
            button: TrayMouseButton::Left,
            ..
        } => {
            let _ = proxy.send_event(TrayAction::OpenWindow);
        }
        _ => {}
    }));

    let tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .with_tooltip("AURAForge v3.0 (Left-click to Open, Right-click for Menu)")
        .with_icon(build_tray_icon())
        .build()
        .ok();

    let mut app = AuraForgeApp {
        supervisor: EngineSupervisor::start_default(),
        theme_cfg,
        ui_state: AppUiState::default(),
        gui: None,
        tray,
        battery_monitor: BatteryAlertMonitor::default(),
        last_tray_tooltip: String::new(),
        last_tray_poll: Instant::now() - Duration::from_secs(10),
        start_minimized_to_tray: start_tray,
        last_frame: Instant::now(),
    };

    event_loop
        .run_app(&mut app)
        .map_err(|e| format!("run_app error: {e}"))
}