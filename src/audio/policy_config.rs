use std::ffi::c_void;
use windows::Win32::Media::Audio::{eCommunications, eConsole, eMultimedia, ERole};
use windows::Win32::System::Com::{CoCreateInstance, CLSCTX_ALL};
use windows_core::{GUID, HRESULT, HSTRING, PCWSTR};

/// CLSID_CPolicyConfigClient: {870af99c-171d-4f9e-af0d-e63df40c2bc9}
const CLSID_POLICY_CONFIG_CLIENT: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);

/// Undocumented Windows COM interface used by EarTrumpet & SoundSwitch to change the default audio endpoint.
#[windows_core::interface("f8679f50-850a-41cf-9c72-430f290290c8")]
unsafe trait IPolicyConfig: windows_core::IUnknown {
    unsafe fn get_mix_format(&self, device_id: PCWSTR, format: *mut *mut c_void) -> HRESULT;
    unsafe fn get_device_format(
        &self,
        device_id: PCWSTR,
        default_flag: i32,
        format: *mut *mut c_void,
    ) -> HRESULT;
    unsafe fn reset_device_format(&self, device_id: PCWSTR) -> HRESULT;
    unsafe fn set_device_format(
        &self,
        device_id: PCWSTR,
        endpoint_format: *mut c_void,
        mix_format: *mut c_void,
    ) -> HRESULT;
    unsafe fn get_processing_period(
        &self,
        device_id: PCWSTR,
        default_flag: i32,
        default_period: *mut i64,
        min_period: *mut i64,
    ) -> HRESULT;
    unsafe fn set_processing_period(&self, device_id: PCWSTR, period: *mut i64) -> HRESULT;
    unsafe fn get_share_mode(&self, device_id: PCWSTR, mode: *mut c_void) -> HRESULT;
    unsafe fn set_share_mode(&self, device_id: PCWSTR, mode: *mut c_void) -> HRESULT;
    unsafe fn get_property_value(
        &self,
        device_id: PCWSTR,
        key: *const c_void,
        value: *mut c_void,
    ) -> HRESULT;
    unsafe fn set_property_value(
        &self,
        device_id: PCWSTR,
        key: *const c_void,
        value: *mut c_void,
    ) -> HRESULT;
    unsafe fn set_default_endpoint(&self, device_id: PCWSTR, role: ERole) -> HRESULT;
    unsafe fn set_endpoint_visibility(&self, device_id: PCWSTR, visible: i32) -> HRESULT;
}

pub fn set_default_audio_endpoint(device_id: &str) -> Result<(), String> {
    unsafe {
        let policy: IPolicyConfig =
            CoCreateInstance(&CLSID_POLICY_CONFIG_CLIENT, None, CLSCTX_ALL)
                .map_err(|e| format!("Falha ao inicializar IPolicyConfig: {}", e))?;

        let wide_id = HSTRING::from(device_id);
        let pcw = PCWSTR(wide_id.as_ptr());

        for role in [eConsole, eMultimedia, eCommunications] {
            let hr = policy.set_default_endpoint(pcw, role);
            if hr.is_err() {
                return Err(format!(
                    "Falha ao definir dispositivo padrão (role {:?}): {:?}",
                    role, hr
                ));
            }
        }
        Ok(())
    }
}
