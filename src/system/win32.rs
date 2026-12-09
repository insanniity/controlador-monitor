use super::{format_guid, parse_guid, PowerPlan, SystemState};
use std::sync::atomic::{AtomicBool, Ordering};
use windows::Win32::Foundation::{
    LocalFree, ERROR_NO_MORE_ITEMS, ERROR_SUCCESS, HLOCAL, LPARAM, WPARAM,
};
use windows::Win32::System::Power::{
    PowerEnumerate, PowerGetActiveScheme, PowerReadFriendlyName, PowerSetActiveScheme,
    SetThreadExecutionState, ACCESS_SCHEME, ES_CONTINUOUS, ES_DISPLAY_REQUIRED, ES_SYSTEM_REQUIRED,
};
use windows::Win32::System::Registry::{
    RegCloseKey, RegCreateKeyExW, RegDeleteValueW, RegOpenKeyExW, RegQueryValueExW, RegSetValueExW,
    HKEY, HKEY_CURRENT_USER, KEY_READ, KEY_SET_VALUE, REG_DWORD, REG_OPTION_NON_VOLATILE, REG_SZ,
    REG_VALUE_TYPE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    SendMessageTimeoutW, SystemParametersInfoW, HWND_BROADCAST, SMTO_ABORTIFHUNG, SPIF_SENDCHANGE,
    SPIF_UPDATEINIFILE, SPI_GETMOUSE, SPI_GETMOUSESPEED, SPI_SETMOUSE, SPI_SETMOUSESPEED,
    WM_SETTINGCHANGE,
};
use windows_core::{GUID, HSTRING, PCWSTR};

static KEEP_AWAKE_ACTIVE: AtomicBool = AtomicBool::new(false);

const RUN_SUBKEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const RUN_VALUE_NAME: &str = "ControladorMonitor";
const GAMEBAR_SUBKEY: &str = "Software\\Microsoft\\GameBar";
const PUSH_SUBKEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\PushNotifications";
const PERSONALIZE_SUBKEY: &str =
    "Software\\Microsoft\\Windows\\CurrentVersion\\Themes\\Personalize";

fn utf16_bytes_to_string(buf: &[u8]) -> String {
    let words: Vec<u16> = buf
        .chunks_exact(2)
        .map(|c| u16::from_le_bytes([c[0], c[1]]))
        .collect();
    let len = words.iter().position(|&c| c == 0).unwrap_or(words.len());
    String::from_utf16_lossy(&words[..len]).trim().to_string()
}

fn enumerate_power_plans() -> (Vec<PowerPlan>, Option<String>) {
    let active_guid = unsafe {
        let mut ptr: *mut GUID = std::ptr::null_mut();
        if PowerGetActiveScheme(None, &mut ptr) == ERROR_SUCCESS && !ptr.is_null() {
            let s = format_guid(&*ptr);
            let _ = LocalFree(HLOCAL(ptr as *mut _));
            Some(s)
        } else {
            None
        }
    };

    let mut plans = Vec::new();
    let mut index = 0u32;

    loop {
        let mut guid = GUID::zeroed();
        let mut size = std::mem::size_of::<GUID>() as u32;
        let err = unsafe {
            PowerEnumerate(
                None,
                None,
                None,
                ACCESS_SCHEME,
                index,
                Some(&mut guid as *mut GUID as *mut u8),
                &mut size,
            )
        };
        if err == ERROR_NO_MORE_ITEMS {
            break;
        }
        if err != ERROR_SUCCESS {
            break;
        }

        let guid_str = format_guid(&guid);
        let name = read_power_plan_name(&guid).unwrap_or_else(|| guid_str.clone());
        let is_active = active_guid.as_deref() == Some(guid_str.as_str());

        plans.push(PowerPlan {
            guid: guid_str,
            name,
            is_active,
        });
        index += 1;
    }

    (plans, active_guid)
}

fn read_power_plan_name(guid: &GUID) -> Option<String> {
    let mut size = 0u32;
    let err = unsafe { PowerReadFriendlyName(None, Some(guid), None, None, None, &mut size) };
    if err != ERROR_SUCCESS || size == 0 {
        return None;
    }
    let mut buf = vec![0u8; size as usize];
    let err2 = unsafe {
        PowerReadFriendlyName(
            None,
            Some(guid),
            None,
            None,
            Some(buf.as_mut_ptr()),
            &mut size,
        )
    };
    if err2 != ERROR_SUCCESS {
        return None;
    }
    buf.truncate(size as usize);
    let name = utf16_bytes_to_string(&buf);
    if name.is_empty() {
        None
    } else {
        Some(name)
    }
}

pub fn set_power_plan(guid_str: &str) -> Result<(), String> {
    let guid = parse_guid(guid_str)?;
    let err = unsafe { PowerSetActiveScheme(None, Some(&guid)) };
    if err == ERROR_SUCCESS {
        Ok(())
    } else {
        Err(format!("Falha ao alterar plano de energia: {:?}", err))
    }
}

fn read_mouse_settings() -> (bool, u32) {
    let mut params = [0i32; 3];
    let accel = unsafe {
        if SystemParametersInfoW(
            SPI_GETMOUSE,
            0,
            Some(params.as_mut_ptr() as *mut _),
            windows::Win32::UI::WindowsAndMessaging::SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        )
        .is_ok()
        {
            params[2] != 0
        } else {
            false
        }
    };

    let mut speed = 10u32;
    unsafe {
        let _ = SystemParametersInfoW(
            SPI_GETMOUSESPEED,
            0,
            Some(&mut speed as *mut u32 as *mut _),
            windows::Win32::UI::WindowsAndMessaging::SYSTEM_PARAMETERS_INFO_UPDATE_FLAGS(0),
        );
    }

    (accel, speed.clamp(1, 20))
}

pub fn set_mouse_accel(enabled: bool) -> Result<(), String> {
    let mut params: [i32; 3] = if enabled { [6, 10, 1] } else { [0, 0, 0] };
    unsafe {
        SystemParametersInfoW(
            SPI_SETMOUSE,
            0,
            Some(params.as_mut_ptr() as *mut _),
            SPIF_UPDATEINIFILE | SPIF_SENDCHANGE,
        )
        .map_err(|e| format!("Falha ao alterar aceleração do mouse: {}", e))
    }
}

pub fn set_mouse_speed(speed: u32) -> Result<(), String> {
    let clamped = speed.clamp(1, 20) as usize;
    unsafe {
        SystemParametersInfoW(
            SPI_SETMOUSESPEED,
            0,
            Some(clamped as *mut _),
            SPIF_UPDATEINIFILE | SPIF_SENDCHANGE,
        )
        .map_err(|e| format!("Falha ao alterar velocidade do mouse: {}", e))
    }
}

fn read_hkcu_dword(subkey: &str, value_name: &str) -> Option<u32> {
    let subkey_w = HSTRING::from(subkey);
    let val_w = HSTRING::from(value_name);
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey_w.as_ptr()),
            0,
            KEY_READ,
            &mut hkey,
        ) != ERROR_SUCCESS
        {
            return None;
        }
        let mut data = 0u32;
        let mut size = std::mem::size_of::<u32>() as u32;
        let mut reg_type = REG_VALUE_TYPE::default();
        let res = RegQueryValueExW(
            hkey,
            PCWSTR(val_w.as_ptr()),
            None,
            Some(&mut reg_type),
            Some(&mut data as *mut u32 as *mut u8),
            Some(&mut size),
        );
        let _ = RegCloseKey(hkey);
        if res == ERROR_SUCCESS && reg_type == REG_DWORD {
            Some(data)
        } else {
            None
        }
    }
}

fn write_hkcu_dword(subkey: &str, value_name: &str, data: u32) -> Result<(), String> {
    let subkey_w = HSTRING::from(subkey);
    let val_w = HSTRING::from(value_name);
    unsafe {
        let mut hkey = HKEY::default();
        let err = RegCreateKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey_w.as_ptr()),
            0,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut hkey,
            None,
        );
        if err != ERROR_SUCCESS {
            return Err(format!("Falha ao abrir chave do Registro: {:?}", err));
        }
        let bytes = data.to_le_bytes();
        let res = RegSetValueExW(hkey, PCWSTR(val_w.as_ptr()), 0, REG_DWORD, Some(&bytes));
        let _ = RegCloseKey(hkey);
        if res == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(format!("Falha ao gravar valor no Registro: {:?}", res))
        }
    }
}

fn read_auto_start() -> bool {
    let subkey_w = HSTRING::from(RUN_SUBKEY);
    let val_w = HSTRING::from(RUN_VALUE_NAME);
    unsafe {
        let mut hkey = HKEY::default();
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey_w.as_ptr()),
            0,
            KEY_READ,
            &mut hkey,
        ) != ERROR_SUCCESS
        {
            return false;
        }
        let mut size = 0u32;
        let res = RegQueryValueExW(
            hkey,
            PCWSTR(val_w.as_ptr()),
            None,
            None,
            None,
            Some(&mut size),
        );
        let _ = RegCloseKey(hkey);
        res == ERROR_SUCCESS && size > 0
    }
}

pub fn set_auto_start(enabled: bool) -> Result<(), String> {
    let subkey_w = HSTRING::from(RUN_SUBKEY);
    let val_w = HSTRING::from(RUN_VALUE_NAME);
    unsafe {
        let mut hkey = HKEY::default();
        let err = RegCreateKeyExW(
            HKEY_CURRENT_USER,
            PCWSTR(subkey_w.as_ptr()),
            0,
            None,
            REG_OPTION_NON_VOLATILE,
            KEY_SET_VALUE,
            None,
            &mut hkey,
            None,
        );
        if err != ERROR_SUCCESS {
            return Err(format!("Falha ao configurar inicialização: {:?}", err));
        }

        let res = if enabled {
            let exe = std::env::current_exe()
                .map_err(|e| format!("Falha ao obter caminho do executável: {}", e))?;
            let quoted = format!("\"{}\"", exe.display());
            let wide: Vec<u16> = quoted.encode_utf16().chain(std::iter::once(0)).collect();
            let bytes: Vec<u8> = wide.iter().flat_map(|w| w.to_le_bytes()).collect();
            RegSetValueExW(hkey, PCWSTR(val_w.as_ptr()), 0, REG_SZ, Some(&bytes))
        } else {
            let r = RegDeleteValueW(hkey, PCWSTR(val_w.as_ptr()));
            if r.0 == 2 {
                // ERROR_FILE_NOT_FOUND — already disabled
                ERROR_SUCCESS
            } else {
                r
            }
        };

        let _ = RegCloseKey(hkey);
        if res == ERROR_SUCCESS {
            Ok(())
        } else {
            Err(format!("Falha ao atualizar Registro Run: {:?}", res))
        }
    }
}

pub fn set_game_mode(enabled: bool) -> Result<(), String> {
    write_hkcu_dword(GAMEBAR_SUBKEY, "AutoGameModeEnabled", if enabled { 1 } else { 0 })
}

pub fn set_dnd_notifications(enabled: bool) -> Result<(), String> {
    // ToastEnabled = 0 disables toast notifications (Do Not Disturb ON)
    write_hkcu_dword(PUSH_SUBKEY, "ToastEnabled", if enabled { 0 } else { 1 })
}

pub fn set_dark_theme(dark: bool) -> Result<(), String> {
    let val = if dark { 0 } else { 1 };
    write_hkcu_dword(PERSONALIZE_SUBKEY, "AppsUseLightTheme", val)?;
    write_hkcu_dword(PERSONALIZE_SUBKEY, "SystemUsesLightTheme", val)?;
    // Broadcast ImmersiveColorSet so Explorer & apps react immediately
    let param = HSTRING::from("ImmersiveColorSet");
    unsafe {
        let mut _result = 0usize;
        let _ = SendMessageTimeoutW(
            HWND_BROADCAST,
            WM_SETTINGCHANGE,
            WPARAM(0),
            LPARAM(param.as_ptr() as isize),
            SMTO_ABORTIFHUNG,
            500,
            Some(&mut _result),
        );
    }
    Ok(())
}

pub fn set_keep_awake(enabled: bool) -> Result<(), String> {
    let flags = if enabled {
        ES_CONTINUOUS | ES_SYSTEM_REQUIRED | ES_DISPLAY_REQUIRED
    } else {
        ES_CONTINUOUS
    };
    let prev = unsafe { SetThreadExecutionState(flags) };
    if prev.0 == 0 {
        return Err("Falha ao ajustar estado de suspensão do Windows.".to_string());
    }
    KEEP_AWAKE_ACTIVE.store(enabled, Ordering::Relaxed);
    Ok(())
}

pub fn query_system_state() -> SystemState {
    let (power_plans, active_power_guid) = enumerate_power_plans();
    let (mouse_accel, mouse_speed) = read_mouse_settings();
    let game_mode = read_hkcu_dword(GAMEBAR_SUBKEY, "AutoGameModeEnabled").unwrap_or(1) != 0;
    let dnd_notifications = read_hkcu_dword(PUSH_SUBKEY, "ToastEnabled").unwrap_or(1) == 0;
    let dark_theme = read_hkcu_dword(PERSONALIZE_SUBKEY, "AppsUseLightTheme").unwrap_or(0) == 0;
    let keep_awake = KEEP_AWAKE_ACTIVE.load(Ordering::Relaxed);
    let auto_start = read_auto_start();

    SystemState {
        power_plans,
        active_power_guid,
        mouse_accel,
        mouse_speed,
        game_mode,
        dnd_notifications,
        dark_theme,
        keep_awake,
        auto_start,
    }
}
