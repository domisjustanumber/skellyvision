//! Exposure and gain through `IAMCameraControl` and `IAMVideoProcAmp`, with `IKsControl` as
//! the fallback when a driver does not answer the first two (as in SkellyCam).
//!
//! Exposure is in log2 seconds: -6 is 1/64 s. Flags: 1 auto, 2 manual.

use ::windows::Win32::Media::DirectShow::{
    CameraControl_Exposure, CameraControl_Flags_Auto, CameraControl_Flags_Manual, IAMCameraControl,
    IAMVideoProcAmp, VideoProcAmp_Gain,
};
use ::windows::Win32::Media::KernelStreaming::{
    IKsControl, KSIDENTIFIER, KSPROPERTY_TYPE_GET, KSPROPERTY_TYPE_SET,
    PROPSETID_VIDCAP_CAMERACONTROL, PROPSETID_VIDCAP_VIDEOPROCAMP,
};
use ::windows::Win32::Media::MediaFoundation::IMFMediaSource;
use ::windows::core::{GUID, Interface};
use anyhow::{Result, anyhow};

/// `KSPROPERTY_CAMERACONTROL_S` and `KSPROPERTY_VIDEOPROCAMP_S` (ksmedia.h): 40 bytes, 8-byte
/// aligned by the union of `KSPROPERTY`.
#[repr(C, align(8))]
struct KsControlS {
    set: GUID,
    id: u32,
    flags: u32,
    value: i32,
    control_flags: u32,
    capabilities: u32,
}

const _: () = assert!(std::mem::size_of::<KsControlS>() == 40);

/// Which property set a control is in.
#[derive(Clone, Copy)]
enum Kind {
    Camera,
    ProcAmp,
}

const EXPOSURE: (Kind, i32) = (Kind::Camera, CameraControl_Exposure.0);
const GAIN: (Kind, i32) = (Kind::ProcAmp, VideoProcAmp_Gain.0);

/// The range of one control: min, max, step, default, and whether auto is offered.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Range {
    pub min: i32,
    pub max: i32,
    pub step: i32,
    pub default: i32,
    pub auto: bool,
}

/// The control interfaces of one media source. Each may be missing.
pub struct Controls {
    camera: Option<IAMCameraControl>,
    procamp: Option<IAMVideoProcAmp>,
    ks: Option<IKsControl>,
}

impl Controls {
    pub fn of(source: &IMFMediaSource) -> Self {
        Self {
            camera: source.cast().ok(),
            procamp: source.cast().ok(),
            ks: source.cast().ok(),
        }
    }

    pub fn exposure_range(&self) -> Option<Range> {
        self.range(EXPOSURE)
    }

    pub fn gain_range(&self) -> Option<Range> {
        self.range(GAIN)
    }

    /// Sets exposure, in log2 seconds, or auto exposure.
    pub fn set_exposure(&self, value: i32, auto: bool) -> Result<()> {
        self.set(EXPOSURE, value, auto)
    }

    pub fn set_gain(&self, value: i32) -> Result<()> {
        self.set(GAIN, value, false)
    }

    /// Reads a control back: (value, auto).
    pub fn get_exposure(&self) -> Option<(i32, bool)> {
        self.get(EXPOSURE)
    }

    fn range(&self, (kind, prop): (Kind, i32)) -> Option<Range> {
        let (mut min, mut max, mut step, mut default, mut flags) = (0, 0, 0, 0, 0);
        // SAFETY: GetRange writes five i32 values.
        let ok = unsafe {
            match kind {
                Kind::Camera => self.camera.as_ref().map(|c| {
                    c.GetRange(
                        prop,
                        &mut min,
                        &mut max,
                        &mut step,
                        &mut default,
                        &mut flags,
                    )
                }),
                Kind::ProcAmp => self.procamp.as_ref().map(|c| {
                    c.GetRange(
                        prop,
                        &mut min,
                        &mut max,
                        &mut step,
                        &mut default,
                        &mut flags,
                    )
                }),
            }
        };
        match ok {
            Some(Ok(())) if max >= min => Some(Range {
                min,
                max,
                step: step.max(1),
                default,
                auto: flags & CameraControl_Flags_Auto.0 != 0,
            }),
            _ => None,
        }
    }

    fn get(&self, (kind, prop): (Kind, i32)) -> Option<(i32, bool)> {
        let (mut v, mut f) = (0, 0);
        // SAFETY: Get writes two i32 values.
        let iam = unsafe {
            match kind {
                Kind::Camera => self.camera.as_ref().map(|c| c.Get(prop, &mut v, &mut f)),
                Kind::ProcAmp => self.procamp.as_ref().map(|c| c.Get(prop, &mut v, &mut f)),
            }
        };
        if let Some(Ok(())) = iam {
            return Some((v, f & CameraControl_Flags_Auto.0 != 0));
        }
        let mut s = ks_request(kind, prop, KSPROPERTY_TYPE_GET);
        self.ks_call(&mut s).ok()?;
        Some((
            s.value,
            s.control_flags as i32 & CameraControl_Flags_Auto.0 != 0,
        ))
    }

    fn set(&self, (kind, prop): (Kind, i32), value: i32, auto: bool) -> Result<()> {
        let flags = if auto {
            CameraControl_Flags_Auto.0
        } else {
            CameraControl_Flags_Manual.0
        };
        // SAFETY: Set takes plain values.
        let iam = unsafe {
            match kind {
                Kind::Camera => self.camera.as_ref().map(|c| c.Set(prop, value, flags)),
                Kind::ProcAmp => self.procamp.as_ref().map(|c| c.Set(prop, value, flags)),
            }
        };
        let iam_err = match iam {
            Some(Ok(())) => return Ok(()),
            Some(Err(e)) => Some(e),
            None => None,
        };
        let mut s = ks_request(kind, prop, KSPROPERTY_TYPE_SET);
        s.value = value;
        s.control_flags = flags as u32;
        self.ks_call(&mut s).map_err(|ks| match iam_err {
            Some(e) => anyhow!("{e}; through IKsControl: {ks}"),
            None => ks,
        })
    }

    fn ks_call(&self, s: &mut KsControlS) -> Result<()> {
        let ks = self
            .ks
            .as_ref()
            .ok_or_else(|| anyhow!("the camera has no IKsControl"))?;
        let len = std::mem::size_of::<KsControlS>() as u32;
        let mut returned = 0u32;
        let p = s as *mut KsControlS;
        // SAFETY: the request and the data are the same 40-byte structure, as ksmedia.h defines
        // for these property sets.
        unsafe {
            ks.KsProperty(
                p as *const KSIDENTIFIER,
                len,
                p as *mut _,
                len,
                &mut returned,
            )
        }
        .map_err(|e| anyhow!("KsProperty: {e}"))
    }
}

fn ks_request(kind: Kind, prop: i32, op: u32) -> KsControlS {
    KsControlS {
        set: match kind {
            Kind::Camera => PROPSETID_VIDCAP_CAMERACONTROL,
            Kind::ProcAmp => PROPSETID_VIDCAP_VIDEOPROCAMP,
        },
        id: prop as u32,
        flags: op,
        value: 0,
        control_flags: 0,
        capabilities: 0,
    }
}
