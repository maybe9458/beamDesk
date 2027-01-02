#[cfg(target_os = "android")]
use crate::ImageTexture;
use crate::CodecFormat;
#[cfg(target_os = "android")]
use base::{config::keys::OPTION_ENABLE_HWCODEC, message_proto::EncodedVideoFrames};
#[cfg(target_os = "android")]
use hbb_common::{
    bail,
    config::{option2bool, Config},
    lazy_static, log, ResultType,
};
#[cfg(target_os = "android")]
use std::{
    ffi::c_void,
    sync::{Condvar, Mutex},
    time::{Duration, Instant},
};

#[cfg(target_os = "android")]
const SURFACE_WAIT_TIMEOUT: Duration = Duration::from_millis(150);

#[cfg(target_os = "android")]
lazy_static::lazy_static! {
    static ref ACTIVE_SURFACE: (Mutex<usize>, Condvar) = (Mutex::new(0), Condvar::new());
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct ParsedAccessUnit<'a> {
    pub vps: Option<&'a [u8]>,
    pub sps: Option<&'a [u8]>,
    pub pps: Option<&'a [u8]>,
    pub has_vcl: bool,
    pub is_key_frame: bool,
}

pub(crate) fn split_annexb_nals(data: &[u8]) -> Vec<&[u8]> {
    let mut nals = Vec::new();
    let len = data.len();
    let mut i = 0;
    let mut nal_start: Option<usize> = None;

    while i < len {
        // Check 4-byte start code before 3-byte so the leading zero byte is not left on the previous NAL.
        let sc_len = if i + 3 < len
            && data[i] == 0
            && data[i + 1] == 0
            && data[i + 2] == 0
            && data[i + 3] == 1
        {
            4
        } else if i + 2 < len && data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1 {
            3
        } else {
            0
        };

        if sc_len > 0 {
            if let Some(start) = nal_start {
                if i > start {
                    nals.push(&data[start..i]);
                }
            }
            i += sc_len;
            nal_start = Some(i);
        } else {
            i += 1;
        }
    }

    if let Some(start) = nal_start {
        if len > start {
            nals.push(&data[start..len]);
        }
    }

    nals
}

fn trim_param_set_trailing_zeros(nal: &[u8]) -> &[u8] {
    let mut end = nal.len();
    while end > 1 && nal[end - 1] == 0 {
        end -= 1;
    }
    &nal[..end]
}

pub(crate) fn parse_annexb_access_unit(format: CodecFormat, data: &[u8]) -> ParsedAccessUnit<'_> {
    let mut parsed = ParsedAccessUnit::default();
    let nals = split_annexb_nals(data);

    match format {
        CodecFormat::H264 => {
            for nal in nals {
                if nal.is_empty() {
                    continue;
                }
                match nal[0] & 0x1F {
                    7 => parsed.sps = Some(trim_param_set_trailing_zeros(nal)),
                    8 => parsed.pps = Some(trim_param_set_trailing_zeros(nal)),
                    5 => {
                        parsed.has_vcl = true;
                        parsed.is_key_frame = true;
                    }
                    1..=4 => {
                        parsed.has_vcl = true;
                    }
                    _ => {}
                }
            }
        }
        CodecFormat::H265 => {
            for nal in nals {
                if nal.len() < 2 {
                    continue;
                }
                match (nal[0] >> 1) & 0x3F {
                    32 => parsed.vps = Some(trim_param_set_trailing_zeros(nal)),
                    33 => parsed.sps = Some(trim_param_set_trailing_zeros(nal)),
                    34 => parsed.pps = Some(trim_param_set_trailing_zeros(nal)),
                    16..=21 => {
                        parsed.has_vcl = true;
                        parsed.is_key_frame = true;
                    }
                    0..=31 => {
                        parsed.has_vcl = true;
                    }
                    _ => {}
                }
            }
        }
        _ => {}
    }

    parsed
}

pub(crate) fn build_csd_buffers(
    format: CodecFormat,
    vps: Option<&[u8]>,
    sps: Option<&[u8]>,
    pps: Option<&[u8]>,
) -> Option<(Vec<u8>, Option<Vec<u8>>)> {
    const START_CODE: &[u8; 4] = &[0, 0, 0, 1];
    match format {
        CodecFormat::H264 => {
            let (Some(sps), Some(pps)) = (sps, pps) else {
                return None;
            };
            let mut csd0 = Vec::with_capacity(4 + sps.len());
            csd0.extend_from_slice(START_CODE);
            csd0.extend_from_slice(sps);
            let mut csd1 = Vec::with_capacity(4 + pps.len());
            csd1.extend_from_slice(START_CODE);
            csd1.extend_from_slice(pps);
            Some((csd0, Some(csd1)))
        }
        CodecFormat::H265 => {
            let (Some(vps), Some(sps), Some(pps)) = (vps, sps, pps) else {
                return None;
            };
            let mut csd0 = Vec::with_capacity(12 + vps.len() + sps.len() + pps.len());
            csd0.extend_from_slice(START_CODE);
            csd0.extend_from_slice(vps);
            csd0.extend_from_slice(START_CODE);
            csd0.extend_from_slice(sps);
            csd0.extend_from_slice(START_CODE);
            csd0.extend_from_slice(pps);
            Some((csd0, None))
        }
        _ => None,
    }
}

pub(crate) fn unpack_dimensions(packed: i64) -> Option<(usize, usize)> {
    if packed <= 0 {
        return None;
    }
    let w = ((packed as u64) >> 32) as usize;
    let h = ((packed as u64) & 0xFFFF_FFFF) as usize;
    if w > 0 && h > 0 {
        Some((w, h))
    } else {
        None
    }
}

#[cfg(target_os = "android")]
pub fn enable_android_surface_option() -> bool {
    option2bool(
        OPTION_ENABLE_HWCODEC,
        &Config::get_option(OPTION_ENABLE_HWCODEC),
    )
}

#[cfg(target_os = "android")]
pub fn android_surface_supports_codec(format: CodecFormat) -> bool {
    let codec_type = match format {
        CodecFormat::H264 => 0,
        CodecFormat::H265 => 1,
        _ => return false,
    };
    crate::android::ffi::call_video_supports_codec(codec_type)
}

#[cfg(target_os = "android")]
pub fn set_active_surface_handle(handle: usize) {
    let (lock, cvar) = &*ACTIVE_SURFACE;
    let mut guard = lock.lock().unwrap();
    *guard = handle;
    cvar.notify_all();
}

#[cfg(target_os = "android")]
fn wait_active_surface_handle(timeout: Duration) -> usize {
    let (lock, cvar) = &*ACTIVE_SURFACE;
    let mut guard = lock.lock().unwrap();
    if *guard != 0 {
        return *guard;
    }
    let deadline = Instant::now() + timeout;
    while *guard == 0 {
        let now = Instant::now();
        if now >= deadline {
            break;
        }
        let (next_guard, wait_res) = cvar.wait_timeout(guard, deadline - now).unwrap();
        guard = next_guard;
        if wait_res.timed_out() {
            break;
        }
    }
    *guard
}

#[cfg(target_os = "android")]
pub struct AndroidSurfaceDecoder {
    format: CodecFormat,
    codec_type: i32,
    vps: Option<Vec<u8>>,
    sps: Option<Vec<u8>>,
    pps: Option<Vec<u8>>,
    active_handle: usize,
    needs_configure: bool,
}

#[cfg(target_os = "android")]
impl AndroidSurfaceDecoder {
    pub fn new(format: CodecFormat) -> ResultType<Self> {
        let codec_type = match format {
            CodecFormat::H264 => 0,
            CodecFormat::H265 => 1,
            _ => bail!("AndroidSurfaceDecoder only supports H264 and H265, got {format:?}"),
        };
        Ok(Self {
            format,
            codec_type,
            vps: None,
            sps: None,
            pps: None,
            active_handle: 0,
            needs_configure: true,
        })
    }

    pub fn decode_frames(
        &mut self,
        frames: &EncodedVideoFrames,
    ) -> ResultType<Option<ImageTexture>> {
        let mut latest_texture = None;

        for frame in &frames.frames {
            let parsed = parse_annexb_access_unit(self.format, &frame.data);
            if let Some(vps) = parsed.vps {
                if self.vps.as_deref() != Some(vps) {
                    self.vps = Some(vps.to_vec());
                    self.needs_configure = true;
                }
            }
            if let Some(sps) = parsed.sps {
                if self.sps.as_deref() != Some(sps) {
                    self.sps = Some(sps.to_vec());
                    self.needs_configure = true;
                }
            }
            if let Some(pps) = parsed.pps {
                if self.pps.as_deref() != Some(pps) {
                    self.pps = Some(pps.to_vec());
                    self.needs_configure = true;
                }
            }

            if !parsed.has_vcl {
                continue;
            }

            let Some((csd0, csd1)) = build_csd_buffers(
                self.format,
                self.vps.as_deref(),
                self.sps.as_deref(),
                self.pps.as_deref(),
            ) else {
                log::trace!(
                    "AndroidSurfaceDecoder waiting for parameter sets ({:?})",
                    self.format
                );
                continue;
            };

            let handle = wait_active_surface_handle(SURFACE_WAIT_TIMEOUT);
            if handle == 0 {
                bail!("Android GPU SurfaceTexture handle not registered within timeout");
            }
            if self.active_handle != 0 && self.active_handle != handle {
                crate::android::ffi::call_video_release_decoder(self.active_handle);
                self.needs_configure = true;
            }
            self.active_handle = handle;

            let reconfigure = self.needs_configure;
            let packed = crate::android::ffi::call_video_decode_frame(
                handle,
                self.codec_type,
                &frame.data,
                if reconfigure {
                    Some(csd0.as_slice())
                } else {
                    None
                },
                if reconfigure {
                    csd1.as_deref()
                } else {
                    None
                },
                reconfigure,
                parsed.is_key_frame,
            )?;

            if packed < 0 {
                bail!("Android MediaCodec Surface decode failed with code {packed}");
            }
            self.needs_configure = false;
            if let Some((w, h)) = unpack_dimensions(packed) {
                latest_texture = Some(ImageTexture {
                    texture: handle as *mut c_void,
                    w,
                    h,
                });
            }
        }

        Ok(latest_texture)
    }
}

#[cfg(target_os = "android")]
impl Drop for AndroidSurfaceDecoder {
    fn drop(&mut self) {
        if self.active_handle != 0 {
            crate::android::ffi::call_video_release_decoder(self.active_handle);
            self.active_handle = 0;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_parse_h264_idr_and_build_csd() {
        let stream: &[u8] = &[
            0x00, 0x00, 0x00, 0x01, 0x67, 0x42, 0xc0, 0x1e, // SPS
            0x00, 0x00, 0x01, 0x68, 0xce, 0x3c, 0x80, // PPS
            0x00, 0x00, 0x00, 0x01, 0x65, 0x88, 0x84, // IDR
        ];
        let parsed = parse_annexb_access_unit(CodecFormat::H264, stream);
        assert_eq!(parsed.sps, Some(&[0x67, 0x42, 0xc0, 0x1e][..]));
        assert_eq!(parsed.pps, Some(&[0x68, 0xce, 0x3c, 0x80][..]));
        assert!(parsed.has_vcl);
        assert!(parsed.is_key_frame);

        let (csd0, csd1) =
            build_csd_buffers(CodecFormat::H264, None, parsed.sps, parsed.pps).unwrap();
        assert_eq!(csd0, vec![0, 0, 0, 1, 0x67, 0x42, 0xc0, 0x1e]);
        assert_eq!(csd1, Some(vec![0, 0, 0, 1, 0x68, 0xce, 0x3c, 0x80]));
    }

    #[test]
    fn test_parse_h265_idr_and_build_combined_csd0() {
        let stream: &[u8] = &[
            0x00, 0x00, 0x00, 0x01, 0x40, 0x01, 0x0c, // VPS (type 32)
            0x00, 0x00, 0x00, 0x01, 0x42, 0x01, 0x01, // SPS (type 33)
            0x00, 0x00, 0x00, 0x01, 0x44, 0x01, 0xc0, // PPS (type 34)
            0x00, 0x00, 0x00, 0x01, 0x28, 0x01, 0xac, // IDR_N_LP (type 20)
        ];
        let parsed = parse_annexb_access_unit(CodecFormat::H265, stream);
        assert_eq!(parsed.vps, Some(&[0x40, 0x01, 0x0c][..]));
        assert_eq!(parsed.sps, Some(&[0x42, 0x01, 0x01][..]));
        assert_eq!(parsed.pps, Some(&[0x44, 0x01, 0xc0][..]));
        assert!(parsed.has_vcl);
        assert!(parsed.is_key_frame);

        let (csd0, csd1) =
            build_csd_buffers(CodecFormat::H265, parsed.vps, parsed.sps, parsed.pps).unwrap();
        assert!(csd1.is_none());
        assert_eq!(
            csd0,
            vec![
                0, 0, 0, 1, 0x40, 0x01, 0x0c, // VPS
                0, 0, 0, 1, 0x42, 0x01, 0x01, // SPS
                0, 0, 0, 1, 0x44, 0x01, 0xc0, // PPS
            ]
        );
    }

    #[test]
    fn test_unpack_dimensions() {
        let packed = ((1920i64) << 32) | 1080i64;
        assert_eq!(unpack_dimensions(packed), Some((1920, 1080)));
        assert_eq!(unpack_dimensions(0), None);
        assert_eq!(unpack_dimensions(-1), None);
    }
}
