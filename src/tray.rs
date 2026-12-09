use tray_icon::menu::{Menu, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, TrayIcon, TrayIconBuilder};

pub const MENU_OPEN_DESKTOP: &str = "open_desktop";
pub const MENU_TOGGLE: &str = "toggle";
pub const MENU_MODE_GAMING: &str = "mode_gaming";
pub const MENU_MODE_WORK: &str = "mode_work";
pub const MENU_EXTEND_ALL: &str = "extend_all";
pub const MENU_DUPLICATE_ALL: &str = "duplicate_all";
pub const MENU_QUIT: &str = "quit";

/// Draws a crisp 32x32 RGBA system tray icon: 3 sleek monitors with an accent center screen and stand.
pub fn build_tray_rgba() -> (Vec<u8>, u32, u32) {
    const W: usize = 32;
    const H: usize = 32;
    let mut rgba = vec![0u8; W * H * 4];

    fn set_px(rgba: &mut [u8], x: usize, y: usize, col: (u8, u8, u8, u8)) {
        if x < W && y < H {
            let idx = (y * W + x) * 4;
            rgba[idx] = col.0;
            rgba[idx + 1] = col.1;
            rgba[idx + 2] = col.2;
            rgba[idx + 3] = col.3;
        }
    }

    fn fill_rect(rgba: &mut [u8], x0: usize, y0: usize, x1: usize, y1: usize, col: (u8, u8, u8, u8)) {
        for y in y0..y1.min(H) {
            for x in x0..x1.min(W) {
                set_px(rgba, x, y, col);
            }
        }
    }

    fn stroke_rect(rgba: &mut [u8], x0: usize, y0: usize, x1: usize, y1: usize, col: (u8, u8, u8, u8)) {
        for x in x0..x1 {
            set_px(rgba, x, y0, col);
            set_px(rgba, x, y1 - 1, col);
        }
        for y in y0..y1 {
            set_px(rgba, x0, y, col);
            set_px(rgba, x1 - 1, y, col);
        }
    }

    let border_side = (210, 224, 240, 235);
    let fill_side = (36, 48, 66, 220);
    let border_main = (96, 205, 255, 255); // Windows Fluent Cyan
    let fill_main = (24, 64, 96, 245);
    let speaker_col = (245, 250, 255, 255);

    // Left monitor (small)
    fill_rect(&mut rgba, 1, 9, 9, 20, fill_side);
    stroke_rect(&mut rgba, 1, 9, 9, 20, border_side);
    fill_rect(&mut rgba, 4, 20, 6, 22, border_side);

    // Right monitor (small)
    fill_rect(&mut rgba, 23, 9, 31, 20, fill_side);
    stroke_rect(&mut rgba, 23, 9, 31, 20, border_side);
    fill_rect(&mut rgba, 26, 20, 28, 22, border_side);

    // Center main monitor (prominent, Fluent cyan border)
    fill_rect(&mut rgba, 8, 5, 24, 22, fill_main);
    stroke_rect(&mut rgba, 8, 5, 24, 22, border_main);
    stroke_rect(&mut rgba, 9, 6, 23, 21, border_main);

    // Stand under center monitor
    fill_rect(&mut rgba, 14, 22, 18, 25, border_main);
    fill_rect(&mut rgba, 11, 25, 21, 27, border_main);

    // Tiny speaker/audio glyph inside center monitor
    fill_rect(&mut rgba, 12, 12, 14, 16, speaker_col);
    fill_rect(&mut rgba, 14, 11, 15, 17, speaker_col);
    fill_rect(&mut rgba, 15, 10, 16, 18, speaker_col);
    // Sound wave bars
    fill_rect(&mut rgba, 18, 12, 19, 16, border_main);
    fill_rect(&mut rgba, 20, 10, 21, 18, border_main);

    (rgba, W as u32, H as u32)
}

pub fn create_tray_icon() -> Result<TrayIcon, String> {
    let menu = Menu::new();
    let desktop_item = MenuItem::with_id(MENU_OPEN_DESKTOP, "Abrir Painel Completo", true, None);
    let toggle_item = MenuItem::with_id(MENU_TOGGLE, "Abrir Painel Rápido", true, None);
    let gaming_item = MenuItem::with_id(MENU_MODE_GAMING, "Modo Jogos (Desempenho + Foco)", true, None);
    let work_item = MenuItem::with_id(MENU_MODE_WORK, "Modo Trabalho (Equilibrado)", true, None);
    let extend_item = MenuItem::with_id(MENU_EXTEND_ALL, "Estender Todos os Monitores", true, None);
    let dup_item = MenuItem::with_id(MENU_DUPLICATE_ALL, "Duplicar Todos os Monitores", true, None);
    let quit_item = MenuItem::with_id(MENU_QUIT, "Fechar", true, None);

    menu.append(&desktop_item)
        .and_then(|_| menu.append(&toggle_item))
        .and_then(|_| menu.append(&PredefinedMenuItem::separator()))
        .and_then(|_| menu.append(&gaming_item))
        .and_then(|_| menu.append(&work_item))
        .and_then(|_| menu.append(&PredefinedMenuItem::separator()))
        .and_then(|_| menu.append(&extend_item))
        .and_then(|_| menu.append(&dup_item))
        .and_then(|_| menu.append(&PredefinedMenuItem::separator()))
        .and_then(|_| menu.append(&quit_item))
        .map_err(|e| format!("Falha ao montar menu da bandeja: {}", e))?;

    let (rgba, w, h) = build_tray_rgba();
    let icon = Icon::from_rgba(rgba, w, h).map_err(|e| format!("Falha ao criar ícone: {}", e))?;

    TrayIconBuilder::new()
        .with_menu(Box::new(menu))
        .with_menu_on_left_click(false)
        .with_tooltip("Controlador de Monitores & Áudio")
        .with_icon(icon)
        .build()
        .map_err(|e| format!("Falha ao criar ícone na bandeja: {}", e))
}
