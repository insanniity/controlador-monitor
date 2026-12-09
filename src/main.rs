#![cfg_attr(not(test), windows_subsystem = "windows")]

mod audio;
mod display;
mod presets;
mod system;
mod tray;

use serde::{Deserialize, Serialize};
use std::time::{Duration, Instant};
use tao::dpi::{LogicalSize, PhysicalPosition};
use tao::event::{Event, WindowEvent};
use tao::event_loop::{ControlFlow, EventLoopBuilder};
use tao::platform::windows::{WindowBuilderExtWindows, WindowExtWindows};
use tao::window::{Icon as WindowIcon, Window, WindowBuilder};
use tray_icon::menu::MenuEvent;
use tray_icon::{MouseButton, MouseButtonState, TrayIconEvent};
use windows::Win32::Foundation::{
    GetLastError, ERROR_ALREADY_EXISTS, HANDLE, HWND, RECT, WAIT_OBJECT_0,
};
use windows::Win32::Graphics::Dwm::{
    DwmSetWindowAttribute, DWMWA_USE_IMMERSIVE_DARK_MODE, DWMWA_WINDOW_CORNER_PREFERENCE,
    DWMWCP_ROUND,
};
use windows::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
use windows::Win32::System::Threading::{
    CreateEventW, CreateMutexW, OpenEventW, SetEvent, WaitForSingleObject, EVENT_MODIFY_STATE,
    INFINITE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    SetForegroundWindow, SystemParametersInfoW, SPI_GETWORKAREA, SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS,
};
use windows_core::w;
use wry::{WebContext, WebView, WebViewBuilder};

const FLYOUT_WIDTH: f64 = 430.0;
const FLYOUT_HEIGHT: f64 = 640.0;
const DESKTOP_WIDTH: f64 = 1080.0;
const DESKTOP_HEIGHT: f64 = 700.0;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WindowSource {
    Flyout,
    Desktop,
}

#[derive(Debug)]
enum AppEvent {
    TrayClick,
    ShowFlyout,
    MenuAction(String),
    IpcMessage { source: WindowSource, body: String },
}

#[derive(Debug, Deserialize)]
struct IpcCommand {
    action: String,
    #[serde(default)]
    payload: serde_json::Value,
}

#[derive(Debug, Serialize)]
struct FullStateMessage {
    #[serde(rename = "type")]
    kind: &'static str,
    display: display::DisplayState,
    audio: audio::AudioState,
    system: system::SystemState,
    presets: Vec<presets::SavedPreset>,
}

#[derive(Debug, Serialize)]
struct ToastMessage {
    #[serde(rename = "type")]
    kind: &'static str,
    message: String,
    error: bool,
}

#[derive(Debug, Serialize)]
struct PinnedMessage {
    #[serde(rename = "type")]
    kind: &'static str,
    pinned: bool,
}

fn ensure_single_instance() -> Option<HANDLE> {
    unsafe {
        let Ok(handle) = CreateMutexW(None, true, w!("Local\\ControladorMonitorSingleInstance")) else {
            return Some(HANDLE::default());
        };
        if GetLastError() == ERROR_ALREADY_EXISTS {
            if let Ok(ev) = OpenEventW(EVENT_MODIFY_STATE, false, w!("Local\\ControladorMonitorWakeEvent")) {
                let _ = SetEvent(ev);
            }
            return None;
        }
        Some(handle)
    }
}

fn spawn_wake_listener(proxy: tao::event_loop::EventLoopProxy<AppEvent>) {
    let wake_handle = unsafe {
        CreateEventW(None, false, false, w!("Local\\ControladorMonitorWakeEvent"))
            .ok()
            .map(|h| h.0 as usize)
    };
    if let Some(raw_handle) = wake_handle {
        std::thread::spawn(move || loop {
            let h = HANDLE(raw_handle as *mut _);
            let res = unsafe { WaitForSingleObject(h, INFINITE) };
            if res == WAIT_OBJECT_0 {
                let _ = proxy.send_event(AppEvent::ShowFlyout);
            } else {
                break;
            }
        });
    }
}

fn apply_dwm_styling(window: &Window, round_corners: bool) {
    let hwnd = HWND(window.hwnd() as *mut _);
    unsafe {
        let dark: i32 = 1;
        let _ = DwmSetWindowAttribute(
            hwnd,
            DWMWA_USE_IMMERSIVE_DARK_MODE,
            &dark as *const i32 as *const _,
            std::mem::size_of::<i32>() as u32,
        );
        if round_corners {
            let corner = DWMWCP_ROUND;
            let _ = DwmSetWindowAttribute(
                hwnd,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                &corner as *const _ as *const _,
                std::mem::size_of_val(&corner) as u32,
            );
        }
    }
}

fn get_work_area() -> Option<RECT> {
    let mut work_area = RECT::default();
    let ok = unsafe {
        SystemParametersInfoW(
            SPI_GETWORKAREA,
            0,
            Some(&mut work_area as *mut RECT as *mut _),
            SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
    };
    ok.ok().map(|_| work_area)
}

fn position_flyout_bottom_right(window: &Window) {
    let Some(work_area) = get_work_area() else {
        return;
    };
    let size = window.outer_size();
    let margin = 10i32;
    let max_h = (work_area.bottom - work_area.top - margin * 2).max(400);
    let target_h = (size.height as i32).min(max_h);
    if target_h < size.height as i32 {
        let scale = window.scale_factor();
        window.set_inner_size(LogicalSize::new(FLYOUT_WIDTH, (target_h as f64) / scale));
    }
    let final_size = window.outer_size();
    let x = work_area.right - (final_size.width as i32) - margin;
    let y = work_area.bottom - (final_size.height as i32) - margin;
    window.set_outer_position(PhysicalPosition::new(x.max(work_area.left), y.max(work_area.top)));
}

fn center_desktop_window(window: &Window) {
    let Some(work_area) = get_work_area() else {
        return;
    };
    let size = window.outer_size();
    let wa_w = work_area.right - work_area.left;
    let wa_h = work_area.bottom - work_area.top;
    let x = work_area.left + ((wa_w - size.width as i32) / 2).max(0);
    let y = work_area.top + ((wa_h - size.height as i32) / 2).max(0);
    window.set_outer_position(PhysicalPosition::new(x, y));
}

fn focus_window(window: &Window) {
    window.set_minimized(false);
    window.set_visible(true);
    window.set_focus();
    let hwnd = HWND(window.hwnd() as *mut _);
    unsafe {
        let _ = SetForegroundWindow(hwnd);
    }
}

fn show_flyout(window: &Window) {
    position_flyout_bottom_right(window);
    focus_window(window);
}

fn show_desktop(window: &Window, centered_once: &mut bool) {
    if !*centered_once {
        center_desktop_window(window);
        *centered_once = true;
    }
    focus_window(window);
}

fn send_to_webview<T: Serialize>(webview: &WebView, msg: &T) {
    if let Ok(json) = serde_json::to_string(msg) {
        let script = format!("window.__onRustMessage({});", json);
        let _ = webview.evaluate_script(&script);
    }
}

fn send_toast(webview: &WebView, message: &str, error: bool) {
    send_to_webview(
        webview,
        &ToastMessage {
            kind: "toast",
            message: message.to_string(),
            error,
        },
    );
}

fn build_full_state(toast_target: Option<&WebView>) -> FullStateMessage {
    let disp = display::get_display_state().unwrap_or_else(|e| {
        if let Some(wv) = toast_target {
            send_toast(wv, &format!("Erro ao ler monitores: {}", e), true);
        }
        display::DisplayState {
            monitors: Vec::new(),
            active_count: 0,
            topology_summary: "Erro ao consultar monitores".to_string(),
        }
    });
    let aud = audio::get_audio_state().unwrap_or_else(|e| {
        if let Some(wv) = toast_target {
            send_toast(wv, &format!("Erro ao ler áudio: {}", e), true);
        }
        audio::AudioState {
            outputs: Vec::new(),
            inputs: Vec::new(),
            default_output_id: None,
            default_input_id: None,
        }
    });
    let saved = presets::load_presets();
    let sys = system::get_system_state();

    FullStateMessage {
        kind: "state",
        display: disp,
        audio: aud,
        system: sys,
        presets: saved,
    }
}

fn push_state_both(
    flyout_wv: &WebView,
    desktop_wv: &WebView,
    toast_target: Option<&WebView>,
) {
    let msg = build_full_state(toast_target);
    send_to_webview(flyout_wv, &msg);
    send_to_webview(desktop_wv, &msg);
}

fn handle_cli_probe() -> bool {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--probe") {
        unsafe {
            let _ = AttachConsole(ATTACH_PARENT_PROCESS);
        }
        match display::get_display_state() {
            Ok(d) => println!("DISPLAYS: {}", serde_json::to_string_pretty(&d).unwrap()),
            Err(e) => eprintln!("DISPLAYS ERROR: {}", e),
        }
        match audio::get_audio_state() {
            Ok(a) => println!("AUDIO: {}", serde_json::to_string_pretty(&a).unwrap()),
            Err(e) => eprintln!("AUDIO ERROR: {}", e),
        }
        let sys = system::get_system_state();
        println!("SYSTEM: {}", serde_json::to_string_pretty(&sys).unwrap());
        return true;
    }
    false
}

fn main() {
    if handle_cli_probe() {
        return;
    }

    let Some(_instance_mutex) = ensure_single_instance() else {
        return;
    };

    let event_loop = EventLoopBuilder::<AppEvent>::with_user_event().build();
    let proxy = event_loop.create_proxy();
    spawn_wake_listener(proxy.clone());

    let tray_proxy = proxy.clone();
    TrayIconEvent::set_event_handler(Some(move |event: TrayIconEvent| {
        if let TrayIconEvent::Click {
            button: MouseButton::Left,
            button_state: MouseButtonState::Up,
            ..
        } = event
        {
            let _ = tray_proxy.send_event(AppEvent::TrayClick);
        }
    }));

    let menu_proxy = proxy.clone();
    MenuEvent::set_event_handler(Some(move |event: MenuEvent| {
        let _ = menu_proxy.send_event(AppEvent::MenuAction(event.id.0));
    }));

    let _tray_icon = match tray::create_tray_icon() {
        Ok(icon) => icon,
        Err(e) => {
            eprintln!("Erro ao criar ícone da bandeja: {}", e);
            return;
        }
    };

    // Shared WebView2 context in %LOCALAPPDATA%\controlador-monitor\webview2
    let data_dir = dirs::data_local_dir()
        .unwrap_or_else(std::env::temp_dir)
        .join("controlador-monitor")
        .join("webview2");
    let mut web_context = WebContext::new(Some(data_dir));

    // 1) Compact EarTrumpet-style tray flyout window
    let flyout_window = WindowBuilder::new()
        .with_title("Controlador Rápido")
        .with_inner_size(LogicalSize::new(FLYOUT_WIDTH, FLYOUT_HEIGHT))
        .with_decorations(false)
        .with_resizable(false)
        .with_always_on_top(true)
        .with_skip_taskbar(true)
        .with_visible(false)
        .build(&event_loop)
        .expect("Falha ao criar painel rápido");
    apply_dwm_styling(&flyout_window, true);
    let flyout_win_id = flyout_window.id();

    let flyout_ipc_proxy = proxy.clone();
    let flyout_webview = WebViewBuilder::with_web_context(&mut web_context)
        .with_html(include_str!("ui/index.html"))
        .with_ipc_handler(move |req| {
            let _ = flyout_ipc_proxy.send_event(AppEvent::IpcMessage {
                source: WindowSource::Flyout,
                body: req.body().to_string(),
            });
        })
        .build(&flyout_window)
        .expect("Falha ao inicializar WebView2 do painel rápido");

    // 2) Full Desktop Panel window (opened via right-click -> Abrir Painel Completo)
    let (rgba, iw, ih) = tray::build_tray_rgba();
    let win_icon = WindowIcon::from_rgba(rgba, iw, ih).ok();
    let desktop_window = WindowBuilder::new()
        .with_title("Controlador de Monitores & Áudio")
        .with_inner_size(LogicalSize::new(DESKTOP_WIDTH, DESKTOP_HEIGHT))
        .with_min_inner_size(LogicalSize::new(820.0, 540.0))
        .with_window_icon(win_icon)
        .with_decorations(true)
        .with_resizable(true)
        .with_visible(false)
        .build(&event_loop)
        .expect("Falha ao criar painel completo desktop");
    apply_dwm_styling(&desktop_window, false);
    let desktop_win_id = desktop_window.id();

    let desktop_ipc_proxy = proxy.clone();
    let desktop_webview = WebViewBuilder::with_web_context(&mut web_context)
        .with_html(include_str!("ui/desktop.html"))
        .with_ipc_handler(move |req| {
            let _ = desktop_ipc_proxy.send_event(AppEvent::IpcMessage {
                source: WindowSource::Desktop,
                body: req.body().to_string(),
            });
        })
        .build(&desktop_window)
        .expect("Falha ao inicializar WebView2 do painel completo");

    // Start silently in the system tray (no console, no window until user clicks tray icon)
    let mut flyout_visible = false;
    let mut desktop_centered = false;
    let mut is_pinned = false;
    let mut last_hide_at = Instant::now() - Duration::from_secs(10);
    let mut suppress_blur_until = Instant::now();

    event_loop.run(move |event, _, control_flow| {
        let _keep_tray = &_tray_icon;
        let _keep_mutex = &_instance_mutex;
        *control_flow = ControlFlow::Wait;

        match event {
            Event::UserEvent(AppEvent::ShowFlyout) => {
                suppress_blur_until = Instant::now() + Duration::from_millis(500);
                show_flyout(&flyout_window);
                flyout_visible = true;
                push_state_both(&flyout_webview, &desktop_webview, Some(&flyout_webview));
            }
            Event::UserEvent(AppEvent::TrayClick) => {
                if flyout_visible {
                    flyout_window.set_visible(false);
                    flyout_visible = false;
                    last_hide_at = Instant::now();
                } else if last_hide_at.elapsed() >= Duration::from_millis(260) {
                    suppress_blur_until = Instant::now() + Duration::from_millis(400);
                    show_flyout(&flyout_window);
                    flyout_visible = true;
                    push_state_both(&flyout_webview, &desktop_webview, Some(&flyout_webview));
                }
            }
            Event::UserEvent(AppEvent::MenuAction(id)) => match id.as_str() {
                tray::MENU_OPEN_DESKTOP => {
                    if flyout_visible {
                        flyout_window.set_visible(false);
                        flyout_visible = false;
                    }
                    show_desktop(&desktop_window, &mut desktop_centered);
                    push_state_both(&flyout_webview, &desktop_webview, Some(&desktop_webview));
                }
                tray::MENU_TOGGLE => {
                    suppress_blur_until = Instant::now() + Duration::from_millis(400);
                    show_flyout(&flyout_window);
                    flyout_visible = true;
                    push_state_both(&flyout_webview, &desktop_webview, Some(&flyout_webview));
                }
                tray::MENU_MODE_GAMING => {
                    let _ = system::apply_quick_mode("gaming");
                    push_state_both(&flyout_webview, &desktop_webview, None);
                }
                tray::MENU_MODE_WORK => {
                    let _ = system::apply_quick_mode("work");
                    push_state_both(&flyout_webview, &desktop_webview, None);
                }
                tray::MENU_EXTEND_ALL => {
                    suppress_blur_until = Instant::now() + Duration::from_millis(1200);
                    let _ = display::extend_all();
                    if flyout_visible {
                        position_flyout_bottom_right(&flyout_window);
                    }
                    push_state_both(&flyout_webview, &desktop_webview, None);
                }
                tray::MENU_DUPLICATE_ALL => {
                    suppress_blur_until = Instant::now() + Duration::from_millis(1200);
                    let _ = display::duplicate_all();
                    if flyout_visible {
                        position_flyout_bottom_right(&flyout_window);
                    }
                    push_state_both(&flyout_webview, &desktop_webview, None);
                }
                tray::MENU_QUIT => {
                    *control_flow = ControlFlow::Exit;
                }
                _ => {}
            },
            Event::UserEvent(AppEvent::IpcMessage { source, body }) => {
                let Ok(cmd) = serde_json::from_str::<IpcCommand>(&body) else {
                    return;
                };
                let active_wv = match source {
                    WindowSource::Flyout => &flyout_webview,
                    WindowSource::Desktop => &desktop_webview,
                };

                match cmd.action.as_str() {
                    "ready" | "refresh" => {
                        push_state_both(&flyout_webview, &desktop_webview, Some(active_wv));
                    }
                    "open_desktop" => {
                        if flyout_visible {
                            flyout_window.set_visible(false);
                            flyout_visible = false;
                            last_hide_at = Instant::now();
                        }
                        show_desktop(&desktop_window, &mut desktop_centered);
                        push_state_both(&flyout_webview, &desktop_webview, Some(&desktop_webview));
                    }
                    "hide" => match source {
                        WindowSource::Flyout => {
                            flyout_window.set_visible(false);
                            flyout_visible = false;
                            last_hide_at = Instant::now();
                        }
                        WindowSource::Desktop => {
                            desktop_window.set_visible(false);
                        }
                    },
                    "toggle_pin" => {
                        is_pinned = !is_pinned;
                        send_to_webview(
                            &flyout_webview,
                            &PinnedMessage {
                                kind: "pinned",
                                pinned: is_pinned,
                            },
                        );
                    }
                    "set_monitor_enabled" => {
                        let id = cmd.payload["id"].as_str().unwrap_or("");
                        let enabled = cmd.payload["enabled"].as_bool().unwrap_or(true);
                        suppress_blur_until = Instant::now() + Duration::from_millis(1500);
                        match display::set_monitor_enabled(id, enabled) {
                            Ok(_) => {
                                if flyout_visible {
                                    position_flyout_bottom_right(&flyout_window);
                                }
                                push_state_both(&flyout_webview, &desktop_webview, Some(active_wv));
                                send_toast(
                                    active_wv,
                                    if enabled { "Monitor ativado" } else { "Monitor desativado" },
                                    false,
                                );
                            }
                            Err(e) => {
                                push_state_both(&flyout_webview, &desktop_webview, Some(active_wv));
                                send_toast(active_wv, &e, true);
                            }
                        }
                    }
                    "set_primary_monitor" => {
                        let id = cmd.payload["id"].as_str().unwrap_or("");
                        suppress_blur_until = Instant::now() + Duration::from_millis(1500);
                        match display::set_primary_monitor(id) {
                            Ok(_) => {
                                if flyout_visible {
                                    position_flyout_bottom_right(&flyout_window);
                                }
                                push_state_both(&flyout_webview, &desktop_webview, Some(active_wv));
                                send_toast(active_wv, "Monitor principal atualizado", false);
                            }
                            Err(e) => {
                                push_state_both(&flyout_webview, &desktop_webview, Some(active_wv));
                                send_toast(active_wv, &e, true);
                            }
                        }
                    }
                    "move_monitor_order" => {
                        let id = cmd.payload["id"].as_str().unwrap_or("");
                        let move_left = cmd.payload["move_left"].as_bool().unwrap_or(true);
                        suppress_blur_until = Instant::now() + Duration::from_millis(1500);
                        match display::move_monitor_order(id, move_left) {
                            Ok(_) => {
                                if flyout_visible {
                                    position_flyout_bottom_right(&flyout_window);
                                }
                                push_state_both(&flyout_webview, &desktop_webview, Some(active_wv));
                                send_toast(active_wv, "Ordem dos monitores atualizada", false);
                            }
                            Err(e) => {
                                push_state_both(&flyout_webview, &desktop_webview, Some(active_wv));
                                send_toast(active_wv, &e, true);
                            }
                        }
                    }
                    "duplicate_monitor_with" => {
                        let id = cmd.payload["id"].as_str().unwrap_or("");
                        let host_id = cmd.payload["host_id"].as_str().unwrap_or("");
                        suppress_blur_until = Instant::now() + Duration::from_millis(1500);
                        match display::duplicate_monitor_with(id, host_id) {
                            Ok(_) => {
                                if flyout_visible {
                                    position_flyout_bottom_right(&flyout_window);
                                }
                                push_state_both(&flyout_webview, &desktop_webview, Some(active_wv));
                                send_toast(active_wv, "Monitores duplicados", false);
                            }
                            Err(e) => {
                                push_state_both(&flyout_webview, &desktop_webview, Some(active_wv));
                                send_toast(active_wv, &e, true);
                            }
                        }
                    }
                    "extend_monitor" => {
                        let id = cmd.payload["id"].as_str().unwrap_or("");
                        suppress_blur_until = Instant::now() + Duration::from_millis(1500);
                        match display::extend_monitor(id) {
                            Ok(_) => {
                                if flyout_visible {
                                    position_flyout_bottom_right(&flyout_window);
                                }
                                push_state_both(&flyout_webview, &desktop_webview, Some(active_wv));
                                send_toast(active_wv, "Monitor estendido", false);
                            }
                            Err(e) => {
                                push_state_both(&flyout_webview, &desktop_webview, Some(active_wv));
                                send_toast(active_wv, &e, true);
                            }
                        }
                    }
                    "extend_all" => {
                        suppress_blur_until = Instant::now() + Duration::from_millis(1500);
                        match display::extend_all() {
                            Ok(_) => {
                                if flyout_visible {
                                    position_flyout_bottom_right(&flyout_window);
                                }
                                push_state_both(&flyout_webview, &desktop_webview, Some(active_wv));
                                send_toast(active_wv, "Todos os monitores estendidos", false);
                            }
                            Err(e) => {
                                push_state_both(&flyout_webview, &desktop_webview, Some(active_wv));
                                send_toast(active_wv, &e, true);
                            }
                        }
                    }
                    "duplicate_all" => {
                        suppress_blur_until = Instant::now() + Duration::from_millis(1500);
                        match display::duplicate_all() {
                            Ok(_) => {
                                if flyout_visible {
                                    position_flyout_bottom_right(&flyout_window);
                                }
                                push_state_both(&flyout_webview, &desktop_webview, Some(active_wv));
                                send_toast(active_wv, "Todos os monitores duplicados", false);
                            }
                            Err(e) => {
                                push_state_both(&flyout_webview, &desktop_webview, Some(active_wv));
                                send_toast(active_wv, &e, true);
                            }
                        }
                    }
                    "solo_monitor" => {
                        let id = cmd.payload["id"].as_str().unwrap_or("");
                        suppress_blur_until = Instant::now() + Duration::from_millis(1500);
                        match display::solo_monitor(id) {
                            Ok(_) => {
                                if flyout_visible {
                                    position_flyout_bottom_right(&flyout_window);
                                }
                                push_state_both(&flyout_webview, &desktop_webview, Some(active_wv));
                                send_toast(active_wv, "Modo monitor exclusivo aplicado", false);
                            }
                            Err(e) => {
                                push_state_both(&flyout_webview, &desktop_webview, Some(active_wv));
                                send_toast(active_wv, &e, true);
                            }
                        }
                    }
                    "set_monitor_hz" => {
                        let id = cmd.payload["id"].as_str().unwrap_or("");
                        let hz = cmd.payload["hz"].as_u64().unwrap_or(60) as u32;
                        suppress_blur_until = Instant::now() + Duration::from_millis(1200);
                        match display::set_monitor_refresh_rate(id, hz) {
                            Ok(_) => {
                                push_state_both(&flyout_webview, &desktop_webview, Some(active_wv));
                                send_toast(active_wv, &format!("Taxa alterada para {} Hz", hz), false);
                            }
                            Err(e) => {
                                push_state_both(&flyout_webview, &desktop_webview, Some(active_wv));
                                send_toast(active_wv, &e, true);
                            }
                        }
                    }
                    "apply_quick_mode" => {
                        let mode = cmd.payload["mode"].as_str().unwrap_or("");
                        match system::apply_quick_mode(mode) {
                            Ok((_, msg)) => {
                                push_state_both(&flyout_webview, &desktop_webview, Some(active_wv));
                                send_toast(active_wv, &msg, false);
                            }
                            Err(e) => send_toast(active_wv, &e, true),
                        }
                    }
                    "set_power_plan" => {
                        let guid = cmd.payload["guid"].as_str().unwrap_or("");
                        match system::set_power_plan(guid) {
                            Ok(_) => {
                                push_state_both(&flyout_webview, &desktop_webview, Some(active_wv));
                                send_toast(active_wv, "Plano de energia alterado", false);
                            }
                            Err(e) => send_toast(active_wv, &e, true),
                        }
                    }
                    "set_mouse_accel" => {
                        let enabled = cmd.payload["enabled"].as_bool().unwrap_or(false);
                        match system::set_mouse_accel(enabled) {
                            Ok(_) => {
                                push_state_both(&flyout_webview, &desktop_webview, Some(active_wv));
                                send_toast(
                                    active_wv,
                                    if enabled {
                                        "Aceleração do mouse ativada"
                                    } else {
                                        "Aceleração desativada (Mira 1:1)"
                                    },
                                    false,
                                );
                            }
                            Err(e) => send_toast(active_wv, &e, true),
                        }
                    }
                    "set_mouse_speed" => {
                        let speed = cmd.payload["speed"].as_u64().unwrap_or(10) as u32;
                        match system::set_mouse_speed(speed) {
                            Ok(_) => {
                                push_state_both(&flyout_webview, &desktop_webview, Some(active_wv));
                            }
                            Err(e) => send_toast(active_wv, &e, true),
                        }
                    }
                    "set_game_mode" => {
                        let enabled = cmd.payload["enabled"].as_bool().unwrap_or(true);
                        match system::set_game_mode(enabled) {
                            Ok(_) => {
                                push_state_both(&flyout_webview, &desktop_webview, Some(active_wv));
                                send_toast(
                                    active_wv,
                                    if enabled {
                                        "Modo Jogo do Windows ativado"
                                    } else {
                                        "Modo Jogo do Windows desativado"
                                    },
                                    false,
                                );
                            }
                            Err(e) => send_toast(active_wv, &e, true),
                        }
                    }
                    "set_dnd_notifications" => {
                        let enabled = cmd.payload["enabled"].as_bool().unwrap_or(false);
                        match system::set_dnd_notifications(enabled) {
                            Ok(_) => {
                                push_state_both(&flyout_webview, &desktop_webview, Some(active_wv));
                                send_toast(
                                    active_wv,
                                    if enabled {
                                        "Não Perturbe ativado (notificações silenciadas)"
                                    } else {
                                        "Notificações reativadas"
                                    },
                                    false,
                                );
                            }
                            Err(e) => send_toast(active_wv, &e, true),
                        }
                    }
                    "set_dark_theme" => {
                        let dark = cmd.payload["dark"].as_bool().unwrap_or(true);
                        match system::set_dark_theme(dark) {
                            Ok(_) => {
                                push_state_both(&flyout_webview, &desktop_webview, Some(active_wv));
                                send_toast(
                                    active_wv,
                                    if dark {
                                        "Tema Escuro do Windows ativado"
                                    } else {
                                        "Tema Claro do Windows ativado"
                                    },
                                    false,
                                );
                            }
                            Err(e) => send_toast(active_wv, &e, true),
                        }
                    }
                    "set_keep_awake" => {
                        let enabled = cmd.payload["enabled"].as_bool().unwrap_or(false);
                        match system::set_keep_awake(enabled) {
                            Ok(_) => {
                                push_state_both(&flyout_webview, &desktop_webview, Some(active_wv));
                                send_toast(
                                    active_wv,
                                    if enabled {
                                        "Modo Cafeína ativado (tela não desligará)"
                                    } else {
                                        "Modo Cafeína desativado"
                                    },
                                    false,
                                );
                            }
                            Err(e) => send_toast(active_wv, &e, true),
                        }
                    }
                    "set_auto_start" => {
                        let enabled = cmd.payload["enabled"].as_bool().unwrap_or(false);
                        match system::set_auto_start(enabled) {
                            Ok(_) => {
                                push_state_both(&flyout_webview, &desktop_webview, Some(active_wv));
                                send_toast(
                                    active_wv,
                                    if enabled {
                                        "App configurado para iniciar com o Windows"
                                    } else {
                                        "Inicialização automática removida"
                                    },
                                    false,
                                );
                            }
                            Err(e) => send_toast(active_wv, &e, true),
                        }
                    }
                    "set_default_audio" => {
                        let id = cmd.payload["id"].as_str().unwrap_or("");
                        match audio::set_default_device(id) {
                            Ok(_) => {
                                push_state_both(&flyout_webview, &desktop_webview, Some(active_wv));
                                send_toast(active_wv, "Dispositivo de áudio padrão alterado", false);
                            }
                            Err(e) => send_toast(active_wv, &e, true),
                        }
                    }
                    "set_device_volume" => {
                        let id = cmd.payload["id"].as_str().unwrap_or("");
                        let vol = cmd.payload["volume"].as_u64().unwrap_or(50) as u32;
                        if let Err(e) = audio::set_device_volume(id, vol) {
                            send_toast(active_wv, &e, true);
                        }
                    }
                    "set_device_mute" => {
                        let id = cmd.payload["id"].as_str().unwrap_or("");
                        let muted = cmd.payload["muted"].as_bool().unwrap_or(false);
                        if let Err(e) = audio::set_device_mute(id, muted) {
                            send_toast(active_wv, &e, true);
                        }
                    }
                    "set_session_volume" => {
                        let dev_id = cmd.payload["device_id"].as_str().unwrap_or("");
                        let sess_id = cmd.payload["session_id"].as_str().unwrap_or("");
                        let vol = cmd.payload["volume"].as_u64().unwrap_or(100) as u32;
                        if let Err(e) = audio::set_session_volume(dev_id, sess_id, vol) {
                            send_toast(active_wv, &e, true);
                        }
                    }
                    "set_session_mute" => {
                        let dev_id = cmd.payload["device_id"].as_str().unwrap_or("");
                        let sess_id = cmd.payload["session_id"].as_str().unwrap_or("");
                        let muted = cmd.payload["muted"].as_bool().unwrap_or(false);
                        if let Err(e) = audio::set_session_mute(dev_id, sess_id, muted) {
                            send_toast(active_wv, &e, true);
                        }
                    }
                    "save_preset" => {
                        let name = cmd.payload["name"].as_str().unwrap_or("").trim();
                        if name.is_empty() {
                            return;
                        }
                        match (display::get_display_state(), audio::get_audio_state()) {
                            (Ok(disp), Ok(aud)) => {
                                let audio_dev = aud.outputs.iter().find(|d| d.is_default);
                                let sys = system::get_system_state();
                                let preset = presets::SavedPreset {
                                    id: presets::slug_id(name),
                                    name: name.to_string(),
                                    monitors: display::snapshot_preset_entries(&disp),
                                    audio_device_id: audio_dev.map(|d| d.id.clone()),
                                    audio_device_name: audio_dev.map(|d| d.short_name.clone()),
                                    system: Some(system::snapshot_system(&sys)),
                                    summary: disp.topology_summary.clone(),
                                };
                                match presets::upsert_preset(preset) {
                                    Ok(_) => {
                                        push_state_both(&flyout_webview, &desktop_webview, Some(active_wv));
                                        send_toast(active_wv, &format!("Perfil \"{}\" salvo", name), false);
                                    }
                                    Err(e) => send_toast(active_wv, &e, true),
                                }
                            }
                            _ => send_toast(active_wv, "Falha ao capturar estado atual", true),
                        }
                    }
                    "apply_preset" => {
                        let id = cmd.payload["id"].as_str().unwrap_or("");
                        let saved = presets::load_presets();
                        if let Some(preset) = saved.into_iter().find(|p| p.id == id) {
                            suppress_blur_until = Instant::now() + Duration::from_millis(1600);
                            let mut errors = Vec::new();
                            if let Err(e) = display::apply_monitor_preset(&preset.monitors) {
                                errors.push(e);
                            }
                            if let Some(dev_id) = &preset.audio_device_id {
                                if let Err(e) = audio::set_default_device(dev_id) {
                                    errors.push(e);
                                }
                            }
                            if let Some(sys_snap) = &preset.system {
                                errors.extend(system::apply_system_snapshot(sys_snap));
                            }
                            if flyout_visible {
                                position_flyout_bottom_right(&flyout_window);
                            }
                            push_state_both(&flyout_webview, &desktop_webview, Some(active_wv));
                            if errors.is_empty() {
                                send_toast(active_wv, &format!("Perfil \"{}\" aplicado", preset.name), false);
                            } else {
                                send_toast(active_wv, &errors.join(" | "), true);
                            }
                        }
                    }
                    "delete_preset" => {
                        let id = cmd.payload["id"].as_str().unwrap_or("");
                        match presets::delete_preset(id) {
                            Ok(_) => {
                                push_state_both(&flyout_webview, &desktop_webview, Some(active_wv));
                                send_toast(active_wv, "Perfil removido", false);
                            }
                            Err(e) => send_toast(active_wv, &e, true),
                        }
                    }
                    _ => {}
                }
            }
            Event::WindowEvent {
                window_id,
                event: WindowEvent::Focused(false),
                ..
            } => {
                if window_id == flyout_win_id
                    && flyout_visible
                    && !is_pinned
                    && Instant::now() >= suppress_blur_until
                {
                    flyout_window.set_visible(false);
                    flyout_visible = false;
                    last_hide_at = Instant::now();
                }
            }
            Event::WindowEvent {
                window_id,
                event: WindowEvent::CloseRequested,
                ..
            } => {
                if window_id == flyout_win_id {
                    flyout_window.set_visible(false);
                    flyout_visible = false;
                    last_hide_at = Instant::now();
                } else if window_id == desktop_win_id {
                    desktop_window.set_visible(false);
                }
            }
            _ => {}
        }
    });
}
