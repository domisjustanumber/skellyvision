//! COM and Media Foundation start-up, and small attribute helpers.

use std::cell::Cell;
use std::sync::OnceLock;

use ::windows::Win32::Media::MediaFoundation::{
    IMFAttributes, MF_VERSION, MFSTARTUP_FULL, MFStartup,
};
use ::windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoTaskMemFree};
use ::windows::core::{GUID, HRESULT, PWSTR};
use anyhow::{Result, anyhow};

thread_local! {
    static COM_READY: Cell<bool> = const { Cell::new(false) };
}

/// Joins this thread to the multithreaded apartment, once for each thread, and starts Media
/// Foundation once for the process. Each thread that touches a camera calls it first. The
/// apartment stays until the thread ends, and Media Foundation stays until the process ends.
pub fn init() -> Result<()> {
    if !COM_READY.get() {
        // SAFETY: no reserved pointer. S_FALSE (already in the MTA) is a success.
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        if hr.is_err() {
            return Err(anyhow!("CoInitializeEx: {}", describe(hr)));
        }
        COM_READY.set(true);
    }
    static STARTED: OnceLock<std::result::Result<(), String>> = OnceLock::new();
    STARTED
        // SAFETY: MFStartup has no pointer arguments.
        .get_or_init(|| unsafe { MFStartup(MF_VERSION, MFSTARTUP_FULL) }.map_err(|e| e.to_string()))
        .clone()
        .map_err(|e| anyhow!("MFStartup: {e}"))
}

/// A COM pointer that may move to another thread. The bridge makes every Media Foundation
/// object in the multithreaded apartment, where any thread of the apartment may call it.
pub struct Mta<T>(pub T);

// SAFETY: see the type's documentation: the objects live in the MTA.
unsafe impl<T> Send for Mta<T> {}
// SAFETY: as above.
unsafe impl<T> Sync for Mta<T> {}

impl<T: Clone> Clone for Mta<T> {
    fn clone(&self) -> Self {
        Mta(self.0.clone())
    }
}

/// A string attribute, or an empty string.
pub fn get_string(a: &IMFAttributes, key: &GUID) -> String {
    let mut p = PWSTR::null();
    let mut len = 0u32;
    // SAFETY: Media Foundation allocates the string; CoTaskMemFree frees it.
    unsafe {
        if a.GetAllocatedString(key, &mut p, &mut len).is_err() || p.is_null() {
            return String::new();
        }
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as *const _));
        s
    }
}

/// The two halves of a UINT64 attribute (for example width and height), high word first.
pub fn get_pair(a: &IMFAttributes, key: &GUID) -> Option<(u32, u32)> {
    // SAFETY: a plain attribute read.
    let v = unsafe { a.GetUINT64(key) }.ok()?;
    Some(((v >> 32) as u32, v as u32))
}

/// A short reason for an HRESULT, with the cases that the bridge meets most.
pub fn describe(hr: HRESULT) -> String {
    let why = match hr.0 as u32 {
        0xC00D3704 | 0xC00D3EA3 | 0x80070964 | 0x800700AA | 0x80070020 => {
            "the camera is in use by another program"
        }
        0xC00D3EA2 | 0x80070651 | 0x8007048F | 0x800701B1 => "the camera was removed",
        0x800718CF => "the USB bus has not enough bandwidth for this mode",
        0x80070005 => "access denied: check Settings > Privacy > Camera",
        _ => "",
    };
    if why.is_empty() {
        format!("0x{:08X} {}", hr.0 as u32, hr.message())
    } else {
        format!("0x{:08X} ({why})", hr.0 as u32)
    }
}

/// Whether an HRESULT says that the camera is gone.
pub fn is_removed(hr: HRESULT) -> bool {
    matches!(
        hr.0 as u32,
        0xC00D3EA2 | 0x80070651 | 0x8007048F | 0x800701B1
    )
}
