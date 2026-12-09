pub mod win32;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct PowerPlan {
    pub guid: String,
    pub name: String,
    pub is_active: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SystemState {
    pub power_plans: Vec<PowerPlan>,
    pub active_power_guid: Option<String>,
    pub mouse_accel: bool,
    pub mouse_speed: u32,
    pub game_mode: bool,
    pub dnd_notifications: bool,
    pub dark_theme: bool,
    pub keep_awake: bool,
    pub auto_start: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct SystemPresetSnapshot {
    #[serde(default)]
    pub power_plan_guid: Option<String>,
    #[serde(default)]
    pub power_plan_name: Option<String>,
    #[serde(default)]
    pub mouse_accel: Option<bool>,
    #[serde(default)]
    pub mouse_speed: Option<u32>,
    #[serde(default)]
    pub game_mode: Option<bool>,
    #[serde(default)]
    pub dnd_notifications: Option<bool>,
    #[serde(default)]
    pub keep_awake: Option<bool>,
}

/// Formats a Windows GUID into lowercase canonical string `xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx`.
pub fn format_guid(g: &windows_core::GUID) -> String {
    format!(
        "{:08x}-{:04x}-{:04x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        g.data1,
        g.data2,
        g.data3,
        g.data4[0],
        g.data4[1],
        g.data4[2],
        g.data4[3],
        g.data4[4],
        g.data4[5],
        g.data4[6],
        g.data4[7],
    )
}

/// Parses a canonical GUID string `xxxxxxxx-xxxx-xxxx-xxxx-xxxxxxxxxxxx` into `windows_core::GUID`.
pub fn parse_guid(s: &str) -> Result<windows_core::GUID, String> {
    let cleaned = s.trim().trim_matches(|c| c == '{' || c == '}');
    let parts: Vec<&str> = cleaned.split('-').collect();
    if parts.len() != 5 {
        return Err(format!("GUID inválido: {}", s));
    }
    let d1 = u32::from_str_radix(parts[0], 16).map_err(|_| format!("GUID inválido: {}", s))?;
    let d2 = u16::from_str_radix(parts[1], 16).map_err(|_| format!("GUID inválido: {}", s))?;
    let d3 = u16::from_str_radix(parts[2], 16).map_err(|_| format!("GUID inválido: {}", s))?;
    let tail = format!("{}{}", parts[3], parts[4]);
    if tail.len() != 16 {
        return Err(format!("GUID inválido: {}", s));
    }
    let mut d4 = [0u8; 8];
    for i in 0..8 {
        d4[i] = u8::from_str_radix(&tail[i * 2..i * 2 + 2], 16)
            .map_err(|_| format!("GUID inválido: {}", s))?;
    }
    Ok(windows_core::GUID::from_values(d1, d2, d3, d4))
}

/// Picks the best power plan GUID for Gaming from available plans.
pub fn pick_gaming_power_plan(plans: &[PowerPlan]) -> Option<String> {
    let priorities = [
        "atlas",
        "ultimate",
        "desempenho máximo",
        "alto desempenho",
        "high performance",
        "bitsum",
    ];
    for kw in priorities {
        if let Some(p) = plans.iter().find(|p| p.name.to_lowercase().contains(kw)) {
            return Some(p.guid.clone());
        }
    }
    plans
        .iter()
        .find(|p| p.guid.eq_ignore_ascii_case("8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c"))
        .map(|p| p.guid.clone())
}

/// Picks the best power plan GUID for Work from available plans.
pub fn pick_work_power_plan(plans: &[PowerPlan]) -> Option<String> {
    let priorities = ["equilibrado", "balanced", "economia", "power saver"];
    for kw in priorities {
        if let Some(p) = plans.iter().find(|p| p.name.to_lowercase().contains(kw)) {
            return Some(p.guid.clone());
        }
    }
    plans
        .iter()
        .find(|p| p.guid.eq_ignore_ascii_case("381b4222-f694-41f0-9685-ff5bb260df2e"))
        .map(|p| p.guid.clone())
}

pub fn get_system_state() -> SystemState {
    win32::query_system_state()
}

pub fn set_power_plan(guid: &str) -> Result<SystemState, String> {
    win32::set_power_plan(guid)?;
    Ok(win32::query_system_state())
}

pub fn set_mouse_accel(enabled: bool) -> Result<SystemState, String> {
    win32::set_mouse_accel(enabled)?;
    Ok(win32::query_system_state())
}

pub fn set_mouse_speed(speed: u32) -> Result<SystemState, String> {
    win32::set_mouse_speed(speed)?;
    Ok(win32::query_system_state())
}

pub fn set_game_mode(enabled: bool) -> Result<SystemState, String> {
    win32::set_game_mode(enabled)?;
    Ok(win32::query_system_state())
}

pub fn set_dnd_notifications(enabled: bool) -> Result<SystemState, String> {
    win32::set_dnd_notifications(enabled)?;
    Ok(win32::query_system_state())
}

pub fn set_dark_theme(dark: bool) -> Result<SystemState, String> {
    win32::set_dark_theme(dark)?;
    Ok(win32::query_system_state())
}

pub fn set_keep_awake(enabled: bool) -> Result<SystemState, String> {
    win32::set_keep_awake(enabled)?;
    Ok(win32::query_system_state())
}

pub fn set_auto_start(enabled: bool) -> Result<SystemState, String> {
    win32::set_auto_start(enabled)?;
    Ok(win32::query_system_state())
}

pub fn apply_quick_mode(mode: &str) -> Result<(SystemState, String), String> {
    let current = win32::query_system_state();
    match mode {
        "gaming" => {
            if let Some(guid) = pick_gaming_power_plan(&current.power_plans) {
                let _ = win32::set_power_plan(&guid);
            }
            let _ = win32::set_mouse_accel(false);
            let _ = win32::set_game_mode(true);
            let _ = win32::set_dnd_notifications(true);
            let _ = win32::set_keep_awake(true);
            Ok((
                win32::query_system_state(),
                "Modo Jogos ativado (Alto Desempenho · Mira 1:1 · Game Mode · Não Perturbe)".to_string(),
            ))
        }
        "work" => {
            if let Some(guid) = pick_work_power_plan(&current.power_plans) {
                let _ = win32::set_power_plan(&guid);
            }
            let _ = win32::set_game_mode(false);
            let _ = win32::set_dnd_notifications(false);
            let _ = win32::set_keep_awake(false);
            Ok((
                win32::query_system_state(),
                "Modo Trabalho ativado (Equilibrado · Notificações ativas · Economia normal)".to_string(),
            ))
        }
        _ => Err("Modo desconhecido.".to_string()),
    }
}

pub fn snapshot_system(state: &SystemState) -> SystemPresetSnapshot {
    let active_plan = state.power_plans.iter().find(|p| p.is_active);
    SystemPresetSnapshot {
        power_plan_guid: active_plan.map(|p| p.guid.clone()),
        power_plan_name: active_plan.map(|p| p.name.clone()),
        mouse_accel: Some(state.mouse_accel),
        mouse_speed: Some(state.mouse_speed),
        game_mode: Some(state.game_mode),
        dnd_notifications: Some(state.dnd_notifications),
        keep_awake: Some(state.keep_awake),
    }
}

pub fn apply_system_snapshot(snap: &SystemPresetSnapshot) -> Vec<String> {
    let mut errors = Vec::new();
    if let Some(guid) = &snap.power_plan_guid {
        if let Err(e) = win32::set_power_plan(guid) {
            errors.push(e);
        }
    }
    if let Some(accel) = snap.mouse_accel {
        if let Err(e) = win32::set_mouse_accel(accel) {
            errors.push(e);
        }
    }
    if let Some(speed) = snap.mouse_speed {
        if let Err(e) = win32::set_mouse_speed(speed) {
            errors.push(e);
        }
    }
    if let Some(gm) = snap.game_mode {
        if let Err(e) = win32::set_game_mode(gm) {
            errors.push(e);
        }
    }
    if let Some(dnd) = snap.dnd_notifications {
        if let Err(e) = win32::set_dnd_notifications(dnd) {
            errors.push(e);
        }
    }
    if let Some(awake) = snap.keep_awake {
        if let Err(e) = win32::set_keep_awake(awake) {
            errors.push(e);
        }
    }
    errors
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_guid_parse_and_format() {
        let orig = "381b4222-f694-41f0-9685-ff5bb260df2e";
        let g = parse_guid(orig).unwrap();
        assert_eq!(format_guid(&g), orig);
        assert!(parse_guid("invalid-guid").is_err());
    }

    #[test]
    fn selects_gaming_and_work_power_plans() {
        let plans = vec![
            PowerPlan {
                guid: "11111111-1111-1111-1111-111111111111".to_string(),
                name: "Atlas Power Scheme".to_string(),
                is_active: true,
            },
            PowerPlan {
                guid: "381b4222-f694-41f0-9685-ff5bb260df2e".to_string(),
                name: "Equilibrado".to_string(),
                is_active: false,
            },
            PowerPlan {
                guid: "8c5e7fda-e8bf-4a96-9a85-a6e23a8c635c".to_string(),
                name: "Alto desempenho".to_string(),
                is_active: false,
            },
        ];
        assert_eq!(
            pick_gaming_power_plan(&plans).as_deref(),
            Some("11111111-1111-1111-1111-111111111111")
        );
        assert_eq!(
            pick_work_power_plan(&plans).as_deref(),
            Some("381b4222-f694-41f0-9685-ff5bb260df2e")
        );
    }
}
