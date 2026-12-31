//! Window-Destroy System Tray Shell (`auraforge-app::tray_shell`):
//! - Attaches the supersampled AURAForge icon to the Win32 Window, Taskbar, Alt+Tab, and System Tray.
//! - Syncs the native Windows 11 DWM titlebar color & dark mode seamlessly with the active surface theme.
//! - Caps active UI rendering at 60 FPS (`WaitUntil(16ms)`) and drops `HWND` + OpenGL context
//!   completely (`0 MB VRAM`) when closed/hidden to tray while gaming.

use std::ffi::c_void;
use std::num::NonZeroU32;
use std::time::{Duration, Instant};

use auraforge_engine::EngineSupervisor;
use egui_glow::Painter;
use glutin::config::ConfigTemplateBuilder;
use glutin::context::{ContextAttributesBuilder, PossiblyCurrentContext};
use glutin::display::GetGlDisplay;
use glutin::prelude::*;
use glutin::surface::{Surface, WindowSurface};
use glutin_winit::DisplayBuilder;
use std::ptr::null;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread::{self, JoinHandle};

use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use tray_icon::menu::{Menu, MenuEvent, MenuItem};
use tray_icon::{
    MouseButton as TrayMouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent,
};
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::window::{Window, WindowId};

use crate::gui::{render_workspace_ui, AppUiState};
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

#[derive(Debug, Clone, Copy)]
enum TrayAction {
    OpenWindow,
    QuitApp,
}

pub struct GuiWindowHost {
    pub window: Window,
    gl_context: PossiblyCurrentContext,
    gl_surface: Surface<WindowSurface>,
    pub egui_ctx: egui::Context,
    egui_winit: egui_winit::State,
    painter: Painter,
    cached_pal: Palette,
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

        let template = ConfigTemplateBuilder::new().with_alpha_size(8);
        let (window, gl_config) = DisplayBuilder::new()
            .with_window_attributes(Some(attrs))
            .build(event_loop, template, |configs| {
                configs
                    .reduce(|accum, cfg| {
                        if cfg.num_samples() < accum.num_samples() {
                            cfg
                        } else {
                            accum
                        }
                    })
                    .unwrap()
            })
            .map_err(|e| format!("DisplayBuilder failed: {e}"))?;

        let window = window.ok_or_else(|| "Failed to create winit window".to_string())?;
        apply_win11_titlebar_style(&window, theme_cfg);

        let raw_handle = window
            .window_handle()
            .map_err(|e| format!("window_handle error: {e}"))?
            .as_raw();

        let gl_display = gl_config.display();
        let ctx_attrs = ContextAttributesBuilder::new().build(Some(raw_handle));
        let not_current = unsafe {
            gl_display
                .create_context(&gl_config, &ctx_attrs)
                .map_err(|e| format!("create_context failed: {e}"))?
        };

        let size = window.inner_size();
        let surf_attrs = glutin::surface::SurfaceAttributesBuilder::<WindowSurface>::new().build(
            raw_handle,
            NonZeroU32::new(size.width.max(1)).unwrap(),
            NonZeroU32::new(size.height.max(1)).unwrap(),
        );
        let gl_surface = unsafe {
            gl_display
                .create_window_surface(&gl_config, &surf_attrs)
                .map_err(|e| format!("create_window_surface failed: {e}"))?
        };
        let gl_context = not_current
            .make_current(&gl_surface)
            .map_err(|e| format!("make_current failed: {e}"))?;

        let gl = std::sync::Arc::new(unsafe {
            glow::Context::from_loader_function_cstr(|s| gl_display.get_proc_address(s))
        });

        let egui_ctx = egui::Context::default();
        install_fonts(&egui_ctx);

        let viewport_id = egui_ctx.viewport_id();
        let egui_winit = egui_winit::State::new(
            egui_ctx.clone(),
            viewport_id,
            &window,
            Some(window.scale_factor() as f32),
            None,
            None,
        );

        let painter = Painter::new(gl, "", None, false)
            .map_err(|e| format!("egui_glow Painter::new failed: {e}"))?;
        let _ = painter.max_texture_side();
        let cached_pal = apply_unslop_style(&egui_ctx, theme_cfg);

        Ok(Self {
            window,
            gl_context,
            gl_surface,
            egui_ctx,
            egui_winit,
            painter,
            cached_pal,
        })
    }

    fn resize(&mut self, width: u32, height: u32) {
        if width == 0 || height == 0 {
            return;
        }
        let _ = self.gl_context.make_current(&self.gl_surface);
        self.gl_surface.resize(
            &self.gl_context,
            NonZeroU32::new(width).unwrap(),
            NonZeroU32::new(height).unwrap(),
        );
    }

    fn render_frame(
        &mut self,
        supervisor: &EngineSupervisor,
        ui_state: &mut AppUiState,
        theme_cfg: &mut UiThemeConfig,
    ) -> bool {
        let _ = self.gl_context.make_current(&self.gl_surface);
        let raw_input = self.egui_winit.take_egui_input(&self.window);
        let snap = supervisor.snapshot();
        let mut close_to_tray_clicked = false;
        let mut theme_changed = false;

        let pal = self.cached_pal;
        let mut full_output = self.egui_ctx.run_ui(raw_input, |root_ui| {
            let res = render_workspace_ui(root_ui, pal, &snap, supervisor, ui_state, theme_cfg);
            close_to_tray_clicked = res.close_to_tray_requested;
            theme_changed = res.theme_changed;
        });

        if theme_changed {
            self.cached_pal = apply_unslop_style(&self.egui_ctx, theme_cfg);
            theme_cfg.save(&auraforge_engine::profiles::get_appdata_auraforge_dir());
            apply_win11_titlebar_style(&self.window, theme_cfg);
        }

        self.egui_winit
            .handle_platform_output(&self.window, full_output.platform_output);

        let clipped = self
            .egui_ctx
            .tessellate(full_output.shapes, full_output.pixels_per_point);
        let size = self.window.inner_size();
        let dims = [size.width.max(1), size.height.max(1)];
        let ppp = self.window.scale_factor() as f32;

        let canvas = build_palette(theme_cfg).canvas;
        let clear_rgba = [
            (canvas.r() as f32) / 255.0,
            (canvas.g() as f32) / 255.0,
            (canvas.b() as f32) / 255.0,
            1.0,
        ];
        self.painter.clear(dims, clear_rgba);
        self.painter
            .paint_and_update_textures(dims, ppp, &clipped, &mut full_output.textures_delta);
        let _ = self.gl_surface.swap_buffers(&self.gl_context);
        close_to_tray_clicked
    }
}

impl Drop for GuiWindowHost {
    fn drop(&mut self) {
        let _ = self.gl_context.make_current(&self.gl_surface);
        self.painter.destroy();
    }
}

struct AuraForgeApp {
    supervisor: EngineSupervisor,
    theme_cfg: UiThemeConfig,
    ui_state: AppUiState,
    gui: Option<GuiWindowHost>,
    _tray: Option<TrayIcon>,
    start_minimized_to_tray: bool,
    last_frame: Instant,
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

        let resp = host.egui_winit.on_window_event(&host.window, &event);
        if resp.repaint {
            host.window.request_redraw();
        }

        match event {
            WindowEvent::Resized(sz) => {
                host.resize(sz.width, sz.height);
                host.window.request_redraw();
            }
            WindowEvent::CloseRequested => {
                // Drop HWND & OpenGL context completely -> 0 MB VRAM while gaming in tray
                self.supervisor.set_ui_visible(false);
                self.gui = None;
                event_loop.set_control_flow(ControlFlow::Wait);
            }
            WindowEvent::RedrawRequested => {
                // FIX #33 & #54: Pause OpenGL redraws and 60 Hz UI snapshot clones while minimized.
                if host.window.is_minimized() == Some(true) {
                    self.supervisor.set_ui_visible(false);
                    event_loop.set_control_flow(ControlFlow::Wait);
                    return;
                }
                self.supervisor.set_ui_visible(true);
                self.last_frame = Instant::now();
                let close_tray =
                    host.render_frame(&self.supervisor, &mut self.ui_state, &mut self.theme_cfg);
                if close_tray {
                    self.supervisor.set_ui_visible(false);
                    self.gui = None;
                    event_loop.set_control_flow(ControlFlow::Wait);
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
        if let Some(host) = self.gui.as_ref() {
            if host.window.is_minimized() == Some(true) {
                event_loop.set_control_flow(ControlFlow::Wait);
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
            event_loop.set_control_flow(ControlFlow::Wait);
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
        ControlFlow::Wait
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
        _tray: tray,
        start_minimized_to_tray: start_tray,
        last_frame: Instant::now(),
    };

    event_loop
        .run_app(&mut app)
        .map_err(|e| format!("run_app error: {e}"))
}