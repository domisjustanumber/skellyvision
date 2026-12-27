//! The video capture devices of Media Foundation.

use ::windows::Win32::Devices::DeviceAndDriverInstallation::{
    CM_LOCATE_DEVNODE_NORMAL, CM_Locate_DevNodeW, CR_NO_SUCH_DEVNODE,
};
use ::windows::Win32::Media::MediaFoundation::{
    IMFActivate, IMFAttributes, MF_DEVSOURCE_ATTRIBUTE_FRIENDLY_NAME,
    MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE, MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_GUID,
    MF_DEVSOURCE_ATTRIBUTE_SOURCE_TYPE_VIDCAP_SYMBOLIC_LINK, MFCreateAttributes,
    MFEnumDeviceSources,
};
use ::windows::Win32::System::Com::CoTaskMemFree;
use ::windows::core::{HSTRING, Interface};
use anyhow::{Context, Result};

use super::com::{Mta, get_string};
use super::ids::{camera_id_of, is_virtual, usb_instance_of};

/// One video capture device.
pub struct Device {
    pub name: String,
    pub link: String,
    pub camera_id: String,
    pub is_virtual: bool,
    pub activate: Mta<IMFActivate>,
}

/// Whether Windows still has the USB device of this symbolic link. The question does not touch the
/// camera. The answer for a link that is not a USB device is `true`.
pub fn is_present(link: &str) -> bool {
    let Some(instance) = usb_instance_of(link) else {
        return true;
    };
    let mut node = 0;
    // SAFETY: the string and the out pointer live until the call returns.
    let ret = unsafe {
        CM_Locate_DevNodeW(
            &mut node,
            &HSTRING::from(instance),
            CM_LOCATE_DEVNODE_NORMAL,
        )
    };
    ret != CR_NO_SUCH_DEVNODE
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_device_that_windows_does_not_have_is_not_present() {
        let gone = r"\\?\usb#vid_ffff&pid_ffff#none#{e5323777-f976-4f5b-9b55-b94699c46e44}\global";
        assert!(!is_present(gone));
        assert!(is_present(r"\\?\root#camera#0000#{x}"));
        super::super::com::init().unwrap();
        for d in devices().unwrap() {
            assert!(is_present(&d.link), "{}", d.name);
        }
    }
}
