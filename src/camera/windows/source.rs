//! A Media Foundation camera: the asynchronous source reader behind the [`Camera`] trait.
//!
//! The reader calls [`Callback`] on a Media Foundation thread for each sample. The callback
//! takes the arrival time first, copies the JPEG bytes, reads the sample time and the UVC
//! payload header, sends the sample to the runner thread, and asks for the next sample. The
//! runner thread turns the sample into a [`Frame`] in [`MfCamera::next_frame`].

use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use ::windows::Win32::Media::MediaFoundation::{
    IMFActivate, IMFAttributes, IMFMediaEvent, IMFMediaSource, IMFMediaType, IMFSample,
    IMFSourceReader, IMFSourceReaderCallback, IMFSourceReaderCallback_Impl,
    MF_CAPTURE_METADATA_FRAME_RAWSTREAM, MF_MT_FRAME_RATE, MF_MT_FRAME_SIZE, MF_MT_SUBTYPE,
    MF_READWRITE_DISABLE_CONVERTERS, MF_SOURCE_READER_ALL_STREAMS, MF_SOURCE_READER_ASYNC_CALLBACK,
    MF_SOURCE_READER_DISCONNECT_MEDIASOURCE_ON_SHUTDOWN, MF_SOURCE_READER_FIRST_VIDEO_STREAM,
    MF_SOURCE_READERF_ENDOFSTREAM, MF_SOURCE_READERF_ERROR, MFCreateAttributes,
    MFCreateSourceReaderFromMediaSource, MFSampleExtension_CaptureMetadata,
    MFSampleExtension_Discontinuity,
};
use ::windows::core::{HRESULT, Interface, Ref};
use anyhow::{Context, Result, anyhow, bail};

use super::bounded::{self, is_hang};
use super::com::{self, Mta, describe, get_pair, is_removed};
use super::controls::{Controls as DeviceControls, Range};
use super::detect::{self, Device};
use super::ids::{serial_of, usb_id};
use super::metadata::{UvcHeader, find_uvc_header};
use super::modes::{
    NativeType, choose, exposure_steps_us, fourcc_of, log2_s_to_us, us_to_log2_s, video_modes,
};
use crate::camera::uvc_clock::{ClockConfig, ClockSample, UvcClock};
use crate::camera::{Camera, CameraInfo, Controls, StartParams};
use crate::clock::monotonic_ns;
use crate::frame::{Frame, PayloadKind, TimestampSource, UvcDebug};

const FIRST: u32 = MF_SOURCE_READER_FIRST_VIDEO_STREAM.0 as u32;
const ALL: u32 = MF_SOURCE_READER_ALL_STREAMS.0 as u32;

/// A camera that sends no frame for this long while streaming is lost. It also limits the
/// wait for the first frame.
const FRAME_LIMIT: Duration = Duration::from_secs(5);

/// The sample time of Media Foundation is used only when it is at most this much earlier than
/// the arrival time (as in SkellyCam).
const SAMPLE_TIME_LIMIT_NS: u64 = 200_000_000;

/// The exposure range, in log2 seconds, when the camera gives none: 1/8192 s to 1/2 s.
const DEFAULT_EXPOSURE: Range = Range {
    min: -13,
    max: -1,
    step: 1,
    default: -6,
    auto: true,
};

/// One sample, as the callback copied it.
struct RawSample {
    data: Vec<u8>,
    /// The sample time in 100 ns units of the QPC clock, if the sample had one.
    sample_100ns: Option<i64>,
    arrival_ns: u64,
    uvc: Option<UvcHeader>,
    has_metadata: bool,
}

enum Event {
    Sample(RawSample),
    Failed(String),
    Flushed,
}

/// What the callback and the camera share.
struct Shared {
    tx: Mutex<Sender<Event>>,
    /// The reader, while samples are wanted. The callback asks it for the next sample.
    reader: Mutex<Option<Mta<IMFSourceReader>>>,
    discontinuities: AtomicU64,
}

impl Shared {
    fn send(&self, e: Event) {
        let _ = self.tx.lock().unwrap().send(e);
    }

    fn read_next(&self) {
        let reader = self.reader.lock().unwrap().clone();
        if let Some(r) = reader {
            // SAFETY: asynchronous mode: every out pointer is null.
            if let Err(e) = unsafe { r.0.ReadSample(FIRST, 0, None, None, None, None) } {
                self.send(Event::Failed(format!("ReadSample: {}", describe(e.code()))));
            }
        }
    }
}

#[::windows_core::implement(IMFSourceReaderCallback)]
struct Callback {
    shared: Arc<Shared>,
}

impl IMFSourceReaderCallback_Impl for Callback_Impl {
    fn OnReadSample(
        &self,
        hrstatus: HRESULT,
        _stream: u32,
        flags: u32,
        timestamp: i64,
        sample: Ref<'_, IMFSample>,
    ) -> ::windows::core::Result<()> {
        let arrival_ns = monotonic_ns();
        let sh = &self.shared;
        if hrstatus.is_err() {
            let why = if is_removed(hrstatus) {
                "the camera was removed".to_string()
            } else {
                describe(hrstatus)
            };
            sh.send(Event::Failed(format!("streaming: {why}")));
            return Ok(());
        }
        if flags & MF_SOURCE_READERF_ERROR.0 as u32 != 0 {
            sh.send(Event::Failed(
                "streaming: the reader reports an error".into(),
            ));
            return Ok(());
        }
        if flags & MF_SOURCE_READERF_ENDOFSTREAM.0 as u32 != 0 {
            sh.send(Event::Failed("streaming: end of stream".into()));
            return Ok(());
        }
        // A null sample is a stream tick, not a frame.
        if let Some(s) = sample.as_ref() {
            match copy_sample(s, timestamp, arrival_ns) {
                Ok((raw, discontinuity)) => {
                    if discontinuity {
                        sh.discontinuities.fetch_add(1, Ordering::Relaxed);
                    }
                    sh.send(Event::Sample(raw));
                }
                Err(e) => {
                    sh.send(Event::Failed(format!("copy the sample: {e:#}")));
                    return Ok(());
                }
            }
        }
        sh.read_next();
        Ok(())
    }

    fn OnFlush(&self, _stream: u32) -> ::windows::core::Result<()> {
        self.shared.send(Event::Flushed);
        Ok(())
    }

    fn OnEvent(&self, _stream: u32, _event: Ref<'_, IMFMediaEvent>) -> ::windows::core::Result<()> {
        Ok(())
    }
}

/// Copies the bytes, the sample time, the discontinuity flag and the UVC header of a sample.
fn copy_sample(s: &IMFSample, timestamp: i64, arrival_ns: u64) -> Result<(RawSample, bool)> {
    // SAFETY: the sample is live for the callback; the buffer is locked while it is read.
    unsafe {
        let buf = s.ConvertToContiguousBuffer()?;
        let mut p: *mut u8 = std::ptr::null_mut();
        let mut len = 0u32;
        buf.Lock(&mut p, None, Some(&mut len))?;
        let data = if p.is_null() || len == 0 {
            Vec::new()
        } else {
            std::slice::from_raw_parts(p, len as usize).to_vec()
        };
        let _ = buf.Unlock();
        let sample_100ns = s.GetSampleTime().ok().or(Some(timestamp));
        let discontinuity = s.GetUINT32(&MFSampleExtension_Discontinuity).unwrap_or(0) != 0;
        let meta: Option<IMFAttributes> = s.GetUnknown(&MFSampleExtension_CaptureMetadata).ok();
        let blob = meta.as_ref().and_then(|m| {
            let n = m.GetBlobSize(&MF_CAPTURE_METADATA_FRAME_RAWSTREAM).ok()? as usize;
            let mut b = vec![0u8; n];
            m.GetBlob(&MF_CAPTURE_METADATA_FRAME_RAWSTREAM, &mut b, None)
                .ok()?;
            Some(b)
        });
        Ok((
            RawSample {
                data,
                sample_100ns,
                arrival_ns,
                uvc: blob.as_deref().and_then(find_uvc_header),
                has_metadata: blob.is_some(),
            },
            discontinuity,
        ))
    }
}

/// The native types of the first video stream.
fn native_types(reader: &IMFSourceReader) -> Vec<NativeType> {
    let mut out = Vec::new();
    for i in 0..1000u32 {
        // SAFETY: plain reads of the reader's media types.
        let Ok(t) = (unsafe { reader.GetNativeMediaType(FIRST, i) }) else {
            break;
        };
        if let Some(n) = native_type(&t, i) {
            out.push(n);
        }
    }
    out
}

fn native_type(t: &IMFMediaType, index: u32) -> Option<NativeType> {
    let attrs: IMFAttributes = t.cast().ok()?;
    // SAFETY: a plain attribute read.
    let subtype = unsafe { attrs.GetGUID(&MF_MT_SUBTYPE) }.ok()?;
    let (width, height) = get_pair(&attrs, &MF_MT_FRAME_SIZE)?;
    let (fps_num, fps_den) = get_pair(&attrs, &MF_MT_FRAME_RATE).unwrap_or((0, 1));
    Some(NativeType {
        index,
        fourcc: fourcc_of(subtype.data1),
        width,
        height,
        fps_num,
        fps_den,
    })
}

/// The objects of one open camera.
struct Inner {
    activate: Mta<IMFActivate>,
    source: Mta<IMFMediaSource>,
    reader: Mta<IMFSourceReader>,
    controls: Arc<Mta<DeviceControls>>,
}

/// What [`open_device`] gives back.
struct Opened {
    inner: Inner,
    name: String,
    link: String,
    types: Vec<NativeType>,
    exposure: Option<Range>,
    gain: Option<Range>,
}

/// Activates a device and makes its source reader, with `callback` for asynchronous reads,
/// or for synchronous reads when it is `None`. Runs inside a bounded call.
fn open_device(d: Device, callback: Option<IMFSourceReaderCallback>) -> Result<Opened> {
    // SAFETY: documented Media Foundation calls on live objects.
    unsafe {
        let source: IMFMediaSource = d
            .activate
            .0
            .ActivateObject()
            .map_err(|e| anyhow!("activate {}: {}", d.name, describe(e.code())))?;
        let made = (|| -> Result<(IMFSourceReader, DeviceControls)> {
            let mut attrs: Option<IMFAttributes> = None;
            MFCreateAttributes(&mut attrs, 3)?;
            let attrs = attrs.context("MFCreateAttributes gave no object")?;
            if let Some(cb) = &callback {
                attrs.SetUnknown(&MF_SOURCE_READER_ASYNC_CALLBACK, cb)?;
            }
            attrs.SetUINT32(&MF_READWRITE_DISABLE_CONVERTERS, 1)?;
            attrs.SetUINT32(&MF_SOURCE_READER_DISCONNECT_MEDIASOURCE_ON_SHUTDOWN, 1)?;
            let reader = MFCreateSourceReaderFromMediaSource(&source, &attrs)
                .map_err(|e| anyhow!("make the source reader: {}", describe(e.code())))?;
            Ok((reader, DeviceControls::of(&source)))
        })();
        let (reader, controls) = match made {
            Ok(x) => x,
            Err(e) => {
                let _ = source.Shutdown();
                let _ = d.activate.0.ShutdownObject();
                return Err(e);
            }
        };
        let types = native_types(&reader);
        let exposure = controls.exposure_range();
        let gain = controls.gain_range();
        Ok(Opened {
            inner: Inner {
                activate: d.activate,
                source: Mta(source),
                reader: Mta(reader),
                controls: Arc::new(Mta(controls)),
            },
            name: d.name,
            link: d.link,
            types,
            exposure,
            gain,
        })
    }
}

/// Releases the objects of a camera in the order of SkellyCam: the reader, the controls, then
/// `Shutdown` of the media source and `ShutdownObject` of the activation object.
fn close_inner(inner: Inner) {
    let Inner {
        activate,
        source,
        reader,
        controls,
    } = inner;
    drop(reader);
    drop(controls);
    // SAFETY: shutting down objects that this camera owns.
    unsafe {
        let _ = source.0.Shutdown();
        let _ = activate.0.ShutdownObject();
    }
}

fn find_device(id: &str) -> Result<Device> {
    let all = detect::devices()?;
    let ids: Vec<String> = all
        .iter()
        .map(|d| format!("{} ({})", d.camera_id, d.name))
        .collect();
    let d = all
        .into_iter()
        .find(|d| d.camera_id == id)
        .ok_or_else(|| anyhow!("no camera with ID {id}. Cameras: {ids:?}"))?;
    if d.is_virtual {
        bail!("camera {id} ({}) is a virtual camera", d.name);
    }
    Ok(d)
}

/// A Media Foundation camera.
pub struct MfCamera {
    info: CameraInfo,
    inner: Option<Inner>,
    shared: Arc<Shared>,
    rx: Receiver<Event>,
    types: Vec<NativeType>,
    exposure: Range,
    gain: Option<Range>,
    applied: Controls,
    clock: UvcClock,
    model_offset_ns: i64,
    fallback_latency_ns: u64,
    streaming: bool,
    sequence: u64,
    last_ts: u64,
    last_frame_at: Instant,
    sample_time_ok: bool,
    clock_reported: bool,
    metadata_reported: bool,
    /// A call did not end in time: the objects are left alone, and the camera is lost.
    hung: bool,
    lost: Option<String>,
}

impl MfCamera {
    /// Opens the camera with this camera ID.
    pub fn open(id: &str, model_offset_ns: i64, fallback_latency_ns: u64) -> Result<Self> {
        com::init()?;
        let id = id.trim().to_ascii_lowercase();
        let (tx, rx) = channel();
        let shared = Arc::new(Shared {
            tx: Mutex::new(tx),
            reader: Mutex::new(None),
            discontinuities: AtomicU64::new(0),
        });
        let cb_shared = shared.clone();
        let id2 = id.clone();
        let o = bounded::call("opening the camera", move || {
            let d = find_device(&id2)?;
            let cb: IMFSourceReaderCallback = Callback { shared: cb_shared }.into();
            Ok(Mta(open_device(d, Some(cb))?))
        })?
        .0;
        if !o.types.iter().any(NativeType::is_mjpeg) {
            let name = o.name.clone();
            let _ = bounded::call("closing the camera", move || {
                close_inner(o.inner);
                Ok(())
            });
            bail!("camera {id} ({name}) offers no MJPEG mode");
        }
        let exposure = o.exposure.unwrap_or(DEFAULT_EXPOSURE);
        let info = CameraInfo {
            model: o.name.clone(),
            serial: serial_of(&o.link).unwrap_or_default(),
            modes: video_modes(&o.types),
            exposure_range: (log2_s_to_us(exposure.min), log2_s_to_us(exposure.max)),
            exposure_steps_us: exposure_steps_us(exposure.min, exposure.max, exposure.step),
            gain_range: o
                .gain
                .map(|g| (g.min as f64, g.max as f64))
                .unwrap_or((0.0, 0.0)),
            usb_port: None,
            device: None,
            camera_id: Some(id.clone()),
            payload: PayloadKind::Jpeg,
        };
        log::info!(
            "camera {id}: {:?}, {} MJPEG sizes, exposure {} to {} us{}",
            info.model,
            info.modes.len(),
            info.exposure_range.0,
            info.exposure_range.1,
            if o.exposure.is_none() {
                " (no range from the camera: assumed)"
            } else {
                ""
            }
        );
        Ok(Self {
            info,
            inner: Some(o.inner),
            shared,
            rx,
            types: o.types,
            exposure,
            gain: o.gain,
            applied: Controls {
                exposure_us: 1000.0,
                gain: 0.0,
                exposure_auto: false,
            },
            clock: UvcClock::new(ClockConfig {
                use_sof: false,
                ..Default::default()
            }),
            model_offset_ns,
            fallback_latency_ns,
            streaming: false,
            sequence: 0,
            last_ts: 0,
            last_frame_at: Instant::now(),
            sample_time_ok: true,
            clock_reported: false,
            metadata_reported: false,
            hung: false,
            lost: None,
        })
    }

    fn reader(&self) -> Result<Mta<IMFSourceReader>> {
        self.inner
            .as_ref()
            .map(|i| i.reader.clone())
            .ok_or_else(|| anyhow!("the camera is closed"))
    }

    /// Notes a failed call. A hang marks the camera lost.
    fn note(&mut self, e: anyhow::Error) -> anyhow::Error {
        if is_hang(&e) {
            self.hung = true;
            self.lost = Some(e.to_string());
        }
        e
    }

    /// Waits for the flush to end, and drops the samples that were on the way.
    fn wait_flushed(&mut self) {
        let end = Instant::now() + bounded::CALL_LIMIT;
        while let Some(left) = end.checked_duration_since(Instant::now()) {
            match self.rx.recv_timeout(left) {
                Ok(Event::Flushed) | Err(_) => return,
                Ok(_) => {}
            }
        }
    }

    fn frame(&mut self, s: RawSample) -> Frame {
        let sequence = self.sequence;
        self.sequence += 1;
        let arrival = s.arrival_ns;
        let sample_ns = s.sample_100ns.filter(|t| *t > 0).map(|t| t as u64 * 100);
        let sane = sample_ns.is_some_and(|t| t <= arrival && arrival - t <= SAMPLE_TIME_LIMIT_NS);
        if self.sample_time_ok && !sane {
            // As in SkellyCam: one bad sample time, and the arrival time is used until the
            // camera is opened again.
            self.sample_time_ok = false;
            log::warn!(
                "camera {}: the sample time of Media Foundation is not usable; the arrival time is used",
                self.info.camera_id.as_deref().unwrap_or("?")
            );
        }
        let host_ns = match sample_ns {
            Some(t) if self.sample_time_ok => t,
            _ => arrival,
        };
        if !self.metadata_reported {
            self.metadata_reported = true;
            if s.uvc.is_none() {
                log::info!(
                    "camera {}: no UVC header in the capture metadata ({}): timestamps use the sample time (source 1). The test plan says how to turn the metadata on",
                    self.info.camera_id.as_deref().unwrap_or("?"),
                    if s.has_metadata {
                        "metadata without the USB video header"
                    } else {
                        "no metadata"
                    }
                );
            }
        }
        let mut source = TimestampSource::Fallback;
        let mut ts = host_ns.saturating_sub(self.fallback_latency_ns);
        if let Some(h) = s.uvc {
            if let Some((stc, sof)) = h.scr {
                self.clock.add(ClockSample {
                    host_ns,
                    host_sof: 0,
                    stc,
                    dev_sof: sof,
                });
            }
            if let Some(pts) = h.pts
                && let Some((host, method)) = self.clock.convert(pts)
            {
                let t = (host as i64 + self.model_offset_ns).max(0) as u64;
                if t <= arrival && arrival - t < 2_000_000_000 && t > self.last_ts {
                    ts = t;
                    source = TimestampSource::Recovered;
                    if !self.clock_reported {
                        self.clock_reported = true;
                        log::info!(
                            "camera {}: UVC clock recovered ({method:?}), fitted rate {:?} Hz",
                            self.info.camera_id.as_deref().unwrap_or("?"),
                            self.clock.clock_hz()
                        );
                    }
                }
            }
        }
        if ts <= self.last_ts {
            ts = self.last_ts + 1;
        }
        self.last_ts = ts;
        Frame {
            sequence,
            kind: PayloadKind::Jpeg,
            data: s.data,
            timestamp_ns: ts,
            timestamp_source: source,
            exposure_us: self.applied.exposure_us,
            gain: self.applied.gain,
            arrival_ns: arrival,
            uvc_debug: s.uvc.map(|h| UvcDebug {
                pts: h.pts.unwrap_or(0),
                scr_stc: h.scr.map(|x| x.0).unwrap_or(0),
                scr_sof: h.scr.map(|x| x.1).unwrap_or(0),
            }),
        }
    }
}

impl Camera for MfCamera {
    fn info(&self) -> &CameraInfo {
        &self.info
    }

    fn start(&mut self, p: &StartParams) -> Result<()> {
        if self.hung {
            bail!("the camera stopped answering");
        }
        com::init()?;
        self.stop();
        let t = choose(&self.types, p.width, p.height, p.fps)
            .cloned()
            .with_context(|| {
                format!(
                    "the camera has no MJPEG type for {}x{} at {} fps",
                    p.width, p.height, p.fps
                )
            })?;
        let reader = self.reader()?;
        let want = t.clone();
        let r = bounded::call("setting the mode", move || {
            let reader = reader;
            // SAFETY: documented source reader calls.
            unsafe {
                let mt = reader.0.GetNativeMediaType(FIRST, want.index)?;
                reader.0.SetStreamSelection(ALL, false)?;
                reader.0.SetStreamSelection(FIRST, true)?;
                reader
                    .0
                    .SetCurrentMediaType(FIRST, None, &mt)
                    .map_err(|e| anyhow!("SetCurrentMediaType: {}", describe(e.code())))?;
                let cur = reader.0.GetCurrentMediaType(FIRST)?;
                let got = native_type(&cur, want.index)
                    .ok_or_else(|| anyhow!("the current type cannot be read"))?;
                if got.fourcc != want.fourcc
                    || got.width != want.width
                    || got.height != want.height
                    || (got.fps() - want.fps()).abs() > 0.01
                {
                    bail!(
                        "the camera set {} {}x{} at {} fps, not {} {}x{} at {}",
                        got.fourcc,
                        got.width,
                        got.height,
                        got.fps(),
                        want.fourcc,
                        want.width,
                        want.height,
                        want.fps()
                    );
                }
            }
            Ok(())
        });
        r.map_err(|e| self.note(e))?;
        self.apply(&p.controls)?;
        while self.rx.try_recv().is_ok() {}
        self.sequence = 0;
        self.sample_time_ok = true;
        self.clock.reset();
        self.metadata_reported = false;
        self.shared.discontinuities.store(0, Ordering::Relaxed);
        let reader = self.reader()?;
        *self.shared.reader.lock().unwrap() = Some(reader.clone());
        let r = bounded::call("starting the stream", move || {
            let reader = reader;
            // SAFETY: asynchronous mode: every out pointer is null.
            unsafe { reader.0.ReadSample(FIRST, 0, None, None, None, None) }
                .map_err(|e| anyhow!("ReadSample: {}", describe(e.code())))
        });
        if let Err(e) = r {
            *self.shared.reader.lock().unwrap() = None;
            return Err(self.note(e));
        }
        self.streaming = true;
        self.last_frame_at = Instant::now();
        log::debug!(
            "camera {:?}: native type {} ({}x{} at {} fps)",
            self.info.camera_id,
            t.index,
            t.width,
            t.height,
            t.fps()
        );
        Ok(())
    }

    fn stop(&mut self) {
        if !self.streaming {
            return;
        }
        self.streaming = false;
        *self.shared.reader.lock().unwrap() = None;
        if self.hung {
            return;
        }
        let Ok(reader) = self.reader() else { return };
        let r = bounded::call("stopping the stream", move || {
            let reader = reader;
            // SAFETY: Flush on a live reader.
            unsafe { reader.0.Flush(ALL) }.map_err(|e| anyhow!("Flush: {}", describe(e.code())))
        });
        match r {
            Ok(()) => self.wait_flushed(),
            Err(e) => {
                let e = self.note(e);
                log::warn!("camera {:?}: {e:#}", self.info.camera_id);
            }
        }
        let d = self.shared.discontinuities.load(Ordering::Relaxed);
        if d > 0 {
            log::info!(
                "camera {:?}: {d} samples with the discontinuity flag",
                self.info.camera_id
            );
        }
    }

    fn apply(&mut self, c: &Controls) -> Result<()> {
        if self.hung {
            bail!("the camera stopped answering");
        }
        let Some(inner) = &self.inner else {
            bail!("the camera is closed");
        };
        let ctl = inner.controls.clone();
        let e = self.exposure;
        let value = us_to_log2_s(c.exposure_us, e.min, e.max, e.step);
        let auto = c.exposure_auto;
        let gain = self
            .gain
            .map(|g| (c.gain.round() as i32).clamp(g.min, g.max));
        let r = bounded::call("setting exposure and gain", move || {
            let mut errors = Vec::new();
            if let Err(x) = ctl.0.set_exposure(value, auto) {
                errors.push(format!("exposure: {x:#}"));
            }
            if let Some(g) = gain
                && let Err(x) = ctl.0.set_gain(g)
            {
                errors.push(format!("gain: {x:#}"));
            }
            let read = ctl.0.get_exposure();
            Ok((errors, read))
        });
        let (errors, read) = r.map_err(|e| self.note(e))?;
        // Report the exposure in use: the camera's value when it reads back, else the step.
        let in_use = match read {
            Some((v, false)) => v,
            _ => value,
        };
        self.applied = Controls {
            exposure_us: log2_s_to_us(in_use),
            gain: gain.map(f64::from).unwrap_or(c.gain),
            exposure_auto: auto,
        };
        if !errors.is_empty() {
            bail!("{}", errors.join("; "));
        }
        Ok(())
    }

    fn next_frame(&mut self, timeout: Duration) -> Result<Option<Frame>> {
        if let Some(why) = &self.lost {
            bail!("{why}");
        }
        if !self.streaming {
            std::thread::sleep(timeout.min(Duration::from_millis(50)));
            return Ok(None);
        }
        let end = Instant::now() + timeout;
        loop {
            let left = end.saturating_duration_since(Instant::now());
            match self.rx.recv_timeout(left) {
                Ok(Event::Sample(s)) => {
                    self.last_frame_at = Instant::now();
                    if s.data.is_empty() {
                        continue;
                    }
                    return Ok(Some(self.frame(s)));
                }
                Ok(Event::Failed(why)) => {
                    self.streaming = false;
                    *self.shared.reader.lock().unwrap() = None;
                    self.lost = Some(why.clone());
                    bail!("{why}");
                }
                Ok(Event::Flushed) => continue,
                Err(RecvTimeoutError::Timeout) => {
                    if self.last_frame_at.elapsed() > FRAME_LIMIT {
                        let why = format!("no frame for {} s", FRAME_LIMIT.as_secs());
                        self.lost = Some(why.clone());
                        bail!("{why}");
                    }
                    return Ok(None);
                }
                Err(RecvTimeoutError::Disconnected) => bail!("the reader callback is gone"),
            }
        }
    }
}

impl Drop for MfCamera {
    fn drop(&mut self) {
        self.stop();
        *self.shared.reader.lock().unwrap() = None;
        let Some(inner) = self.inner.take() else {
            return;
        };
        if self.hung {
            // A driver call already hangs. Another call on these objects could hang too, so
            // they are left as they are.
            std::mem::forget(inner);
            return;
        }
        let inner = Mta(inner);
        if let Err(e) = bounded::call("closing the camera", move || {
            close_inner(inner.0);
            Ok(())
        }) {
            log::warn!("camera {:?}: {e:#}", self.info.camera_id);
        }
    }
}

/// What `cameras` prints: one entry for each camera, with its modes and control ranges. A
/// camera that cannot be opened (for example, another program uses it) gets an `error`.
pub fn list_cameras() -> Result<Vec<serde_json::Value>> {
    com::init()?;
    let devices = bounded::call("listing the cameras", || {
        Ok(detect::devices()?
            .into_iter()
            .map(|d| {
                (
                    d.camera_id.clone(),
                    d.name.clone(),
                    d.link.clone(),
                    d.is_virtual,
                )
            })
            .collect::<Vec<_>>())
    })?;
    let mut out = Vec::new();
    for (id, name, link, is_virtual) in devices {
        let mut v = serde_json::json!({
            "camera_id": id,
            "name": name,
            "link": link,
            "vid": usb_id(&link, "vid").map(|x| format!("{x:04x}")),
            "pid": usb_id(&link, "pid").map(|x| format!("{x:04x}")),
            "serial": serial_of(&link),
            "virtual": is_virtual,
        });
        if is_virtual {
            out.push(v);
            continue;
        }
        let id2 = id.clone();
        let probe = bounded::call("reading the camera", move || {
            let o = open_device(find_device(&id2)?, None)?;
            let r = (video_modes(&o.types), o.exposure, o.gain);
            close_inner(o.inner);
            Ok(r)
        });
        match probe {
            Ok((modes, exposure, gain)) => {
                v["modes"] = serde_json::to_value(&modes)?;
                v["exposure_us"] = match exposure {
                    Some(e) => serde_json::json!({
                        "min": log2_s_to_us(e.min),
                        "max": log2_s_to_us(e.max),
                        "steps": exposure_steps_us(e.min, e.max, e.step),
                        "auto": e.auto,
                    }),
                    None => serde_json::Value::Null,
                };
                v["gain"] = match gain {
                    Some(g) => {
                        serde_json::json!({"min": g.min, "max": g.max, "default": g.default})
                    }
                    None => serde_json::Value::Null,
                };
            }
            Err(e) => v["error"] = serde_json::Value::String(format!("{e:#}")),
        }
        out.push(v);
    }
    Ok(out)
}
