//! Window-Destroy System Tray Shell (`auraforge-app::tray_shell`):
//! - Owns the `winit 0.30` `ApplicationHandler` event loop directly (NOT `eframe::run_native`).
//! - When closed/minimized to tray while gaming, physically drops `GuiWindowHost` (`HWND` + OpenGL
//!   context = `None`) so GPU VRAM drops to **0 MB** and RAM stays in single-digit MBs.
//! - Uses `EventLoopProxy<TrayAction>` so tray clicks wake `ControlFlow::Wait` immediately.

use std::num::NonZeroU32;

use auraforge_engine::EngineSupervisor;
use egui_glow::Painter;
use glutin::config::ConfigTemplateBuilder;
use glutin::context::{ContextAttributesBuilder, PossiblyCurrentContext};
use glutin::display::GetGlDisplay;
use glutin::prelude::*;
use glutin::surface::{Surface, WindowSurface};
use glutin_winit::DisplayBuilder;
use raw_window_handle::HasWindowHandle;
use tray_icon::menu::{Menu, MenuEvent, MenuItem};
use tray_icon::{TrayIcon, TrayIconBuilder};
use winit::application::ApplicationHandler;
use winit::event::WindowEvent;
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop};
use winit::window::{Window, WindowId};

use crate::gui::{render_workspace_ui, AppUiState};
use crate::theme::{apply_unslop_style, build_palette, install_fonts, UiThemeConfig};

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
}

impl GuiWindowHost {
    fn create(event_loop: &ActiveEventLoop, theme_cfg: &UiThemeConfig) -> Result<Self, String> {
        let attrs = Window::default_attributes()
            .with_title("AURAForge v3.0 — Gamepad Lab & DSX Engine")
            .with_inner_size(winit::dpi::LogicalSize::new(1240.0, 800.0))
            .with_min_inner_size(winit::dpi::LogicalSize::new(1120.0, 740.0));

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
        // FIX #17: Load native Windows Segoe UI + Cascadia/Consolas on top of default_fonts.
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
        apply_unslop_style(&egui_ctx, theme_cfg);

        Ok(Self {
            window,
            gl_context,
            gl_surface,
            egui_ctx,
            egui_winit,
            painter,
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

        let mut full_output = self.egui_ctx.run_ui(raw_input, |root_ui| {
            let pal = apply_unslop_style(root_ui.ctx(), theme_cfg);
            let res = render_workspace_ui(root_ui, pal, &snap, supervisor, ui_state, theme_cfg);
            close_to_tray_clicked = res.close_to_tray_requested;
            theme_changed = res.theme_changed;
        });

        if theme_changed {
            theme_cfg.save(&auraforge_engine::profiles::get_appdata_auraforge_dir());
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
}

impl ApplicationHandler<TrayAction> for AuraForgeApp {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.gui.is_none() && !self.start_minimized_to_tray {
            if let Ok(host) = GuiWindowHost::create(event_loop, &self.theme_cfg) {
                self.gui = Some(host);
            }
        }
        self.start_minimized_to_tray = false;
    }

    fn user_event(&mut self, event_loop: &ActiveEventLoop, event: TrayAction) {
        match event {
            TrayAction::OpenWindow => {
                if self.gui.is_none() {
                    if let Ok(host) = GuiWindowHost::create(event_loop, &self.theme_cfg) {
                        host.window.request_redraw();
                        self.gui = Some(host);
                    }
                } else if let Some(host) = self.gui.as_ref() {
                    host.window.focus_window();
                }
            }
            TrayAction::QuitApp => {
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

        let _ = host.egui_winit.on_window_event(&host.window, &event);

        match event {
            WindowEvent::Resized(sz) => {
                host.resize(sz.width, sz.height);
                host.window.request_redraw();
            }
            WindowEvent::CloseRequested => {
                self.gui = None;
                event_loop.set_control_flow(ControlFlow::Wait);
            }
            WindowEvent::RedrawRequested => {
                let close_tray =
                    host.render_frame(&self.supervisor, &mut self.ui_state, &mut self.theme_cfg);
                if close_tray {
                    self.gui = None;
                    event_loop.set_control_flow(ControlFlow::Wait);
                } else {
                    event_loop.set_control_flow(ControlFlow::Poll);
                    host.window.request_redraw();
                }
            }
            _ => {}
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        if let Some(host) = self.gui.as_ref() {
            host.window.request_redraw();
            event_loop.set_control_flow(ControlFlow::Poll);
        } else {
            event_loop.set_control_flow(ControlFlow::Wait);
        }
    }
}

fn build_tray_rgba_icon() -> tray_icon::Icon {
    let size = 32u32;
    let mut rgba = vec![0u8; (size * size * 4) as usize];
    for y in 0..size {
        for x in 0..size {
            let idx = ((y * size + x) * 4) as usize;
            let border = x < 2 || x >= size - 2 || y < 2 || y >= size - 2;
            let cross = (x as i32 - 16).abs() < 2 || (y as i32 - 16).abs() < 2;
            if border || cross {
                rgba[idx] = 37;
                rgba[idx + 1] = 99;
                rgba[idx + 2] = 235;
                rgba[idx + 3] = 255;
            } else {
                rgba[idx] = 18;
                rgba[idx + 1] = 18;
                rgba[idx + 2] = 20;
                rgba[idx + 3] = 255;
            }
        }
    }
    tray_icon::Icon::from_rgba(rgba, size, size).expect("tray icon rgba")
}

pub fn run_tray_app(start_tray: bool) -> Result<(), String> {
    let appdata_dir = auraforge_engine::profiles::get_appdata_auraforge_dir();
    let theme_cfg = UiThemeConfig::load(&appdata_dir);

    let event_loop = EventLoop::<TrayAction>::with_user_event()
        .build()
        .map_err(|e| format!("EventLoop::build failed: {e}"))?;
    event_loop.set_control_flow(if start_tray {
        ControlFlow::Wait
    } else {
        ControlFlow::Poll
    });
    let proxy = event_loop.create_proxy();

    let menu = Menu::new();
    let open_item = MenuItem::new("Open AURAForge", true, None);
    let quit_item = MenuItem::new("Quit AURAForge", true, None);
    let open_id = open_item.id().clone();
    let quit_id = quit_item.id().clone();
    let _ = menu.append(&open_item);
    let _ = menu.append(&quit_item);

    MenuEvent::set_event_handler(Some(move |ev: MenuEvent| {
        if ev.id == open_id {
            let _ = proxy.send_event(TrayAction::OpenWindow);
        } else if ev.id == quit_id {
            let _ = proxy.send_event(TrayAction::QuitApp);
        }
    }));

    let tray = TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_tooltip("AURAForge v3.0 (Click to Open or Quit)")
        .with_icon(build_tray_rgba_icon())
        .build()
        .ok();

    let mut app = AuraForgeApp {
        supervisor: EngineSupervisor::start_default(),
        theme_cfg,
        ui_state: AppUiState::default(),
        gui: None,
        _tray: tray,
        start_minimized_to_tray: start_tray,
    };

    event_loop
        .run_app(&mut app)
        .map_err(|e| format!("run_app error: {e}"))
}