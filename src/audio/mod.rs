pub mod policy_config;
pub mod win32;

use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppAudioSession {
    pub session_id: String,
    pub device_id: String,
    pub pid: u32,
    pub name: String,
    pub volume: u32, // 0..=100
    pub muted: bool,
    pub active: bool,
    pub is_system: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioDevice {
    pub id: String,
    pub name: String,
    pub short_name: String,
    pub subtitle: String,
    pub icon_kind: String, // "headphones" | "monitor" | "speaker" | "usb" | "mic"
    pub is_default: bool,
    pub is_input: bool,
    pub volume: u32, // 0..=100
    pub muted: bool,
    pub sessions: Vec<AppAudioSession>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AudioState {
    pub outputs: Vec<AudioDevice>,
    pub inputs: Vec<AudioDevice>,
    pub default_output_id: Option<String>,
    pub default_input_id: Option<String>,
}

/// Splits a Windows friendly device name like "Alto-falantes (Dispositivo de áudio USB)"
/// into `(short_name, subtitle)`.
pub fn split_device_name(friendly: &str) -> (String, String) {
    if let Some(open) = friendly.find('(') {
        if let Some(close) = friendly.rfind(')') {
            if close > open {
                let main = friendly[..open].trim().to_string();
                let sub = friendly[open + 1..close].trim().to_string();
                if !main.is_empty() {
                    return (main, sub);
                }
            }
        }
    }
    (friendly.trim().to_string(), String::new())
}

/// Picks a clean icon category from a device name & direction.
pub fn infer_icon_kind(friendly: &str, is_input: bool) -> String {
    if is_input {
        return "mic".to_string();
    }
    let lower = friendly.to_lowercase();
    if lower.contains("headphone")
        || lower.contains("headset")
        || lower.contains("fone")
        || lower.contains("earphone")
        || lower.contains("airpod")
        || lower.contains("buds")
        || lower.contains("hyperx")
        || lower.contains("logitech")
        || lower.contains("razer")
        || lower.contains("corsair")
        || lower.contains("steelseries")
        || lower.contains("fuxi")
        || lower.contains("havit")
        || lower.contains("fifine")
        || lower.contains("astro")
    {
        "headphones".to_string()
    } else if lower.contains("nvidia")
        || lower.contains("amd high definition")
        || lower.contains("hdmi")
        || lower.contains("displayport")
        || lower.contains("samsung")
        || lower.contains("aoc")
        || lower.contains("dell")
        || lower.contains("lg ")
        || lower.contains("monitor")
        || lower.contains("tv")
    {
        "monitor".to_string()
    } else if lower.contains("usb") || lower.contains("dac") {
        "usb".to_string()
    } else {
        "speaker".to_string()
    }
}

/// Turns a raw executable stem (e.g., "chrome", "Spotify", "VALORANT-Win64-Shipping") into a friendly app label.
pub fn prettify_process_name(exe_stem: &str) -> String {
    let lower = exe_stem.to_lowercase();
    let cleaned = lower
        .strip_suffix("-win64-shipping")
        .or_else(|| lower.strip_suffix("-win32-shipping"))
        .unwrap_or(&lower);
    match cleaned {
        "chrome" => "Google Chrome".to_string(),
        "msedge" => "Microsoft Edge".to_string(),
        "firefox" => "Firefox".to_string(),
        "brave" => "Brave".to_string(),
        "opera" => "Opera".to_string(),
        "discord" => "Discord".to_string(),
        "spotify" => "Spotify".to_string(),
        "vlc" => "VLC".to_string(),
        "obs64" | "obs32" => "OBS Studio".to_string(),
        "steam" | "steamwebhelper" => "Steam".to_string(),
        "whatsapp" => "WhatsApp".to_string(),
        "telegram" => "Telegram".to_string(),
        "teams" | "ms-teams" => "Microsoft Teams".to_string(),
        "code" => "VS Code".to_string(),
        "valorant" => "VALORANT".to_string(),
        other => {
            let mut chars = other.chars();
            match chars.next() {
                None => "Aplicativo".to_string(),
                Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
            }
        }
    }
}

pub fn get_audio_state() -> Result<AudioState, String> {
    win32::query_audio_state()
}

pub fn set_default_device(device_id: &str) -> Result<AudioState, String> {
    win32::set_default_device(device_id)?;
    win32::query_audio_state()
}

pub fn set_device_volume(device_id: &str, volume_percent: u32) -> Result<(), String> {
    win32::set_device_volume(device_id, volume_percent)
}

pub fn set_device_mute(device_id: &str, muted: bool) -> Result<(), String> {
    win32::set_device_mute(device_id, muted)
}

pub fn set_session_volume(
    device_id: &str,
    session_id: &str,
    volume_percent: u32,
) -> Result<(), String> {
    win32::set_session_volume(device_id, session_id, volume_percent)
}

pub fn set_session_mute(device_id: &str, session_id: &str, muted: bool) -> Result<(), String> {
    win32::set_session_mute(device_id, session_id, muted)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_windows_device_names() {
        let (short, sub) = split_device_name("Alto-falantes (Dispositivo de áudio USB)");
        assert_eq!(short, "Alto-falantes");
        assert_eq!(sub, "Dispositivo de áudio USB");

        let (short2, sub2) = split_device_name("Simple Device");
        assert_eq!(short2, "Simple Device");
        assert_eq!(sub2, "");
    }

    #[test]
    fn infers_device_icon_kinds() {
        assert_eq!(infer_icon_kind("24G2W1G4 (NVIDIA High Definition Audio)", false), "monitor");
        assert_eq!(infer_icon_kind("Headset Earphone (HyperX Cloud)", false), "headphones");
        assert_eq!(infer_icon_kind("Microfone (USB Audio)", true), "mic");
    }

    #[test]
    fn prettifies_known_processes() {
        assert_eq!(prettify_process_name("chrome"), "Google Chrome");
        assert_eq!(prettify_process_name("discord"), "Discord");
        assert_eq!(prettify_process_name("VALORANT-Win64-Shipping"), "VALORANT");
    }
}
