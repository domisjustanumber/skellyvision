//! The Rockchip hardware encoder, through MPP (Media Process Platform), the C library of
//! Rockchip for its video codecs (spec `phase2-csi.md`, section 4).
//!
//! The bridge loads `librockchip_mpp` when a session starts, so the program builds and runs
//! where the library is not installed, and a CSI source then fails with a clear error. The
//! function names, the command values and the config keys come from the public headers of
//! MPP (`inc/rk_mpi.h`, `rk_mpi_cmd.h`, `rk_venc_cmd.h`, `rk_venc_rc.h`, `mpp_buffer.h`,
//! `mpp_frame.h`, `mpp_packet.h`, develop branch, Dec 2026) and its config table
//! (`mpp/base/mpp_enc_cfg.cpp`). Verify them on the Aura.
//!
//! The encoder takes NV12 (`MPP_FMT_YUV420SP`). A source gives it either a picture in memory,
//! which the bridge copies into one MPP buffer, or a DMA buffer, which MPP imports with no
//! copy. Where MPP has the keys `prep:fix_chroma_*`, the encoder also writes the chroma as
//! 128 itself.

use std::collections::HashMap;
use std::ffi::{CString, c_char, c_int, c_void};

use anyhow::{Context, Result, bail};
use libloading::Library;

use super::h264::is_self_contained_idr;
use super::{EncodeParams, Encoded, Encoder, EncoderSettings, FLAT_CHROMA, Picture, PictureData};

type MppCtx = *mut c_void;
type MppHandle = *mut c_void;
type MppRet = c_int;

const MPP_OK: MppRet = 0;
/// `MppCtxType`: the encoder.
const MPP_CTX_ENC: c_int = 1;
/// `MppCodingType`: H.264.
const MPP_VIDEO_CODING_AVC: c_int = 7;
/// `MppFrameFormat`: NV12.
const MPP_FMT_YUV420SP: c_int = 0;
/// `MppFrameColorRange`: full range.
const MPP_FRAME_RANGE_JPEG: c_int = 2;
/// `MppFrameColorSpace`: BT.601.
const MPP_FRAME_SPC_BT470BG: c_int = 5;
/// `MppBufferType` values.
const MPP_BUFFER_TYPE_EXT_DMA: c_int = 2;
const MPP_BUFFER_TYPE_DRM: c_int = 3;
const MPP_BUFFER_TYPE_ION: c_int = 1;
/// `MppBufferMode`: buffers that MPP allocates.
const MPP_BUFFER_INTERNAL: c_int = 0;
/// `MpiCmd` values: `MPP_ENC_CMD_BASE` (0x320000) + 1, + 15, and `MPP_ENC_CFG_MISC` + 1.
const MPP_ENC_SET_CFG: c_int = 0x0032_0001;
const MPP_ENC_SET_SEI_CFG: c_int = 0x0032_000F;
const MPP_ENC_SET_HEADER_MODE: c_int = 0x0032_8001;
/// `MppEncHeaderMode`: SPS and PPS before each IDR frame.
const MPP_ENC_HEADER_MODE_EACH_IDR: c_int = 1;
/// `MppEncSeiMode`: no SEI.
const MPP_ENC_SEI_MODE_DISABLE: c_int = 0;
/// `MppEncRcMode`: variable bitrate.
const MPP_ENC_RC_MODE_FIXQP: i32 = 2;
/// `KEY_ENC_FRAME_QP` of `mpp_meta.h`: the QP of one frame.
const KEY_ENC_FRAME_QP: u32 = u32::from_be_bytes(*b"frmq");
/// The H.264 profile: High.
const H264_PROFILE_HIGH: i32 = 100;

/// `MppApi` of `rk_mpi.h`. Only `encode_put_frame`, `encode_get_packet` and `control` are
/// called.
#[repr(C)]
struct MppApi {
    size: u32,
    version: u32,
    decode: *const c_void,
    decode_put_packet: *const c_void,
    decode_get_frame: *const c_void,
    encode: *const c_void,
    encode_put_frame: unsafe extern "C" fn(MppCtx, MppHandle) -> MppRet,
    encode_get_packet: unsafe extern "C" fn(MppCtx, *mut MppHandle) -> MppRet,
    isp: *const c_void,
    isp_put_frame: *const c_void,
    isp_get_frame: *const c_void,
    poll: *const c_void,
    dequeue: *const c_void,
    enqueue: *const c_void,
    reset: unsafe extern "C" fn(MppCtx) -> MppRet,
    control: unsafe extern "C" fn(MppCtx, c_int, *mut c_void) -> MppRet,
    reserv: [u32; 16],
}

/// `MppBufferInfo` of `mpp_buffer.h`.
#[repr(C)]
struct MppBufferInfo {
    kind: c_int,
    size: usize,
    ptr: *mut c_void,
    hnd: *mut c_void,
    fd: c_int,
    index: c_int,
}

/// The functions of `librockchip_mpp` that the bridge calls.
struct Mpp {
    _lib: Library,
    create: unsafe extern "C" fn(*mut MppCtx, *mut *mut MppApi) -> MppRet,
    init: unsafe extern "C" fn(MppCtx, c_int, c_int) -> MppRet,
    destroy: unsafe extern "C" fn(MppCtx) -> MppRet,
    cfg_init: unsafe extern "C" fn(*mut MppHandle) -> MppRet,
    cfg_deinit: unsafe extern "C" fn(MppHandle) -> MppRet,
    cfg_set_s32: unsafe extern "C" fn(MppHandle, *const c_char, i32) -> MppRet,
    group_get:
        unsafe extern "C" fn(*mut MppHandle, c_int, c_int, *const c_char, *const c_char) -> MppRet,
    group_put: unsafe extern "C" fn(MppHandle) -> MppRet,
    buffer_get: unsafe extern "C" fn(
        MppHandle,
        *mut MppHandle,
        usize,
        *const c_char,
        *const c_char,
    ) -> MppRet,
    buffer_import: unsafe extern "C" fn(
        MppHandle,
        *mut MppBufferInfo,
        *mut MppHandle,
        *const c_char,
        *const c_char,
    ) -> MppRet,
    buffer_put: unsafe extern "C" fn(MppHandle, *const c_char) -> MppRet,
    buffer_write:
        unsafe extern "C" fn(MppHandle, usize, *mut c_void, usize, *const c_char) -> MppRet,
    frame_init: unsafe extern "C" fn(*mut MppHandle) -> MppRet,
    frame_deinit: unsafe extern "C" fn(*mut MppHandle) -> MppRet,
    frame_set_width: unsafe extern "C" fn(MppHandle, u32),
    frame_set_height: unsafe extern "C" fn(MppHandle, u32),
    frame_set_hor_stride: unsafe extern "C" fn(MppHandle, u32),
    frame_set_ver_stride: unsafe extern "C" fn(MppHandle, u32),
    frame_set_fmt: unsafe extern "C" fn(MppHandle, c_int),
    frame_set_eos: unsafe extern "C" fn(MppHandle, u32),
    frame_set_pts: unsafe extern "C" fn(MppHandle, i64),
    frame_set_buffer: unsafe extern "C" fn(MppHandle, MppHandle),
    frame_get_meta: unsafe extern "C" fn(MppHandle) -> MppHandle,
    meta_set_s32: unsafe extern "C" fn(MppHandle, u32, i32) -> MppRet,
    packet_deinit: unsafe extern "C" fn(*mut MppHandle) -> MppRet,
    packet_get_pos: unsafe extern "C" fn(MppHandle) -> *mut c_void,
    packet_get_length: unsafe extern "C" fn(MppHandle) -> usize,
}

/// The library names to try, in order. The stock LuckFox image has the library in `/oem/usr/lib`,
/// which is not a folder that the loader searches.
const LIBRARY_NAMES: [&str; 3] = [
    "librockchip_mpp.so.1",
    "librockchip_mpp.so",
    "/oem/usr/lib/librockchip_mpp.so.1",
];

impl Mpp {
    fn load() -> Result<Self> {
        let mut last = None;
        for name in LIBRARY_NAMES {
            // SAFETY: loading MPP runs no code of ours; its constructors are those of the
            // vendor library.
            match unsafe { Library::new(name) } {
                Ok(lib) => return Self::bind(lib),
                Err(e) => last = Some(e),
            }
        }
        Err(last.unwrap()).context("load librockchip_mpp (the Rockchip MPP library)")
    }

    fn bind(lib: Library) -> Result<Self> {
        macro_rules! sym {
            ($name:literal) => {
                // SAFETY: the type of each field is the C signature of the function of the
                // same name in the MPP headers.
                unsafe {
                    *lib.get(concat!($name, "\0").as_bytes())
                        .with_context(|| format!("MPP has no function {}", $name))?
                }
            };
        }
        Ok(Self {
            create: sym!("mpp_create"),
            init: sym!("mpp_init"),
            destroy: sym!("mpp_destroy"),
            cfg_init: sym!("mpp_enc_cfg_init"),
            cfg_deinit: sym!("mpp_enc_cfg_deinit"),
            cfg_set_s32: sym!("mpp_enc_cfg_set_s32"),
            group_get: sym!("mpp_buffer_group_get"),
            group_put: sym!("mpp_buffer_group_put"),
            buffer_get: sym!("mpp_buffer_get_with_tag"),
            buffer_import: sym!("mpp_buffer_import_with_tag"),
            buffer_put: sym!("mpp_buffer_put_with_caller"),
            buffer_write: sym!("mpp_buffer_write_with_caller"),
            frame_init: sym!("mpp_frame_init"),
            frame_deinit: sym!("mpp_frame_deinit"),
            frame_set_width: sym!("mpp_frame_set_width"),
            frame_set_height: sym!("mpp_frame_set_height"),
            frame_set_hor_stride: sym!("mpp_frame_set_hor_stride"),
            frame_set_ver_stride: sym!("mpp_frame_set_ver_stride"),
            frame_set_fmt: sym!("mpp_frame_set_fmt"),
            frame_set_eos: sym!("mpp_frame_set_eos"),
            frame_set_pts: sym!("mpp_frame_set_pts"),
            frame_set_buffer: sym!("mpp_frame_set_buffer"),
            frame_get_meta: sym!("mpp_frame_get_meta"),
            meta_set_s32: sym!("mpp_meta_set_s32"),
            packet_deinit: sym!("mpp_packet_deinit"),
            packet_get_pos: sym!("mpp_packet_get_pos"),
            packet_get_length: sym!("mpp_packet_get_length"),
            _lib: lib,
        })
    }
}

/// The tag and caller strings that the MPP buffer functions log.
const TAG: &[u8] = b"gige-bridge\0";

fn tag() -> *const c_char {
    TAG.as_ptr().cast()
}

/// The H.264 level for a picture size and frame rate: the lowest level whose macroblock rate
/// and frame size hold it (ITU-T H.264 table A-1), from 4.0 to 5.2. The encoder rating of the
/// RV1126B is level 5.0 (verify above that).
pub fn h264_level(width: u32, height: u32, fps: f64) -> i32 {
    let mbs = (width.div_ceil(16) * height.div_ceil(16)) as f64;
    let mbps = mbs * fps;
    for (level, max_mbps, max_fs) in [
        (40, 245_760.0, 8_192.0),
        (42, 522_240.0, 8_704.0),
        (50, 589_824.0, 22_080.0),
        (51, 983_040.0, 36_864.0),
    ] {
        if mbps <= max_mbps && mbs <= max_fs {
            return level;
        }
    }
    52
}

/// The config values of a session, as `(key, value, required)`. A key that is not required
/// can be missing in an older MPP.
pub fn config_values(p: &EncodeParams) -> Vec<(&'static str, i32, bool)> {
    let s = p.settings.clamped();
    let l = p.layout;
    let fps_num = (p.fps * 1000.0).round().max(1.0) as i32;
    let bps = s.max_bitrate_bps.min(i32::MAX as u64) as i32;
    vec![
        ("codec:type", MPP_VIDEO_CODING_AVC, true),
        ("prep:width", l.width as i32, true),
        ("prep:height", l.height as i32, true),
        ("prep:hor_stride", l.hor_stride as i32, true),
        ("prep:ver_stride", l.ver_stride as i32, true),
        ("prep:format", MPP_FMT_YUV420SP, true),
        ("prep:fix_chroma_en", !l.colour as i32, false),
        ("prep:fix_chroma_u", FLAT_CHROMA as i32, false),
        ("prep:fix_chroma_v", FLAT_CHROMA as i32, false),
        // The luma is the full range of the sensor. The primaries and the transfer stay unset:
        // Firefox takes a wrong matrix when the stream also names them.
        ("prep:colorrange", MPP_FRAME_RANGE_JPEG, false),
        ("prep:colorspace", MPP_FRAME_SPC_BT470BG, false),
        ("rc:mode", MPP_ENC_RC_MODE_FIXQP, true),
        ("rc:bps_target", bps, true),
        ("rc:bps_max", bps, true),
        ("rc:bps_min", bps / 16, true),
        ("rc:fps_in_flex", 0, true),
        ("rc:fps_in_num", fps_num, true),
        ("rc:fps_in_denom", 1000, true),
        ("rc:fps_out_flex", 0, true),
        ("rc:fps_out_num", fps_num, true),
        ("rc:fps_out_denom", 1000, true),
        ("rc:gop", s.gop as i32, true),
        ("rc:drop_mode", 0, false),
        ("rc:qp_init", first_qp(&s) as i32, true),
        ("rc:qp_min", s.qp_min as i32, true),
        ("rc:qp_max", s.qp_max as i32, true),
        ("rc:qp_min_i", s.qp_min as i32, true),
        ("rc:qp_max_i", s.qp_max as i32, true),
        ("h264:profile", H264_PROFILE_HIGH, true),
        ("h264:level", h264_level(l.width, l.height, p.fps), true),
        ("h264:cabac_en", 1, true),
        ("h264:cabac_idc", 0, true),
        ("h264:trans8x8", 1, true),
    ]
}

/// The QP of the first frame.
fn first_qp(s: &EncoderSettings) -> u32 {
    (s.qp_min + s.qp_max) / 2
}

/// The QP of the next frame, from the size of the last one (ADR-5V0M). The rate control of MPP is not
/// used: it corrects over seconds, so the frames swing between a fraction and several times the limit.
/// The size doubles for each 6 steps of QP down, or less.
fn next_qp(qp: u32, bytes: usize, params: &EncodeParams) -> u32 {
    let s = &params.settings;
    let limit = s.max_bitrate_bps as f64 / 8.0 / params.fps.max(1.0);
    let steps = 6.0 * (bytes.max(1) as f64 / limit).log2();
    let next = if steps > 0.0 {
        qp as f64 + steps.ceil()
    } else if steps < -3.0 {
        // Half of the way, because one step can add much more than its nominal 12 %: up to 60 % for
        // the noise of a dark picture. With a smaller gap, the QP goes up and down for each frame.
        qp as f64 + (steps / 2.0).ceil()
    } else {
        qp as f64
    };
    next.clamp(s.qp_min as f64, s.qp_max as f64) as u32
}

/// One MPP encoder context.
struct Session {
    ctx: MppCtx,
    api: *mut MppApi,
    group: MppHandle,
    /// The buffer for pictures in memory.
    cpu_buffer: MppHandle,
    /// The imported DMA buffers, by file descriptor.
    imported: HashMap<i32, MppHandle>,
    params: EncodeParams,
    qp: u32,
    warned_form: bool,
}

/// The MPP encoder.
pub struct MppEncoder {
    mpp: Mpp,
    session: Option<Session>,
}

// SAFETY: the MPP context and buffers belong to this value, and only one thread uses it at a
// time (the runner thread of its source).
unsafe impl Send for MppEncoder {}

impl MppEncoder {
    /// Loads MPP. Fails when the library is not installed.
    pub fn new() -> Result<Self> {
        Ok(Self {
            mpp: Mpp::load()?,
            session: None,
        })
    }

    fn check(ret: MppRet, what: &str) -> Result<()> {
        if ret != MPP_OK {
            bail!("MPP: {what} failed ({ret})");
        }
        Ok(())
    }

    fn open(&self, p: &EncodeParams) -> Result<Session> {
        let m = &self.mpp;
        let mut ctx: MppCtx = std::ptr::null_mut();
        let mut api: *mut MppApi = std::ptr::null_mut();
        // SAFETY: the calls follow the order of the MPP encoder example (mpi_enc_test): create,
        // init, set the config, then encode. Each pointer is valid for the call.
        unsafe {
            Self::check((m.create)(&mut ctx, &mut api), "mpp_create")?;
            let mut s = Session {
                ctx,
                api,
                group: std::ptr::null_mut(),
                cpu_buffer: std::ptr::null_mut(),
                imported: HashMap::new(),
                params: EncodeParams {
                    settings: p.settings.clamped(),
                    ..*p
                },
                qp: first_qp(&p.settings.clamped()),
                warned_form: false,
            };
            let r = (|| -> Result<()> {
                Self::check(
                    (m.init)(ctx, MPP_CTX_ENC, MPP_VIDEO_CODING_AVC),
                    "mpp_init (H.264 encoder)",
                )?;
                let mut cfg: MppHandle = std::ptr::null_mut();
                Self::check((m.cfg_init)(&mut cfg), "mpp_enc_cfg_init")?;
                let mut result = Ok(());
                for (key, value, required) in config_values(p) {
                    let k = CString::new(key).unwrap();
                    let ret = (m.cfg_set_s32)(cfg, k.as_ptr(), value);
                    if ret != MPP_OK {
                        if required {
                            result = Err(anyhow::anyhow!("MPP: config key {key} failed ({ret})"));
                            break;
                        }
                        log::info!("MPP has no config key {key}; the encoder runs without it");
                    }
                }
                if result.is_ok() {
                    result = Self::check(
                        ((*api).control)(ctx, MPP_ENC_SET_CFG, cfg),
                        "set the encoder config",
                    );
                }
                (m.cfg_deinit)(cfg);
                result?;
                let mut mode = MPP_ENC_HEADER_MODE_EACH_IDR;
                Self::check(
                    ((*api).control)(
                        ctx,
                        MPP_ENC_SET_HEADER_MODE,
                        (&mut mode as *mut c_int).cast(),
                    ),
                    "set SPS and PPS before each IDR frame",
                )?;
                let mut sei = MPP_ENC_SEI_MODE_DISABLE;
                Self::check(
                    ((*api).control)(ctx, MPP_ENC_SET_SEI_CFG, (&mut sei as *mut c_int).cast()),
                    "turn off SEI",
                )?;
                Ok(())
            })();
            if let Err(e) = r {
                self.close(s);
                return Err(e);
            }
            // A buffer group for pictures in memory: DRM buffers, else ION.
            for kind in [MPP_BUFFER_TYPE_DRM, MPP_BUFFER_TYPE_ION] {
                if (m.group_get)(&mut s.group, kind, MPP_BUFFER_INTERNAL, tag(), tag()) == MPP_OK {
                    break;
                }
                s.group = std::ptr::null_mut();
            }
            Ok(s)
        }
    }

    fn close(&self, s: Session) {
        let m = &self.mpp;
        // SAFETY: each handle came from MPP in this session and is freed once.
        unsafe {
            for (_, b) in s.imported {
                (m.buffer_put)(b, tag());
            }
            if !s.cpu_buffer.is_null() {
                (m.buffer_put)(s.cpu_buffer, tag());
            }
            if !s.group.is_null() {
                (m.group_put)(s.group);
            }
            if !s.ctx.is_null() {
                ((*s.api).reset)(s.ctx);
                (m.destroy)(s.ctx);
            }
        }
    }

    /// The MPP buffer of a picture.
    fn buffer_of(&mut self, data: &PictureData<'_>) -> Result<MppHandle> {
        let m = &self.mpp;
        let s = self
            .session
            .as_mut()
            .context("the MPP encoder is not started")?;
        let size = s.params.layout.size();
        // SAFETY: the buffers belong to the session; `data` holds at least `size` bytes.
        unsafe {
            match data {
                PictureData::Cpu(bytes) => {
                    if bytes.len() < size {
                        bail!("the picture is smaller than its layout");
                    }
                    if s.cpu_buffer.is_null() {
                        if s.group.is_null() {
                            bail!("MPP has no buffer group for pictures in memory");
                        }
                        Self::check(
                            (m.buffer_get)(s.group, &mut s.cpu_buffer, size, tag(), tag()),
                            "allocate a picture buffer",
                        )?;
                    }
                    Self::check(
                        (m.buffer_write)(
                            s.cpu_buffer,
                            0,
                            bytes.as_ptr() as *mut c_void,
                            size,
                            tag(),
                        ),
                        "copy a picture",
                    )?;
                    Ok(s.cpu_buffer)
                }
                PictureData::DmaBuf { fd, len } => {
                    if let Some(b) = s.imported.get(fd) {
                        return Ok(*b);
                    }
                    if *len < size {
                        bail!("the DMA buffer is smaller than its layout");
                    }
                    let mut info = MppBufferInfo {
                        kind: MPP_BUFFER_TYPE_EXT_DMA,
                        size: *len,
                        ptr: std::ptr::null_mut(),
                        hnd: std::ptr::null_mut(),
                        fd: *fd,
                        index: s.imported.len() as c_int,
                    };
                    let mut b: MppHandle = std::ptr::null_mut();
                    Self::check(
                        (m.buffer_import)(std::ptr::null_mut(), &mut info, &mut b, tag(), tag()),
                        "import a DMA buffer",
                    )?;
                    s.imported.insert(*fd, b);
                    Ok(b)
                }
            }
        }
    }
}

impl Encoder for MppEncoder {
    fn name(&self) -> &'static str {
        "mpp"
    }

    fn start(&mut self, params: &EncodeParams) -> Result<()> {
        self.stop();
        self.session = Some(self.open(params)?);
        Ok(())
    }

    fn encode(&mut self, picture: Picture<'_>) -> Result<Vec<Encoded>> {
        let buffer = self.buffer_of(&picture.data)?;
        let m = &self.mpp;
        let s = self.session.as_mut().unwrap();
        let l = s.params.layout;
        // SAFETY: the frame and packet are made and freed here; the buffer belongs to the
        // session.
        let data = unsafe {
            let mut frame: MppHandle = std::ptr::null_mut();
            Self::check((m.frame_init)(&mut frame), "mpp_frame_init")?;
            (m.frame_set_width)(frame, l.width);
            (m.frame_set_height)(frame, l.height);
            (m.frame_set_hor_stride)(frame, l.hor_stride);
            (m.frame_set_ver_stride)(frame, l.ver_stride);
            (m.frame_set_fmt)(frame, MPP_FMT_YUV420SP);
            (m.frame_set_eos)(frame, 0);
            (m.frame_set_pts)(frame, picture.tag as i64);
            (m.frame_set_buffer)(frame, buffer);
            let meta = (m.frame_get_meta)(frame);
            let set = (m.meta_set_s32)(meta, KEY_ENC_FRAME_QP, s.qp as i32);
            if set != MPP_OK {
                (m.frame_deinit)(&mut frame);
                Self::check(set, "set the QP of a frame")?;
            }
            let put = ((*s.api).encode_put_frame)(s.ctx, frame);
            (m.frame_deinit)(&mut frame);
            Self::check(put, "encode_put_frame")?;
            let mut packet: MppHandle = std::ptr::null_mut();
            Self::check(
                ((*s.api).encode_get_packet)(s.ctx, &mut packet),
                "encode_get_packet",
            )?;
            if packet.is_null() {
                bail!("MPP gave no packet");
            }
            let pos = (m.packet_get_pos)(packet) as *const u8;
            let len = (m.packet_get_length)(packet);
            let data = std::slice::from_raw_parts(pos, len).to_vec();
            (m.packet_deinit)(&mut packet);
            data
        };
        if data.is_empty() {
            // The output buffer of MPP has one byte for each pixel, and a larger frame comes back
            // empty. `next_qp` takes that for a small frame, and the next one is larger still.
            s.qp = s.params.settings.qp_max;
            log::warn!("frame {} is too large for the encoder", picture.tag);
            return Ok(Vec::new());
        }
        s.qp = next_qp(s.qp, data.len(), &s.params);
        if s.params.settings.gop == 1 && !s.warned_form && !is_self_contained_idr(&data) {
            log::warn!("MPP gave a unit that is not SPS, PPS and IDR; check the header mode");
            s.warned_form = true;
        }
        Ok(vec![Encoded {
            tag: picture.tag,
            data,
        }])
    }

    fn flush(&mut self) -> Result<Vec<Encoded>> {
        // The MPP encoder gives each unit in the call that encodes it.
        Ok(Vec::new())
    }

    fn stop(&mut self) {
        if let Some(s) = self.session.take() {
            self.close(s);
        }
    }
}

impl Drop for MppEncoder {
    fn drop(&mut self) {
        self.stop();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::encode::Nv12Layout;

    #[test]
    fn levels_follow_the_macroblock_rate() {
        assert_eq!(h264_level(1280, 720, 30.0), 40);
        assert_eq!(h264_level(1920, 1080, 60.0), 42);
        assert_eq!(h264_level(1920, 1200, 60.0), 50);
        assert_eq!(h264_level(1920, 1200, 100.0), 51);
        assert_eq!(h264_level(2048, 1200, 210.0), 52);
    }

    #[test]
    fn config_sets_all_intra_high_profile_with_flat_chroma() {
        let p = EncodeParams {
            layout: Nv12Layout::new(1280, 800, 1280),
            fps: 120.0,
            settings: EncoderSettings::default(),
        };
        let v = config_values(&p);
        let get = |k: &str| v.iter().find(|(key, _, _)| *key == k).unwrap().1;
        assert_eq!(get("rc:gop"), 1);
        assert_eq!(get("h264:profile"), 100);
        assert_eq!(get("prep:format"), MPP_FMT_YUV420SP);
        assert_eq!(get("prep:ver_stride"), 800);
        assert_eq!(get("prep:fix_chroma_u"), 128);
        assert_eq!((get("prep:colorrange"), get("prep:colorspace")), (2, 5));
        assert!(
            !v.iter()
                .any(|(k, _, _)| matches!(*k, "prep:colorprim" | "prep:colortrc"))
        );
        assert_eq!(get("rc:fps_in_num"), 120_000);
        assert_eq!(get("rc:bps_max"), 200_000_000);
        assert_eq!((get("rc:qp_min_i"), get("rc:qp_max_i")), (10, 40));
    }

    #[test]
    fn the_qp_brings_the_frames_under_the_limit_and_then_stays() {
        let params = |bitrate: u64| EncodeParams {
            layout: Nv12Layout::new(1280, 800, 1280),
            fps: 120.0,
            settings: EncoderSettings {
                max_bitrate_bps: bitrate,
                ..EncoderSettings::default()
            },
        };
        // A size doubles for each `steps` of QP down. The limits are 21, 42 and 208 kB.
        for steps in [3.0, 4.5, 6.0, 9.0] {
            for bitrate in [20_000_000, 40_000_000, 200_000_000] {
                let p = params(bitrate);
                let limit = bitrate as f64 / 8.0 / 120.0;
                let size = |qp: u32| 80_000.0 * 2f64.powf((25.0 - qp as f64) / steps);
                let mut qps = vec![25];
                for _ in 0..40 {
                    let qp = *qps.last().unwrap();
                    qps.push(next_qp(qp, size(qp) as usize, &p));
                }
                let end = qps[40];
                assert!(
                    qps[20..].iter().all(|&q| q == end),
                    "{steps} {bitrate}: {qps:?}"
                );
                assert!(
                    size(end) <= limit || end == 40,
                    "{steps} {bitrate}: {qps:?}"
                );
                assert!(
                    size(end) > limit / 2.0 || end == 10,
                    "{steps} {bitrate}: {qps:?}"
                );
            }
        }
        assert_eq!(next_qp(40, 1_000_000, &params(20_000_000)), 40);
        assert_eq!(next_qp(10, 0, &params(20_000_000)), 10);
    }

    /// Runs only where MPP is installed, for example on the Aura.
    #[test]
    fn encodes_when_mpp_is_installed() {
        let Ok(mut e) = MppEncoder::new() else {
            eprintln!("skip: no librockchip_mpp");
            return;
        };
        let layout = Nv12Layout::new(640, 480, 0);
        e.start(&EncodeParams {
            layout,
            fps: 30.0,
            settings: EncoderSettings::default(),
        })
        .unwrap();
        let pic = layout.blank();
        let u = e
            .encode(Picture {
                tag: 7,
                data: PictureData::Cpu(&pic),
            })
            .unwrap();
        assert_eq!(u.len(), 1);
        assert!(is_self_contained_idr(&u[0].data));
    }
}
