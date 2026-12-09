use super::{
    infer_icon_kind, policy_config, prettify_process_name, split_device_name, AppAudioSession,
    AudioDevice, AudioState,
};
use std::path::Path;
use windows::Win32::Devices::FunctionDiscovery::PKEY_Device_FriendlyName;
use windows::Win32::Foundation::{CloseHandle, BOOL, RPC_E_CHANGED_MODE, S_FALSE, S_OK};
use windows::Win32::Media::Audio::Endpoints::IAudioEndpointVolume;
use windows::Win32::Media::Audio::{
    eCapture, eConsole, eRender, AudioSessionStateActive, AudioSessionStateExpired, EDataFlow,
    IAudioSessionControl2, IAudioSessionManager2, IMMDevice, IMMDeviceEnumerator,
    ISimpleAudioVolume, MMDeviceEnumerator, DEVICE_STATE_ACTIVE,
};
use windows::Win32::System::Com::StructuredStorage::PropVariantClear;
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, CLSCTX_ALL,
    COINIT_APARTMENTTHREADED, STGM_READ,
};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows_core::{HSTRING, Interface, PCWSTR, PWSTR};

struct ComGuard {
    should_uninit: bool,
}

impl ComGuard {
    fn init() -> Result<Self, String> {
        let hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        if hr == S_OK || hr == S_FALSE {
            Ok(Self { should_uninit: true })
        } else if hr == RPC_E_CHANGED_MODE {
            // COM is already initialized on this thread in another apartment model; that's fine.
            Ok(Self { should_uninit: false })
        } else {
            Err(format!("CoInitializeEx falhou: {:?}", hr))
        }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.should_uninit {
            unsafe { CoUninitialize() };
        }
    }
}

fn pwstr_to_string_and_free(ptr: PWSTR) -> String {
    if ptr.is_null() {
        return String::new();
    }
    let s = unsafe { ptr.to_string().unwrap_or_default() };
    unsafe { CoTaskMemFree(Some(ptr.0 as *const _)) };
    s
}

fn get_device_id(device: &IMMDevice) -> Result<String, String> {
    let ptr = unsafe {
        device
            .GetId()
            .map_err(|e| format!("IMMDevice::GetId falhou: {}", e))?
    };
    Ok(pwstr_to_string_and_free(ptr))
}

fn get_device_friendly_name(device: &IMMDevice) -> String {
    unsafe {
        let Ok(store) = device.OpenPropertyStore(STGM_READ) else {
            return "Dispositivo de áudio".to_string();
        };
        let Ok(mut pv) = store.GetValue(&PKEY_Device_FriendlyName) else {
            return "Dispositivo de áudio".to_string();
        };
        let result = pv.to_string();
        let _ = PropVariantClear(&mut pv);
        if result.trim().is_empty() {
            "Dispositivo de áudio".to_string()
        } else {
            result.trim().to_string()
        }
    }
}

fn get_process_friendly_name(pid: u32) -> Option<String> {
    if pid == 0 {
        return None;
    }
    unsafe {
        let handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?;
        let mut buf = vec![0u16; 512];
        let mut size = buf.len() as u32;
        let ok = QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            PWSTR(buf.as_mut_ptr()),
            &mut size,
        );
        let _ = CloseHandle(handle);
        if ok.is_err() || size == 0 {
            return None;
        }
        let full_path = String::from_utf16_lossy(&buf[..size as usize]);
        let stem = Path::new(&full_path)
            .file_stem()
            .and_then(|s| s.to_str())?;
        Some(prettify_process_name(stem))
    }
}

fn enumerate_sessions_for_device(device: &IMMDevice, device_id: &str) -> Vec<AppAudioSession> {
    let mut sessions = Vec::new();
    unsafe {
        let Ok(mgr) = device.Activate::<IAudioSessionManager2>(CLSCTX_ALL, None) else {
            return sessions;
        };
        let Ok(enumerator) = mgr.GetSessionEnumerator() else {
            return sessions;
        };
        let Ok(count) = enumerator.GetCount() else {
            return sessions;
        };

        for i in 0..count {
            let Ok(ctrl) = enumerator.GetSession(i) else {
                continue;
            };
            let Ok(state) = ctrl.GetState() else {
                continue;
            };
            if state == AudioSessionStateExpired {
                continue;
            }

            let Ok(ctrl2) = ctrl.cast::<IAudioSessionControl2>() else {
                continue;
            };
            let Ok(simple_vol) = ctrl.cast::<ISimpleAudioVolume>() else {
                continue;
            };

            let is_system = ctrl2.IsSystemSoundsSession() == S_OK;
            let pid = ctrl2.GetProcessId().unwrap_or(0);
            let session_id = ctrl2
                .GetSessionInstanceIdentifier()
                .map(pwstr_to_string_and_free)
                .unwrap_or_else(|_| format!("pid:{}", pid));

            let raw_display = ctrl
                .GetDisplayName()
                .map(pwstr_to_string_and_free)
                .unwrap_or_default();

            let name = if is_system {
                "Sons do Sistema".to_string()
            } else if !raw_display.is_empty() && !raw_display.starts_with('@') {
                raw_display
            } else {
                get_process_friendly_name(pid).unwrap_or_else(|| format!("App (PID {})", pid))
            };

            let vol_scalar = simple_vol.GetMasterVolume().unwrap_or(1.0);
            let muted = simple_vol
                .GetMute()
                .map(|b| b.as_bool())
                .unwrap_or(false);

            sessions.push(AppAudioSession {
                session_id,
                device_id: device_id.to_string(),
                pid,
                name,
                volume: (vol_scalar.clamp(0.0, 1.0) * 100.0).round() as u32,
                muted,
                active: state == AudioSessionStateActive,
                is_system,
            });
        }
    }

    // Sort: active apps first, system sounds last, alphabetically otherwise
    sessions.sort_by(|a, b| {
        a.is_system
            .cmp(&b.is_system)
            .then(b.active.cmp(&a.active))
            .then(a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });

    sessions
}

fn enumerate_flow(
    enumerator: &IMMDeviceEnumerator,
    flow: EDataFlow,
    is_input: bool,
) -> Result<(Vec<AudioDevice>, Option<String>), String> {
    let default_id = unsafe {
        enumerator
            .GetDefaultAudioEndpoint(flow, eConsole)
            .ok()
            .and_then(|d| get_device_id(&d).ok())
    };

    let collection = unsafe {
        enumerator
            .EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE)
            .map_err(|e| format!("EnumAudioEndpoints falhou: {}", e))?
    };

    let count = unsafe {
        collection
            .GetCount()
            .map_err(|e| format!("IMMDeviceCollection::GetCount falhou: {}", e))?
    };

    let mut devices = Vec::with_capacity(count as usize);
    for i in 0..count {
        let Ok(dev) = (unsafe { collection.Item(i) }) else {
            continue;
        };
        let Ok(id) = get_device_id(&dev) else {
            continue;
        };
        let name = get_device_friendly_name(&dev);
        let (short_name, subtitle) = split_device_name(&name);
        let icon_kind = infer_icon_kind(&name, is_input);
        let is_default = default_id.as_deref() == Some(id.as_str());

        let (volume, muted) = unsafe {
            match dev.Activate::<IAudioEndpointVolume>(CLSCTX_ALL, None) {
                Ok(ep_vol) => {
                    let scalar = ep_vol.GetMasterVolumeLevelScalar().unwrap_or(0.0);
                    let mute = ep_vol.GetMute().map(|b| b.as_bool()).unwrap_or(false);
                    ((scalar.clamp(0.0, 1.0) * 100.0).round() as u32, mute)
                }
                Err(_) => (0, false),
            }
        };

        let sessions = if !is_input {
            enumerate_sessions_for_device(&dev, &id)
        } else {
            Vec::new()
        };

        devices.push(AudioDevice {
            id,
            name,
            short_name,
            subtitle,
            icon_kind,
            is_default,
            is_input,
            volume,
            muted,
            sessions,
        });
    }

    // Put the default device first, then alphabetical
    devices.sort_by(|a, b| {
        b.is_default
            .cmp(&a.is_default)
            .then(a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });

    Ok((devices, default_id))
}

fn create_enumerator() -> Result<IMMDeviceEnumerator, String> {
    unsafe {
        CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_ALL)
            .map_err(|e| format!("Falha ao criar MMDeviceEnumerator: {}", e))
    }
}

fn get_device_by_id(enumerator: &IMMDeviceEnumerator, device_id: &str) -> Result<IMMDevice, String> {
    let wide = HSTRING::from(device_id);
    unsafe {
        enumerator
            .GetDevice(PCWSTR(wide.as_ptr()))
            .map_err(|e| format!("Dispositivo de áudio não encontrado: {}", e))
    }
}

pub fn query_audio_state() -> Result<AudioState, String> {
    let _com = ComGuard::init()?;
    let enumerator = create_enumerator()?;

    let (outputs, default_output_id) = enumerate_flow(&enumerator, eRender, false)?;
    let (inputs, default_input_id) = enumerate_flow(&enumerator, eCapture, true)?;

    Ok(AudioState {
        outputs,
        inputs,
        default_output_id,
        default_input_id,
    })
}

pub fn set_default_device(device_id: &str) -> Result<(), String> {
    let _com = ComGuard::init()?;
    policy_config::set_default_audio_endpoint(device_id)
}

pub fn set_device_volume(device_id: &str, volume_percent: u32) -> Result<(), String> {
    let _com = ComGuard::init()?;
    let enumerator = create_enumerator()?;
    let device = get_device_by_id(&enumerator, device_id)?;
    let scalar = (volume_percent.min(100) as f32) / 100.0;
    unsafe {
        let ep_vol: IAudioEndpointVolume = device
            .Activate(CLSCTX_ALL, None)
            .map_err(|e| format!("IAudioEndpointVolume falhou: {}", e))?;
        ep_vol
            .SetMasterVolumeLevelScalar(scalar, std::ptr::null())
            .map_err(|e| format!("SetMasterVolumeLevelScalar falhou: {}", e))?;
        // Unmute automatically if user drags volume > 0
        if volume_percent > 0 {
            let _ = ep_vol.SetMute(BOOL::from(false), std::ptr::null());
        }
    }
    Ok(())
}

pub fn set_device_mute(device_id: &str, muted: bool) -> Result<(), String> {
    let _com = ComGuard::init()?;
    let enumerator = create_enumerator()?;
    let device = get_device_by_id(&enumerator, device_id)?;
    unsafe {
        let ep_vol: IAudioEndpointVolume = device
            .Activate(CLSCTX_ALL, None)
            .map_err(|e| format!("IAudioEndpointVolume falhou: {}", e))?;
        ep_vol
            .SetMute(BOOL::from(muted), std::ptr::null())
            .map_err(|e| format!("SetMute falhou: {}", e))?;
    }
    Ok(())
}

fn with_session_volume<F>(device_id: &str, session_id: &str, f: F) -> Result<(), String>
where
    F: FnOnce(&ISimpleAudioVolume) -> Result<(), String>,
{
    let _com = ComGuard::init()?;
    let enumerator = create_enumerator()?;
    let device = get_device_by_id(&enumerator, device_id)?;
    unsafe {
        let mgr: IAudioSessionManager2 = device
            .Activate(CLSCTX_ALL, None)
            .map_err(|e| format!("IAudioSessionManager2 falhou: {}", e))?;
        let enum_sessions = mgr
            .GetSessionEnumerator()
            .map_err(|e| format!("GetSessionEnumerator falhou: {}", e))?;
        let count = enum_sessions
            .GetCount()
            .map_err(|e| format!("GetCount falhou: {}", e))?;

        for i in 0..count {
            let Ok(ctrl) = enum_sessions.GetSession(i) else {
                continue;
            };
            let Ok(ctrl2) = ctrl.cast::<IAudioSessionControl2>() else {
                continue;
            };
            let pid = ctrl2.GetProcessId().unwrap_or(0);
            let sid = ctrl2
                .GetSessionInstanceIdentifier()
                .map(pwstr_to_string_and_free)
                .unwrap_or_else(|_| format!("pid:{}", pid));

            if sid == session_id {
                let simple_vol: ISimpleAudioVolume = ctrl
                    .cast()
                    .map_err(|e| format!("ISimpleAudioVolume cast falhou: {}", e))?;
                return f(&simple_vol);
            }
        }
    }
    Err("Sessão de áudio não encontrada.".to_string())
}

pub fn set_session_volume(
    device_id: &str,
    session_id: &str,
    volume_percent: u32,
) -> Result<(), String> {
    let scalar = (volume_percent.min(100) as f32) / 100.0;
    with_session_volume(device_id, session_id, |sv| unsafe {
        sv.SetMasterVolume(scalar, std::ptr::null())
            .map_err(|e| format!("SetMasterVolume da sessão falhou: {}", e))?;
        if volume_percent > 0 {
            let _ = sv.SetMute(BOOL::from(false), std::ptr::null());
        }
        Ok(())
    })
}

pub fn set_session_mute(device_id: &str, session_id: &str, muted: bool) -> Result<(), String> {
    with_session_volume(device_id, session_id, |sv| unsafe {
        sv.SetMute(BOOL::from(muted), std::ptr::null())
            .map_err(|e| format!("SetMute da sessão falhou: {}", e))
    })
}
