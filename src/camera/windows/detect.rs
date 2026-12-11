//! The video capture devices of Media Foundation.

use ::windows::Win32::Media::MediaFoundation::{
    IMFActivate, IMFAttributes, MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME,
    MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE, MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
    MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK, MFCreateAttributes,
    MFEnumDeviceSources,
};
use ::windows::Win32::System::Com::CoTaskMemFree;
use ::windows::core::Interface;
use anyhow::{Context, Result};

use super::com::{Mta, get_string};
use super::ids::{camera_id_of, is_virtual};

/// One video capture device.
pub struct Device {
    pub name: String,
    pub link: String,
    pub camera_id: String,
    pub is_virtual: bool,
    pub activate: Mta<IMFActivate>,
}

/// Every video capture device, in the order of Media Foundation. The caller is in the MTA.
pub fn devices() -> Result<Vec<Device>> {
    // SAFETY: the calls below follow the documented use of MFEnumDeviceSources: the array and
    // each pointer in it belong to the caller, and the array is freed with CoTaskMemFree.
    unsafe {
        let mut attrs: Option<IMFAttributes> = None;
        MFCreateAttributes(&mut attrs, 1).context("MFCreateAttributes")?;
        let attrs = attrs.context("MFCreateAttributes gave no object")?;
        attrs
            .SetGUID(
                &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE,
                &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
            )
            .context("set the source type")?;
        let mut array: *mut Option<IMFActivate> = std::ptr::null_mut();
        let mut count = 0u32;
        MFEnumDeviceSources(&attrs, &mut array, &mut count).context("MFEnumDeviceSources")?;
        let mut out = Vec::new();
        for i in 0..count as usize {
            // Take each pointer out of the array, so that it is released when dropped.
            let Some(a) = std::ptr::read(array.add(i)) else {
                continue;
            };
            let attrs: IMFAttributes = match a.cast() {
                Ok(x) => x,
                Err(_) => continue,
            };
            let name = get_string(&attrs, &MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME);
            let link = get_string(
                &attrs,
                &MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK,
            );
            if link.is_empty() {
                continue;
            }
            out.push(Device {
                camera_id: camera_id_of(&link),
                is_virtual: is_virtual(&name, &link),
                name,
                link,
                activate: Mta(a),
            });
        }
        if !array.is_null() {
            CoTaskMemFree(Some(array as *const _));
        }
        Ok(out)
    }
}
