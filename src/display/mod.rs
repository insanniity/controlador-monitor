pub mod win32;

use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct MonitorInfo {
    /// Unique stable key: "<adapter_low>:<adapter_high>:<target_id>"
    pub id: String,
    pub index: usize,
    pub name: String,
    pub gdi_name: String,
    pub connector: String,
    pub enabled: bool,
    pub is_primary: bool,
    pub width: u32,
    pub height: u32,
    pub x: i32,
    pub y: i32,
    pub refresh_hz: u32,
    pub available_hz: Vec<u32>,
    /// If duplicated with other active monitors, all monitors in the group share the same clone_group id.
    pub clone_group: Option<u32>,
    /// Friendly label of the clone group peers, if any
    pub cloned_with: Vec<String>,
    /// Raw identifiers for CCD reconstruction
    pub adapter_low: u32,
    pub adapter_high: i32,
    pub target_id: u32,
    pub source_id: Option<u32>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DisplayState {
    pub monitors: Vec<MonitorInfo>,
    pub active_count: usize,
    pub topology_summary: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct MonitorPresetEntry {
    pub id: String,
    pub enabled: bool,
    pub is_primary: bool,
    /// Optional monitor id that this monitor is cloned with
    pub clone_with: Option<String>,
}

/// Shift a set of `(id, x, y)` positions so that `new_primary_id` sits at `(0, 0)`.
/// Returns `None` if `new_primary_id` is not present.
pub fn compute_primary_shift(
    positions: &[(String, i32, i32)],
    new_primary_id: &str,
) -> Option<HashMap<String, (i32, i32)>> {
    let (_, origin_x, origin_y) = positions.iter().find(|(id, _, _)| id == new_primary_id)?;
    let mut shifted = HashMap::with_capacity(positions.len());
    for (id, x, y) in positions {
        shifted.insert(id.clone(), (x - origin_x, y - origin_y));
    }
    Some(shifted)
}

/// Computes a human-readable Portuguese summary of the current display topology.
pub fn summarize_topology(monitors: &[MonitorInfo]) -> String {
    let active: Vec<&MonitorInfo> = monitors.iter().filter(|m| m.enabled).collect();
    if active.is_empty() {
        return "Nenhum monitor ativo".to_string();
    }
    if active.len() == 1 {
        return format!("Somente {}", active[0].name);
    }
    let has_clones = active.iter().any(|m| m.clone_group.is_some());
    let unique_sources: std::collections::HashSet<(u32, i32, Option<u32>)> = active
        .iter()
        .map(|m| (m.adapter_low, m.adapter_high, m.source_id))
        .collect();

    if unique_sources.len() == 1 && active.len() > 1 {
        format!("Duplicado ({} monitores)", active.len())
    } else if has_clones {
        format!("Misto: Estendido + Duplicado ({} ativos)", active.len())
    } else {
        format!("Estendido ({} monitores)", active.len())
    }
}

/// Validates whether disabling `target_id` is safe (at least one other monitor must remain active).
pub fn can_disable_monitor(monitors: &[MonitorInfo], target_id: &str) -> Result<(), String> {
    let target = monitors
        .iter()
        .find(|m| m.id == target_id)
        .ok_or_else(|| "Monitor não encontrado.".to_string())?;
    if !target.enabled {
        return Ok(());
    }
    let other_active = monitors
        .iter()
        .filter(|m| m.enabled && m.id != target_id)
        .count();
    if other_active == 0 {
        return Err("Não é possível desativar o único monitor ativo.".to_string());
    }
    Ok(())
}

/// Recomputes horizontal positions for an ordered list of independent active displays
/// `(key, width, y, is_primary)` after swapping `target_key` one slot left or right,
/// keeping the primary display anchored at `(0, 0)`.
pub fn compute_reordered_positions(
    ordered: &[(String, u32, i32, bool)],
    target_key: &str,
    move_left: bool,
) -> Option<HashMap<String, (i32, i32)>> {
    let pos = ordered.iter().position(|(k, _, _, _)| k == target_key)?;
    let swap_idx = if move_left {
        pos.checked_sub(1)?
    } else if pos + 1 < ordered.len() {
        pos + 1
    } else {
        return None;
    };

    let mut reordered = ordered.to_vec();
    reordered.swap(pos, swap_idx);

    let mut cursor_x = 0i32;
    let mut raw_positions: Vec<(String, i32, i32)> = Vec::with_capacity(reordered.len());
    let mut primary_key = reordered[0].0.clone();

    for (key, width, y, is_primary) in &reordered {
        if *is_primary {
            primary_key = key.clone();
        }
        raw_positions.push((key.clone(), cursor_x, *y));
        cursor_x += (*width).max(640) as i32;
    }

    compute_primary_shift(&raw_positions, &primary_key)
}

pub fn get_display_state() -> Result<DisplayState, String> {
    win32::query_display_state()
}

pub fn set_monitor_enabled(monitor_id: &str, enabled: bool) -> Result<DisplayState, String> {
    win32::set_monitor_enabled(monitor_id, enabled)?;
    win32::query_display_state()
}

pub fn set_primary_monitor(monitor_id: &str) -> Result<DisplayState, String> {
    win32::set_primary_monitor(monitor_id)?;
    win32::query_display_state()
}

pub fn duplicate_monitor_with(monitor_id: &str, host_id: &str) -> Result<DisplayState, String> {
    win32::duplicate_monitor_with(monitor_id, host_id)?;
    win32::query_display_state()
}

pub fn extend_monitor(monitor_id: &str) -> Result<DisplayState, String> {
    win32::extend_monitor(monitor_id)?;
    win32::query_display_state()
}

pub fn extend_all() -> Result<DisplayState, String> {
    win32::extend_all()?;
    win32::query_display_state()
}

pub fn duplicate_all() -> Result<DisplayState, String> {
    win32::duplicate_all()?;
    win32::query_display_state()
}

pub fn solo_monitor(monitor_id: &str) -> Result<DisplayState, String> {
    win32::solo_monitor(monitor_id)?;
    win32::query_display_state()
}

pub fn move_monitor_order(monitor_id: &str, move_left: bool) -> Result<DisplayState, String> {
    win32::move_monitor_order(monitor_id, move_left)?;
    win32::query_display_state()
}

pub fn set_monitor_refresh_rate(monitor_id: &str, hz: u32) -> Result<DisplayState, String> {
    win32::set_monitor_refresh_rate(monitor_id, hz)?;
    win32::query_display_state()
}

pub fn apply_monitor_preset(entries: &[MonitorPresetEntry]) -> Result<DisplayState, String> {
    win32::apply_monitor_preset(entries)?;
    win32::query_display_state()
}

pub fn snapshot_preset_entries(state: &DisplayState) -> Vec<MonitorPresetEntry> {
    // Map each clone_group to the first monitor id in that group (preferring primary)
    let mut group_host: HashMap<u32, String> = HashMap::new();
    for m in &state.monitors {
        if let Some(g) = m.clone_group {
            let entry = group_host.entry(g).or_insert_with(|| m.id.clone());
            if m.is_primary {
                *entry = m.id.clone();
            }
        }
    }

    state
        .monitors
        .iter()
        .map(|m| {
            let clone_with = m.clone_group.and_then(|g| {
                group_host
                    .get(&g)
                    .filter(|host| host.as_str() != m.id.as_str())
                    .cloned()
            });
            MonitorPresetEntry {
                id: m.id.clone(),
                enabled: m.enabled,
                is_primary: m.is_primary,
                clone_with,
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_monitor(id: &str, name: &str, enabled: bool, source_id: Option<u32>, clone_group: Option<u32>) -> MonitorInfo {
        MonitorInfo {
            id: id.to_string(),
            index: 1,
            name: name.to_string(),
            gdi_name: String::new(),
            connector: "HDMI".to_string(),
            enabled,
            is_primary: false,
            width: 1920,
            height: 1080,
            x: 0,
            y: 0,
            refresh_hz: 60,
            available_hz: vec![60],
            clone_group,
            cloned_with: vec![],
            adapter_low: 1,
            adapter_high: 0,
            target_id: 1,
            source_id,
        }
    }

    #[test]
    fn primary_shift_recenters_coordinates() {
        let positions = vec![
            ("m1".to_string(), -1920, 0),
            ("m2".to_string(), 0, 0),
            ("m3".to_string(), 1920, 120),
        ];
        let shifted = compute_primary_shift(&positions, "m3").unwrap();
        assert_eq!(shifted["m1"], (-3840, -120));
        assert_eq!(shifted["m2"], (-1920, -120));
        assert_eq!(shifted["m3"], (0, 0));
    }

    #[test]
    fn cannot_disable_last_active_monitor() {
        let monitors = vec![
            sample_monitor("m1", "Samsung", true, Some(0), None),
            sample_monitor("m2", "AOC", false, None, None),
        ];
        assert!(can_disable_monitor(&monitors, "m1").is_err());
        assert!(can_disable_monitor(&monitors, "m2").is_ok());
    }

    #[test]
    fn summarize_detects_extended_duplicated_and_mixed() {
        let extended = vec![
            sample_monitor("m1", "Samsung", true, Some(0), None),
            sample_monitor("m2", "AOC", true, Some(1), None),
            sample_monitor("m3", "Dell", true, Some(2), None),
        ];
        assert_eq!(summarize_topology(&extended), "Estendido (3 monitores)");

        let duplicated = vec![
            sample_monitor("m1", "Samsung", true, Some(0), Some(1)),
            sample_monitor("m2", "AOC", true, Some(0), Some(1)),
        ];
        assert_eq!(summarize_topology(&duplicated), "Duplicado (2 monitores)");

        let mixed = vec![
            sample_monitor("m1", "Samsung", true, Some(0), Some(1)),
            sample_monitor("m2", "AOC", true, Some(0), Some(1)),
            sample_monitor("m3", "Dell", true, Some(1), None),
        ];
        assert_eq!(summarize_topology(&mixed), "Misto: Estendido + Duplicado (3 ativos)");
    }

    #[test]
    fn reorders_monitors_horizontally_keeping_primary_at_origin() {
        let ordered = vec![
            ("m1".to_string(), 1920, 0, true),
            ("m2".to_string(), 2560, 0, false),
            ("m3".to_string(), 1920, 0, false),
        ];
        // Move m2 left -> order becomes [m2, m1(primary), m3]
        let shifted = compute_reordered_positions(&ordered, "m2", true).unwrap();
        assert_eq!(shifted["m2"], (-2560, 0));
        assert_eq!(shifted["m1"], (0, 0));
        assert_eq!(shifted["m3"], (1920, 0));
    }
}
