use crate::display::MonitorPresetEntry;
use crate::system::SystemPresetSnapshot;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SavedPreset {
    pub id: String,
    pub name: String,
    pub monitors: Vec<MonitorPresetEntry>,
    pub audio_device_id: Option<String>,
    pub audio_device_name: Option<String>,
    #[serde(default)]
    pub system: Option<SystemPresetSnapshot>,
    pub summary: String,
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
struct PresetStore {
    presets: Vec<SavedPreset>,
}

pub fn default_presets_path() -> PathBuf {
    let base = dirs::config_dir().unwrap_or_else(|| PathBuf::from("."));
    base.join("controlador-monitor").join("presets.json")
}

pub fn load_presets_from(path: &Path) -> Vec<SavedPreset> {
    let Ok(content) = fs::read_to_string(path) else {
        return Vec::new();
    };
    serde_json::from_str::<PresetStore>(&content)
        .map(|s| s.presets)
        .unwrap_or_default()
}

pub fn save_presets_to(path: &Path, presets: &[SavedPreset]) -> Result<(), String> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)
            .map_err(|e| format!("Falha ao criar pasta de configuração: {}", e))?;
    }
    let store = PresetStore {
        presets: presets.to_vec(),
    };
    let json = serde_json::to_string_pretty(&store)
        .map_err(|e| format!("Falha ao serializar perfis: {}", e))?;
    fs::write(path, json).map_err(|e| format!("Falha ao salvar perfis: {}", e))
}

pub fn load_presets() -> Vec<SavedPreset> {
    load_presets_from(&default_presets_path())
}

pub fn upsert_preset(preset: SavedPreset) -> Result<Vec<SavedPreset>, String> {
    let path = default_presets_path();
    let mut list = load_presets_from(&path);
    if let Some(existing) = list.iter_mut().find(|p| p.id == preset.id) {
        *existing = preset;
    } else {
        list.push(preset);
    }
    save_presets_to(&path, &list)?;
    Ok(list)
}

pub fn delete_preset(preset_id: &str) -> Result<Vec<SavedPreset>, String> {
    let path = default_presets_path();
    let mut list = load_presets_from(&path);
    list.retain(|p| p.id != preset_id);
    save_presets_to(&path, &list)?;
    Ok(list)
}

pub fn slug_id(name: &str) -> String {
    let clean: String = name
        .to_lowercase()
        .chars()
        .map(|c| if c.is_ascii_alphanumeric() { c } else { '-' })
        .collect();
    let trimmed = clean.trim_matches('-');
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    if trimmed.is_empty() {
        format!("perfil-{}", ts)
    } else {
        format!("{}-{}", trimmed, ts % 100_000)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn roundtrip_presets_to_disk() {
        let dir = std::env::temp_dir().join("controlador_monitor_test_presets");
        let _ = fs::remove_dir_all(&dir);
        let file = dir.join("presets.json");

        let preset = SavedPreset {
            id: "trabalho-1".to_string(),
            name: "Trabalho".to_string(),
            monitors: vec![MonitorPresetEntry {
                id: "1:0:4352".to_string(),
                enabled: true,
                is_primary: true,
                clone_with: None,
            }],
            audio_device_id: Some("{dev-1}".to_string()),
            audio_device_name: Some("Headset".to_string()),
            system: None,
            summary: "Estendido (3 monitores)".to_string(),
        };

        save_presets_to(&file, &[preset]).unwrap();
        let loaded = load_presets_from(&file);
        assert_eq!(loaded.len(), 1);
        assert_eq!(loaded[0].name, "Trabalho");
        assert_eq!(loaded[0].audio_device_name.as_deref(), Some("Headset"));

        let _ = fs::remove_dir_all(&dir);
    }
}
