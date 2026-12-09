use super::{
    can_disable_monitor, compute_primary_shift, compute_reordered_positions, summarize_topology,
    DisplayState, MonitorInfo, MonitorPresetEntry,
};
use std::collections::{BTreeSet, HashMap, HashSet};
use windows::Win32::Devices::Display::{
    DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QueryDisplayConfig, SetDisplayConfig,
    DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME, DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
    DISPLAYCONFIG_DEVICE_INFO_HEADER, DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE,
    DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED,
    DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EXTERNAL, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DVI,
    DISPLAYCONFIG_OUTPUT_TECHNOLOGY_HD15, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_HDMI,
    DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INDIRECT_WIRED, DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL,
    DISPLAYCONFIG_PATH_INFO, DISPLAYCONFIG_SOURCE_DEVICE_NAME, DISPLAYCONFIG_TARGET_DEVICE_NAME,
    DISPLAYCONFIG_VIDEO_OUTPUT_TECHNOLOGY, QDC_ALL_PATHS, QDC_ONLY_ACTIVE_PATHS, SDC_ALLOW_CHANGES,
    SDC_APPLY, SDC_SAVE_TO_DATABASE, SDC_TOPOLOGY_CLONE, SDC_TOPOLOGY_EXTEND,
    SDC_USE_SUPPLIED_DISPLAY_CONFIG, SDC_VALIDATE,
};
use windows::Win32::Foundation::{ERROR_INSUFFICIENT_BUFFER, ERROR_SUCCESS, LUID, POINTL};
use windows::Win32::Graphics::Gdi::{
    ChangeDisplaySettingsExW, EnumDisplaySettingsW, CDS_UPDATEREGISTRY, DEVMODEW,
    DISP_CHANGE_SUCCESSFUL, DM_DISPLAYFREQUENCY, ENUM_CURRENT_SETTINGS, ENUM_DISPLAY_SETTINGS_MODE,
};
use windows_core::{HSTRING, PCWSTR};

const DISPLAYCONFIG_PATH_ACTIVE: u32 = 0x0000_0001;
const DISPLAYCONFIG_PATH_MODE_IDX_INVALID: u32 = 0xffff_ffff;

fn target_key(adapter: LUID, target_id: u32) -> String {
    format!("{}:{}:{}", adapter.LowPart, adapter.HighPart, target_id)
}

fn luid_key(adapter: LUID) -> (u32, i32) {
    (adapter.LowPart, adapter.HighPart)
}

fn utf16_slice_to_string(slice: &[u16]) -> String {
    let len = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
    String::from_utf16_lossy(&slice[..len]).trim().to_string()
}

fn connector_label(tech: DISPLAYCONFIG_VIDEO_OUTPUT_TECHNOLOGY) -> String {
    if tech == DISPLAYCONFIG_OUTPUT_TECHNOLOGY_HDMI {
        "HDMI".to_string()
    } else if tech == DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EXTERNAL {
        "DisplayPort".to_string()
    } else if tech == DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DISPLAYPORT_EMBEDDED
        || tech == DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INTERNAL
    {
        "Interno".to_string()
    } else if tech == DISPLAYCONFIG_OUTPUT_TECHNOLOGY_DVI {
        "DVI".to_string()
    } else if tech == DISPLAYCONFIG_OUTPUT_TECHNOLOGY_HD15 {
        "VGA".to_string()
    } else if tech == DISPLAYCONFIG_OUTPUT_TECHNOLOGY_INDIRECT_WIRED {
        "USB-C / Indireto".to_string()
    } else {
        "Monitor".to_string()
    }
}

struct RawConfig {
    paths: Vec<DISPLAYCONFIG_PATH_INFO>,
    modes: Vec<DISPLAYCONFIG_MODE_INFO>,
}

fn query_raw(only_active: bool) -> Result<RawConfig, String> {
    let flags = if only_active {
        QDC_ONLY_ACTIVE_PATHS
    } else {
        QDC_ALL_PATHS
    };

    for _ in 0..5 {
        let mut path_count = 0u32;
        let mut mode_count = 0u32;
        let err = unsafe { GetDisplayConfigBufferSizes(flags, &mut path_count, &mut mode_count) };
        if err != ERROR_SUCCESS {
            return Err(format!("GetDisplayConfigBufferSizes falhou: {:?}", err));
        }

        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); path_count as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); mode_count as usize];

        let err = unsafe {
            QueryDisplayConfig(
                flags,
                &mut path_count,
                paths.as_mut_ptr(),
                &mut mode_count,
                modes.as_mut_ptr(),
                None,
            )
        };
        if err == ERROR_INSUFFICIENT_BUFFER {
            continue;
        }
        if err != ERROR_SUCCESS {
            return Err(format!("QueryDisplayConfig falhou: {:?}", err));
        }
        paths.truncate(path_count as usize);
        modes.truncate(mode_count as usize);
        return Ok(RawConfig { paths, modes });
    }

    Err("Não foi possível consultar os monitores após várias tentativas.".to_string())
}

fn get_target_friendly_name(adapter: LUID, target_id: u32) -> (String, String) {
    let mut info = DISPLAYCONFIG_TARGET_DEVICE_NAME {
        header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
            r#type: DISPLAYCONFIG_DEVICE_INFO_GET_TARGET_NAME,
            size: std::mem::size_of::<DISPLAYCONFIG_TARGET_DEVICE_NAME>() as u32,
            adapterId: adapter,
            id: target_id,
        },
        ..Default::default()
    };

    let status = unsafe { DisplayConfigGetDeviceInfo(&mut info.header) };
    if status == 0 {
        let name = utf16_slice_to_string(&info.monitorFriendlyDeviceName);
        let connector = connector_label(info.outputTechnology);
        (name, connector)
    } else {
        (String::new(), "Monitor".to_string())
    }
}

fn enumerate_available_hz(gdi_name: &str, width: u32, height: u32) -> Vec<u32> {
    if gdi_name.is_empty() || width == 0 || height == 0 {
        return Vec::new();
    }
    let dev_w = HSTRING::from(gdi_name);
    let mut rates = BTreeSet::new();
    let mut i = 0u32;
    loop {
        let mut dm = DEVMODEW {
            dmSize: std::mem::size_of::<DEVMODEW>() as u16,
            ..Default::default()
        };
        let ok = unsafe {
            EnumDisplaySettingsW(
                PCWSTR(dev_w.as_ptr()),
                ENUM_DISPLAY_SETTINGS_MODE(i),
                &mut dm,
            )
        };
        if !ok.as_bool() {
            break;
        }
        if dm.dmPelsWidth == width && dm.dmPelsHeight == height && dm.dmDisplayFrequency >= 30 {
            rates.insert(dm.dmDisplayFrequency);
        }
        i += 1;
    }
    rates.into_iter().collect()
}

pub fn set_monitor_refresh_rate(monitor_id: &str, hz: u32) -> Result<(), String> {
    let state = query_display_state()?;
    let target = state
        .monitors
        .iter()
        .find(|m| m.id == monitor_id)
        .ok_or_else(|| "Monitor não encontrado.".to_string())?;
    if !target.enabled || target.gdi_name.is_empty() {
        return Err("O monitor precisa estar ativo para alterar a taxa de atualização.".to_string());
    }

    let dev_w = HSTRING::from(target.gdi_name.as_str());
    let mut dm = DEVMODEW {
        dmSize: std::mem::size_of::<DEVMODEW>() as u16,
        ..Default::default()
    };
    let ok = unsafe {
        EnumDisplaySettingsW(PCWSTR(dev_w.as_ptr()), ENUM_CURRENT_SETTINGS, &mut dm)
    };
    if !ok.as_bool() {
        return Err("Falha ao consultar modo atual do monitor.".to_string());
    }

    dm.dmDisplayFrequency = hz;
    dm.dmFields = DM_DISPLAYFREQUENCY;

    let res = unsafe {
        ChangeDisplaySettingsExW(
            PCWSTR(dev_w.as_ptr()),
            Some(&dm),
            None,
            CDS_UPDATEREGISTRY,
            None,
        )
    };
    if res == DISP_CHANGE_SUCCESSFUL {
        Ok(())
    } else {
        Err(format!("Falha ao alterar para {} Hz (código {:?})", hz, res))
    }
}

fn get_source_gdi_name(adapter: LUID, source_id: u32) -> String {
    let mut info = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
        header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
            r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
            size: std::mem::size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
            adapterId: adapter,
            id: source_id,
        },
        ..Default::default()
    };

    let status = unsafe { DisplayConfigGetDeviceInfo(&mut info.header) };
    if status == 0 {
        utf16_slice_to_string(&info.viewGdiDeviceName)
    } else {
        String::new()
    }
}

/// Compacts `all_modes` so that only modes actually referenced by `paths` are included,
/// remapping each path's source/target `modeInfoIdx` accordingly.
/// Deduplicates shared indices (e.g. cloned displays sharing one source mode).
fn compact_paths_and_modes(
    paths: &[DISPLAYCONFIG_PATH_INFO],
    all_modes: &[DISPLAYCONFIG_MODE_INFO],
) -> (Vec<DISPLAYCONFIG_PATH_INFO>, Vec<DISPLAYCONFIG_MODE_INFO>) {
    let mut new_paths = paths.to_vec();
    let mut new_modes: Vec<DISPLAYCONFIG_MODE_INFO> = Vec::new();
    let mut index_map: HashMap<u32, u32> = HashMap::new();

    for p in &mut new_paths {
        let src_idx = unsafe { p.sourceInfo.Anonymous.modeInfoIdx };
        if src_idx != DISPLAYCONFIG_PATH_MODE_IDX_INVALID && (src_idx as usize) < all_modes.len() {
            let mapped = *index_map.entry(src_idx).or_insert_with(|| {
                let next = new_modes.len() as u32;
                new_modes.push(all_modes[src_idx as usize]);
                next
            });
            p.sourceInfo.Anonymous.modeInfoIdx = mapped;
        } else {
            p.sourceInfo.Anonymous.modeInfoIdx = DISPLAYCONFIG_PATH_MODE_IDX_INVALID;
        }

        let tgt_idx = unsafe { p.targetInfo.Anonymous.modeInfoIdx };
        if tgt_idx != DISPLAYCONFIG_PATH_MODE_IDX_INVALID && (tgt_idx as usize) < all_modes.len() {
            let mapped = *index_map.entry(tgt_idx).or_insert_with(|| {
                let next = new_modes.len() as u32;
                new_modes.push(all_modes[tgt_idx as usize]);
                next
            });
            p.targetInfo.Anonymous.modeInfoIdx = mapped;
        } else {
            p.targetInfo.Anonymous.modeInfoIdx = DISPLAYCONFIG_PATH_MODE_IDX_INVALID;
        }
    }

    (new_paths, new_modes)
}

fn apply_paths(
    paths: &[DISPLAYCONFIG_PATH_INFO],
    modes: Option<&[DISPLAYCONFIG_MODE_INFO]>,
) -> Result<(), String> {
    if let Some(raw_modes) = modes {
        let (compacted_paths, compacted_modes) = compact_paths_and_modes(paths, raw_modes);
        let all_have_modes = compacted_paths.iter().all(|p| unsafe {
            p.sourceInfo.Anonymous.modeInfoIdx != DISPLAYCONFIG_PATH_MODE_IDX_INVALID
                && p.targetInfo.Anonymous.modeInfoIdx != DISPLAYCONFIG_PATH_MODE_IDX_INVALID
        });

        // 1) Best path: exact preserved modes with NO mode changes allowed on existing monitors
        if all_have_modes && !compacted_modes.is_empty() {
            let strict_validate = SDC_VALIDATE | SDC_USE_SUPPLIED_DISPLAY_CONFIG;
            if unsafe { SetDisplayConfig(Some(&compacted_paths), Some(&compacted_modes), strict_validate) } == 0 {
                let strict_apply = SDC_APPLY | SDC_USE_SUPPLIED_DISPLAY_CONFIG | SDC_SAVE_TO_DATABASE;
                let res = unsafe {
                    SetDisplayConfig(Some(&compacted_paths), Some(&compacted_modes), strict_apply)
                };
                if res == 0 {
                    return Ok(());
                }
            }
        }

        // 2) Next best: preserve existing active monitors' modes while allowing Windows to assign
        //    modes for any newly-added path (modeInfoIdx == INVALID)
        if !compacted_modes.is_empty() {
            let allow_validate =
                SDC_VALIDATE | SDC_USE_SUPPLIED_DISPLAY_CONFIG | SDC_ALLOW_CHANGES;
            if unsafe { SetDisplayConfig(Some(&compacted_paths), Some(&compacted_modes), allow_validate) } == 0 {
                let allow_apply = SDC_APPLY
                    | SDC_USE_SUPPLIED_DISPLAY_CONFIG
                    | SDC_ALLOW_CHANGES
                    | SDC_SAVE_TO_DATABASE;
                let res = unsafe {
                    SetDisplayConfig(Some(&compacted_paths), Some(&compacted_modes), allow_apply)
                };
                if res == 0 {
                    return Ok(());
                }
            }
        }
    }

    // 3) Fallback: let Windows resolve modes from its display configuration database
    let mut clean_paths = paths.to_vec();
    for p in &mut clean_paths {
        p.flags |= DISPLAYCONFIG_PATH_ACTIVE;
        p.sourceInfo.Anonymous.modeInfoIdx = DISPLAYCONFIG_PATH_MODE_IDX_INVALID;
        p.targetInfo.Anonymous.modeInfoIdx = DISPLAYCONFIG_PATH_MODE_IDX_INVALID;
    }
    let flags = SDC_APPLY
        | SDC_USE_SUPPLIED_DISPLAY_CONFIG
        | SDC_ALLOW_CHANGES
        | SDC_SAVE_TO_DATABASE;
    let res = unsafe { SetDisplayConfig(Some(&clean_paths), None, flags) };
    if res == 0 {
        Ok(())
    } else {
        Err(format!("SetDisplayConfig falhou (código {})", res))
    }
}

pub fn query_display_state() -> Result<DisplayState, String> {
    let raw = query_raw(false)?;

    // Group paths by unique physical target (adapter + target_id), keeping only available or active targets.
    // Prefer an active path if present, otherwise first available inactive path.
    let mut target_paths: HashMap<String, DISPLAYCONFIG_PATH_INFO> = HashMap::new();
    let mut target_order: Vec<String> = Vec::new();

    for path in &raw.paths {
        let is_active = (path.flags & DISPLAYCONFIG_PATH_ACTIVE) != 0;
        let is_available = path.targetInfo.targetAvailable.as_bool();
        if !is_active && !is_available {
            continue;
        }
        let key = target_key(path.targetInfo.adapterId, path.targetInfo.id);
        match target_paths.get(&key) {
            None => {
                target_order.push(key.clone());
                target_paths.insert(key, *path);
            }
            Some(existing) => {
                let existing_active = (existing.flags & DISPLAYCONFIG_PATH_ACTIVE) != 0;
                if is_active && !existing_active {
                    target_paths.insert(key, *path);
                }
            }
        }
    }

    // Detect clone groups among active paths: same (adapterId, sourceId) shared by >= 2 active monitors
    let mut source_usage: HashMap<(u32, i32, u32), Vec<String>> = HashMap::new();
    for key in &target_order {
        if let Some(p) = target_paths.get(key) {
            if (p.flags & DISPLAYCONFIG_PATH_ACTIVE) != 0 {
                let sk = (
                    p.sourceInfo.adapterId.LowPart,
                    p.sourceInfo.adapterId.HighPart,
                    p.sourceInfo.id,
                );
                source_usage.entry(sk).or_default().push(key.clone());
            }
        }
    }

    let mut clone_group_ids: HashMap<(u32, i32, u32), u32> = HashMap::new();
    let mut next_group = 1u32;
    for (sk, members) in &source_usage {
        if members.len() > 1 {
            clone_group_ids.insert(*sk, next_group);
            next_group += 1;
        }
    }

    let mut monitors: Vec<MonitorInfo> = Vec::with_capacity(target_order.len());
    for (idx, key) in target_order.iter().enumerate() {
        let path = target_paths[key];
        let is_active = (path.flags & DISPLAYCONFIG_PATH_ACTIVE) != 0;
        let (mut name, connector) =
            get_target_friendly_name(path.targetInfo.adapterId, path.targetInfo.id);
        if name.is_empty() {
            name = format!("Monitor {} ({})", idx + 1, connector);
        }

        let gdi_name = if is_active {
            get_source_gdi_name(path.sourceInfo.adapterId, path.sourceInfo.id)
        } else {
            String::new()
        };

        let mut width = 0u32;
        let mut height = 0u32;
        let mut x = 0i32;
        let mut y = 0i32;
        let mut is_primary = false;

        if is_active {
            let mode_idx = unsafe { path.sourceInfo.Anonymous.modeInfoIdx };
            if mode_idx != DISPLAYCONFIG_PATH_MODE_IDX_INVALID
                && (mode_idx as usize) < raw.modes.len()
            {
                let mode = &raw.modes[mode_idx as usize];
                if mode.infoType == DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE {
                    let src = unsafe { mode.Anonymous.sourceMode };
                    width = src.width;
                    height = src.height;
                    x = src.position.x;
                    y = src.position.y;
                    is_primary = x == 0 && y == 0;
                }
            }
        }

        let refresh_hz = if is_active && path.targetInfo.refreshRate.Denominator > 0 {
            ((path.targetInfo.refreshRate.Numerator as f64)
                / (path.targetInfo.refreshRate.Denominator as f64))
                .round() as u32
        } else {
            0
        };

        let sk = (
            path.sourceInfo.adapterId.LowPart,
            path.sourceInfo.adapterId.HighPart,
            path.sourceInfo.id,
        );
        let clone_group = if is_active {
            clone_group_ids.get(&sk).copied()
        } else {
            None
        };

        let available_hz = if is_active {
            enumerate_available_hz(&gdi_name, width, height)
        } else {
            Vec::new()
        };

        monitors.push(MonitorInfo {
            id: key.clone(),
            index: idx + 1,
            name,
            gdi_name,
            connector,
            enabled: is_active,
            is_primary,
            width,
            height,
            x,
            y,
            refresh_hz,
            available_hz,
            clone_group,
            cloned_with: Vec::new(),
            adapter_low: path.targetInfo.adapterId.LowPart,
            adapter_high: path.targetInfo.adapterId.HighPart,
            target_id: path.targetInfo.id,
            source_id: if is_active {
                Some(path.sourceInfo.id)
            } else {
                None
            },
        });
    }

    // Sort cleanly: active monitors left-to-right by x (then y), then disabled monitors by target_id
    monitors.sort_by(|a, b| match (a.enabled, b.enabled) {
        (true, false) => std::cmp::Ordering::Less,
        (false, true) => std::cmp::Ordering::Greater,
        (true, true) => a
            .x
            .cmp(&b.x)
            .then(a.y.cmp(&b.y))
            .then(a.target_id.cmp(&b.target_id)),
        (false, false) => a.target_id.cmp(&b.target_id),
    });

    // Re-number 1..N after sorting and populate cloned_with labels
    for (i, m) in monitors.iter_mut().enumerate() {
        m.index = i + 1;
    }

    let group_names: HashMap<u32, Vec<(String, String)>> = {
        let mut map: HashMap<u32, Vec<(String, String)>> = HashMap::new();
        for m in &monitors {
            if let Some(g) = m.clone_group {
                map.entry(g)
                    .or_default()
                    .push((m.id.clone(), format!("#{} {}", m.index, m.name)));
            }
        }
        map
    };

    for m in &mut monitors {
        if let Some(g) = m.clone_group {
            if let Some(members) = group_names.get(&g) {
                m.cloned_with = members
                    .iter()
                    .filter(|(id, _)| id != &m.id)
                    .map(|(_, label)| label.clone())
                    .collect();
            }
        }
    }

    let active_count = monitors.iter().filter(|m| m.enabled).count();
    let topology_summary = summarize_topology(&monitors);

    Ok(DisplayState {
        monitors,
        active_count,
        topology_summary,
    })
}

/// Picks an available path for `target_id_key` from `all_paths` whose `sourceInfo.id` is NOT in `used_sources`.
fn pick_unused_source_path(
    all_paths: &[DISPLAYCONFIG_PATH_INFO],
    target_id_key: &str,
    used_sources: &HashSet<(u32, i32, u32)>,
) -> Option<DISPLAYCONFIG_PATH_INFO> {
    all_paths
        .iter()
        .find(|p| {
            let key = target_key(p.targetInfo.adapterId, p.targetInfo.id);
            let sk = (
                p.sourceInfo.adapterId.LowPart,
                p.sourceInfo.adapterId.HighPart,
                p.sourceInfo.id,
            );
            key == target_id_key
                && (p.targetInfo.targetAvailable.as_bool()
                    || (p.flags & DISPLAYCONFIG_PATH_ACTIVE) != 0)
                && !used_sources.contains(&sk)
        })
        .copied()
}

/// Picks a path for `target_id_key` that uses a specific `(adapter, source_id)` (for cloning).
fn pick_shared_source_path(
    all_paths: &[DISPLAYCONFIG_PATH_INFO],
    target_id_key: &str,
    adapter: (u32, i32),
    source_id: u32,
) -> Option<DISPLAYCONFIG_PATH_INFO> {
    all_paths
        .iter()
        .find(|p| {
            let key = target_key(p.targetInfo.adapterId, p.targetInfo.id);
            key == target_id_key
                && luid_key(p.sourceInfo.adapterId) == adapter
                && p.sourceInfo.id == source_id
                && (p.targetInfo.targetAvailable.as_bool()
                    || (p.flags & DISPLAYCONFIG_PATH_ACTIVE) != 0)
        })
        .copied()
}

fn clear_mode_indices(path: &mut DISPLAYCONFIG_PATH_INFO) {
    path.flags |= DISPLAYCONFIG_PATH_ACTIVE;
    path.sourceInfo.Anonymous.modeInfoIdx = DISPLAYCONFIG_PATH_MODE_IDX_INVALID;
    path.targetInfo.Anonymous.modeInfoIdx = DISPLAYCONFIG_PATH_MODE_IDX_INVALID;
}

pub fn set_monitor_enabled(monitor_id: &str, enabled: bool) -> Result<(), String> {
    let state = query_display_state()?;
    if !enabled {
        can_disable_monitor(&state.monitors, monitor_id)?;
    }

    let target = state
        .monitors
        .iter()
        .find(|m| m.id == monitor_id)
        .ok_or_else(|| "Monitor não encontrado.".to_string())?;

    if target.enabled == enabled {
        return Ok(());
    }

    let raw = query_raw(false)?;
    let active_paths: Vec<DISPLAYCONFIG_PATH_INFO> = raw
        .paths
        .iter()
        .copied()
        .filter(|p| (p.flags & DISPLAYCONFIG_PATH_ACTIVE) != 0)
        .collect();

    if !enabled {
        let active_raw = query_raw(true)?;
        // Remove target from active paths, keeping exact modes of all remaining monitors
        let mut new_paths: Vec<DISPLAYCONFIG_PATH_INFO> = active_raw
            .paths
            .into_iter()
            .filter(|p| target_key(p.targetInfo.adapterId, p.targetInfo.id) != monitor_id)
            .collect();

        if new_paths.is_empty() {
            return Err("Não é possível desativar o único monitor ativo.".to_string());
        }

        let mut modes = active_raw.modes;
        if target.is_primary {
            let mut positions = Vec::new();
            let mut seen_mode_idx = HashSet::new();
            for p in &new_paths {
                let idx = unsafe { p.sourceInfo.Anonymous.modeInfoIdx };
                if idx != DISPLAYCONFIG_PATH_MODE_IDX_INVALID
                    && (idx as usize) < modes.len()
                    && seen_mode_idx.insert(idx)
                {
                    let m = &modes[idx as usize];
                    if m.infoType == DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE {
                        let s = unsafe { m.Anonymous.sourceMode };
                        positions.push((idx.to_string(), s.position.x, s.position.y));
                    }
                }
            }
            if let Some((first_key, _, _)) = positions.first().cloned() {
                if let Some(shifted) = compute_primary_shift(&positions, &first_key) {
                    for (idx_str, (nx, ny)) in shifted {
                        if let Ok(idx) = idx_str.parse::<usize>() {
                            modes[idx].Anonymous.sourceMode.position = POINTL { x: nx, y: ny };
                        }
                    }
                }
            }
        }

        for p in &mut new_paths {
            p.flags |= DISPLAYCONFIG_PATH_ACTIVE;
        }
        apply_paths(&new_paths, Some(&modes))
    } else {
        // Enable target in extended mode on an unused source id while PRESERVING
        // the exact source & target modes of every already-active monitor!
        let mut used_sources: HashSet<(u32, i32, u32)> = HashSet::new();
        for p in &active_paths {
            used_sources.insert((
                p.sourceInfo.adapterId.LowPart,
                p.sourceInfo.adapterId.HighPart,
                p.sourceInfo.id,
            ));
        }

        let mut new_path = pick_unused_source_path(&raw.paths, monitor_id, &used_sources)
            .ok_or_else(|| {
                "Nenhuma fonte de vídeo livre disponível na GPU para habilitar este monitor."
                    .to_string()
            })?;
        clear_mode_indices(&mut new_path);

        let mut new_paths: Vec<DISPLAYCONFIG_PATH_INFO> = active_paths;
        for p in &mut new_paths {
            p.flags |= DISPLAYCONFIG_PATH_ACTIVE;
        }
        new_paths.push(new_path);

        apply_paths(&new_paths, Some(&raw.modes))
    }
}

pub fn set_primary_monitor(monitor_id: &str) -> Result<(), String> {
    let state = query_display_state()?;
    let target = state
        .monitors
        .iter()
        .find(|m| m.id == monitor_id)
        .ok_or_else(|| "Monitor não encontrado.".to_string())?;

    if !target.enabled {
        // Enable it first, then set primary
        set_monitor_enabled(monitor_id, true)?;
    }

    let raw = query_raw(true)?;
    let mut modes = raw.modes.clone();

    let mut target_mode_idx: Option<u32> = None;
    let mut positions: Vec<(String, i32, i32)> = Vec::new();
    let mut seen_mode_idx = HashSet::new();

    for p in &raw.paths {
        let idx = unsafe { p.sourceInfo.Anonymous.modeInfoIdx };
        if idx == DISPLAYCONFIG_PATH_MODE_IDX_INVALID || (idx as usize) >= modes.len() {
            continue;
        }
        let key = target_key(p.targetInfo.adapterId, p.targetInfo.id);
        if key == monitor_id {
            target_mode_idx = Some(idx);
        }
        if seen_mode_idx.insert(idx) && modes[idx as usize].infoType == DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE {
            let s = unsafe { modes[idx as usize].Anonymous.sourceMode };
            positions.push((idx.to_string(), s.position.x, s.position.y));
        }
    }

    let primary_idx = target_mode_idx
        .ok_or_else(|| "Não foi possível localizar o modo de vídeo do monitor.".to_string())?;
    let shifted = compute_primary_shift(&positions, &primary_idx.to_string())
        .ok_or_else(|| "Falha ao recalcular posições para o novo monitor principal.".to_string())?;

    for (idx_str, (nx, ny)) in shifted {
        if let Ok(idx) = idx_str.parse::<usize>() {
            modes[idx].Anonymous.sourceMode.position = POINTL { x: nx, y: ny };
        }
    }

    apply_paths(&raw.paths, Some(&modes))
}

pub fn duplicate_monitor_with(monitor_id: &str, host_id: &str) -> Result<(), String> {
    if monitor_id == host_id {
        return Err("Escolha um monitor diferente para duplicar.".to_string());
    }

    let state = query_display_state()?;
    let host = state
        .monitors
        .iter()
        .find(|m| m.id == host_id)
        .ok_or_else(|| "Monitor de destino não encontrado.".to_string())?;

    if !host.enabled {
        return Err("O monitor escolhido para duplicar precisa estar ativo.".to_string());
    }

    let target = state
        .monitors
        .iter()
        .find(|m| m.id == monitor_id)
        .ok_or_else(|| "Monitor não encontrado.".to_string())?;

    if (target.adapter_low, target.adapter_high) != (host.adapter_low, host.adapter_high) {
        return Err("Duplicação requer que ambos os monitores estejam na mesma placa de vídeo.".to_string());
    }

    let host_source_id = host
        .source_id
        .ok_or_else(|| "Fonte de vídeo do monitor principal indisponível.".to_string())?;

    let raw = query_raw(false)?;
    let mut cloned_path = pick_shared_source_path(
        &raw.paths,
        monitor_id,
        (host.adapter_low, host.adapter_high),
        host_source_id,
    )
    .ok_or_else(|| "Não foi possível criar o caminho duplicado entre estes monitores.".to_string())?;
    clear_mode_indices(&mut cloned_path);

    let mut new_paths: Vec<DISPLAYCONFIG_PATH_INFO> = raw
        .paths
        .iter()
        .copied()
        .filter(|p| {
            (p.flags & DISPLAYCONFIG_PATH_ACTIVE) != 0
                && target_key(p.targetInfo.adapterId, p.targetInfo.id) != monitor_id
        })
        .map(|mut p| {
            clear_mode_indices(&mut p);
            p
        })
        .collect();
    new_paths.push(cloned_path);

    apply_paths(&new_paths, None)
}

pub fn extend_monitor(monitor_id: &str) -> Result<(), String> {
    let state = query_display_state()?;
    let target = state
        .monitors
        .iter()
        .find(|m| m.id == monitor_id)
        .ok_or_else(|| "Monitor não encontrado.".to_string())?;

    if !target.enabled {
        return set_monitor_enabled(monitor_id, true);
    }

    if target.clone_group.is_none() {
        // Already extended independently
        return Ok(());
    }

    let raw = query_raw(false)?;
    let other_active: Vec<DISPLAYCONFIG_PATH_INFO> = raw
        .paths
        .iter()
        .copied()
        .filter(|p| {
            (p.flags & DISPLAYCONFIG_PATH_ACTIVE) != 0
                && target_key(p.targetInfo.adapterId, p.targetInfo.id) != monitor_id
        })
        .collect();

    let mut used_sources: HashSet<(u32, i32, u32)> = HashSet::new();
    for p in &other_active {
        used_sources.insert((
            p.sourceInfo.adapterId.LowPart,
            p.sourceInfo.adapterId.HighPart,
            p.sourceInfo.id,
        ));
    }

    let mut separated_path = pick_unused_source_path(&raw.paths, monitor_id, &used_sources)
        .ok_or_else(|| {
            "Nenhuma fonte de vídeo livre disponível para estender este monitor.".to_string()
        })?;
    clear_mode_indices(&mut separated_path);

    let mut new_paths: Vec<DISPLAYCONFIG_PATH_INFO> = other_active;
    for p in &mut new_paths {
        p.flags |= DISPLAYCONFIG_PATH_ACTIVE;
    }
    new_paths.push(separated_path);

    apply_paths(&new_paths, Some(&raw.modes))
}

pub fn extend_all() -> Result<(), String> {
    let state = query_display_state()?;
    let raw = query_raw(false)?;
    let mut used_sources: HashSet<(u32, i32, u32)> = HashSet::new();
    let mut new_paths: Vec<DISPLAYCONFIG_PATH_INFO> = Vec::new();
    let mut already_added: HashSet<String> = HashSet::new();

    // Pass 1: Keep already-active monitors that have distinct sources with their exact current modes
    for p in &raw.paths {
        if (p.flags & DISPLAYCONFIG_PATH_ACTIVE) != 0 {
            let key = target_key(p.targetInfo.adapterId, p.targetInfo.id);
            let sk = (
                p.sourceInfo.adapterId.LowPart,
                p.sourceInfo.adapterId.HighPart,
                p.sourceInfo.id,
            );
            if already_added.insert(key) && used_sources.insert(sk) {
                let mut kept = *p;
                kept.flags |= DISPLAYCONFIG_PATH_ACTIVE;
                new_paths.push(kept);
            }
        }
    }

    // Pass 2: Add disabled or cloned monitors on unused sources
    for m in &state.monitors {
        if already_added.contains(&m.id) {
            continue;
        }
        if let Some(mut p) = pick_unused_source_path(&raw.paths, &m.id, &used_sources) {
            used_sources.insert((
                p.sourceInfo.adapterId.LowPart,
                p.sourceInfo.adapterId.HighPart,
                p.sourceInfo.id,
            ));
            clear_mode_indices(&mut p);
            new_paths.push(p);
        }
    }

    if !new_paths.is_empty() {
        if apply_paths(&new_paths, Some(&raw.modes)).is_ok() {
            return Ok(());
        }
    }

    let res = unsafe { SetDisplayConfig(None, None, SDC_APPLY | SDC_TOPOLOGY_EXTEND) };
    if res == 0 {
        Ok(())
    } else {
        Err(format!("Falha ao estender todos os monitores (código {})", res))
    }
}

pub fn duplicate_all() -> Result<(), String> {
    let state = query_display_state()?;
    let raw = query_raw(false)?;

    // Group monitors by adapter and share the primary monitor's source (or source 0) per adapter
    let mut adapter_source: HashMap<(u32, i32), u32> = HashMap::new();
    for m in &state.monitors {
        let ak = (m.adapter_low, m.adapter_high);
        if m.is_primary {
            if let Some(sid) = m.source_id {
                adapter_source.insert(ak, sid);
            }
        }
    }

    let mut new_paths: Vec<DISPLAYCONFIG_PATH_INFO> = Vec::new();
    for m in &state.monitors {
        let ak = (m.adapter_low, m.adapter_high);
        let sid = *adapter_source.entry(ak).or_insert_with(|| m.source_id.unwrap_or(0));
        if let Some(mut p) = pick_shared_source_path(&raw.paths, &m.id, ak, sid) {
            clear_mode_indices(&mut p);
            new_paths.push(p);
        }
    }

    if !new_paths.is_empty() {
        if apply_paths(&new_paths, None).is_ok() {
            return Ok(());
        }
    }

    let res = unsafe { SetDisplayConfig(None, None, SDC_APPLY | SDC_TOPOLOGY_CLONE) };
    if res == 0 {
        Ok(())
    } else {
        Err(format!("Falha ao duplicar todos os monitores (código {})", res))
    }
}

pub fn solo_monitor(monitor_id: &str) -> Result<(), String> {
    // If target is already active, preserve its exact mode (resolution & Hz) and just recenter to (0, 0)
    let active_raw = query_raw(true)?;
    if let Some(mut solo_path) = active_raw
        .paths
        .iter()
        .copied()
        .find(|p| target_key(p.targetInfo.adapterId, p.targetInfo.id) == monitor_id)
    {
        let mut modes = active_raw.modes;
        let src_idx = unsafe { solo_path.sourceInfo.Anonymous.modeInfoIdx };
        if src_idx != DISPLAYCONFIG_PATH_MODE_IDX_INVALID
            && (src_idx as usize) < modes.len()
            && modes[src_idx as usize].infoType == DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE
        {
            modes[src_idx as usize].Anonymous.sourceMode.position = POINTL { x: 0, y: 0 };
        }
        solo_path.flags |= DISPLAYCONFIG_PATH_ACTIVE;
        return apply_paths(&[solo_path], Some(&modes));
    }

    let raw = query_raw(false)?;
    let mut solo_path = raw
        .paths
        .iter()
        .copied()
        .find(|p| {
            p.targetInfo.targetAvailable.as_bool()
                && target_key(p.targetInfo.adapterId, p.targetInfo.id) == monitor_id
        })
        .ok_or_else(|| "Monitor não encontrado para modo exclusivo.".to_string())?;

    clear_mode_indices(&mut solo_path);
    apply_paths(&[solo_path], None)
}

pub fn move_monitor_order(monitor_id: &str, move_left: bool) -> Result<(), String> {
    let raw = query_raw(true)?;
    let mut modes = raw.modes.clone();

    let mut target_mode_idx: Option<u32> = None;
    let mut unique_sources: Vec<(u32, i32, i32, u32, bool)> = Vec::new();
    let mut seen_mode_idx = HashSet::new();

    for p in &raw.paths {
        let idx = unsafe { p.sourceInfo.Anonymous.modeInfoIdx };
        if idx == DISPLAYCONFIG_PATH_MODE_IDX_INVALID || (idx as usize) >= modes.len() {
            continue;
        }
        let key = target_key(p.targetInfo.adapterId, p.targetInfo.id);
        if key == monitor_id {
            target_mode_idx = Some(idx);
        }
        if seen_mode_idx.insert(idx) && modes[idx as usize].infoType == DISPLAYCONFIG_MODE_INFO_TYPE_SOURCE {
            let s = unsafe { modes[idx as usize].Anonymous.sourceMode };
            let is_primary = s.position.x == 0 && s.position.y == 0;
            unique_sources.push((idx, s.position.x, s.position.y, s.width, is_primary));
        }
    }

    if unique_sources.len() < 2 {
        return Err("Ative pelo menos 2 monitores estendidos para reordenar posições.".to_string());
    }

    let target_idx = target_mode_idx
        .ok_or_else(|| "Monitor precisa estar ativo para alterar a posição.".to_string())?;

    unique_sources.sort_by_key(|(_, x, y, _, _)| (*x, *y));
    let ordered: Vec<(String, u32, i32, bool)> = unique_sources
        .iter()
        .map(|(idx, _, y, w, prim)| (idx.to_string(), *w, *y, *prim))
        .collect();

    let shifted = compute_reordered_positions(&ordered, &target_idx.to_string(), move_left)
        .ok_or_else(|| "Este monitor já está na extremidade escolhida.".to_string())?;

    for (idx_str, (nx, ny)) in shifted {
        if let Ok(idx) = idx_str.parse::<usize>() {
            modes[idx].Anonymous.sourceMode.position = POINTL { x: nx, y: ny };
        }
    }

    apply_paths(&raw.paths, Some(&modes))
}

pub fn apply_monitor_preset(entries: &[MonitorPresetEntry]) -> Result<(), String> {
    let enabled_entries: Vec<&MonitorPresetEntry> =
        entries.iter().filter(|e| e.enabled).collect();
    if enabled_entries.is_empty() {
        return Err("O perfil não possui nenhum monitor ativo.".to_string());
    }

    let raw = query_raw(false)?;
    let mut used_sources: HashSet<(u32, i32, u32)> = HashSet::new();
    let mut assigned_source: HashMap<String, ((u32, i32), u32)> = HashMap::new();
    let mut new_paths: Vec<DISPLAYCONFIG_PATH_INFO> = Vec::new();

    // Pass 1: Assign distinct sources to non-cloned (independent/host) monitors
    for entry in &enabled_entries {
        if entry.clone_with.is_none() {
            if let Some(mut p) = pick_unused_source_path(&raw.paths, &entry.id, &used_sources) {
                let ak = luid_key(p.sourceInfo.adapterId);
                let sid = p.sourceInfo.id;
                used_sources.insert((ak.0, ak.1, sid));
                assigned_source.insert(entry.id.clone(), (ak, sid));
                clear_mode_indices(&mut p);
                new_paths.push(p);
            }
        }
    }

    // Pass 2: Assign cloned monitors to their host's source (or fallback to an unused source)
    for entry in &enabled_entries {
        if let Some(host_id) = &entry.clone_with {
            let path_opt = assigned_source
                .get(host_id)
                .and_then(|(ak, sid)| pick_shared_source_path(&raw.paths, &entry.id, *ak, *sid))
                .or_else(|| pick_unused_source_path(&raw.paths, &entry.id, &used_sources));

            if let Some(mut p) = path_opt {
                let ak = luid_key(p.sourceInfo.adapterId);
                used_sources.insert((ak.0, ak.1, p.sourceInfo.id));
                clear_mode_indices(&mut p);
                new_paths.push(p);
            }
        }
    }

    if new_paths.is_empty() {
        return Err("Nenhum monitor do perfil está conectado atualmente.".to_string());
    }

    apply_paths(&new_paths, None)?;

    // Apply primary monitor if specified
    if let Some(primary) = enabled_entries.iter().find(|e| e.is_primary) {
        let _ = set_primary_monitor(&primary.id);
    }

    Ok(())
}
