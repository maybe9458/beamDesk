use crate::{
    quartz::ffi::{
        self as cf, CFDictionaryRef, CFNumberType, CFStringRef, CFAllocatorRef,
    },
    CodecFormat, ImageTexture,
};
use base::{config::keys::OPTION_ENABLE_HWCODEC, message_proto::EncodedVideoFrames};
use hbb_common::{
    bail,
    config::{option2bool, Config},
    log, ResultType,
};
use std::{
    convert::TryFrom,
    ffi::c_void,
    ptr,
    sync::Mutex,
};

type CFTypeRef = *const c_void;
type CMFormatDescriptionRef = *mut c_void;
type CMVideoFormatDescriptionRef = *mut c_void;
type CMBlockBufferRef = *mut c_void;
type CMSampleBufferRef = *mut c_void;
type CVPixelBufferRef = *mut c_void;
type CVImageBufferRef = *mut c_void;
type VTDecompressionSessionRef = *mut c_void;
type VTSessionRef = *mut c_void;
type OSStatus = i32;

const K_CV_PIXEL_FORMAT_TYPE_32BGRA: i32 = 0x4247_5241;
const K_VT_DECODE_INFO_ASYNCHRONOUS: u32 = 1 << 0;

#[repr(C)]
#[derive(Copy, Clone)]
struct CMTime {
    value: i64,
    timescale: i32,
    flags: u32,
    epoch: i64,
}

type VTDecompressionOutputCallback = unsafe extern "C" fn(
    decompression_output_ref_con: *mut c_void,
    source_frame_ref_con: *mut c_void,
    status: OSStatus,
    info_flags: u32,
    image_buffer: CVImageBufferRef,
    presentation_time_stamp: CMTime,
    presentation_duration: CMTime,
);

#[repr(C)]
struct VTDecompressionOutputCallbackRecord {
    decompression_output_callback: Option<VTDecompressionOutputCallback>,
    decompression_output_ref_con: *mut c_void,
}

#[link(name = "CoreFoundation", kind = "framework")]
extern "C" {
    static kCFAllocatorNull: CFAllocatorRef;
}

#[link(name = "CoreVideo", kind = "framework")]
extern "C" {
    static kCVPixelBufferPixelFormatTypeKey: CFStringRef;
    static kCVPixelBufferIOSurfacePropertiesKey: CFStringRef;
    static kCVPixelBufferMetalCompatibilityKey: CFStringRef;

    fn CVPixelBufferGetWidth(pixel_buffer: CVPixelBufferRef) -> usize;
    fn CVPixelBufferGetHeight(pixel_buffer: CVPixelBufferRef) -> usize;
    #[cfg(test)]
    fn CVPixelBufferGetIOSurface(pixel_buffer: CVPixelBufferRef) -> *mut c_void;
}

#[link(name = "CoreMedia", kind = "framework")]
extern "C" {
    fn CMVideoFormatDescriptionCreateFromH264ParameterSets(
        allocator: CFAllocatorRef,
        parameter_set_count: usize,
        parameter_set_pointers: *const *const u8,
        parameter_set_sizes: *const usize,
        nal_unit_header_length: i32,
        format_description_out: *mut CMVideoFormatDescriptionRef,
    ) -> OSStatus;

    fn CMVideoFormatDescriptionCreateFromHEVCParameterSets(
        allocator: CFAllocatorRef,
        parameter_set_count: usize,
        parameter_set_pointers: *const *const u8,
        parameter_set_sizes: *const usize,
        nal_unit_header_length: i32,
        extensions: CFDictionaryRef,
        format_description_out: *mut CMVideoFormatDescriptionRef,
    ) -> OSStatus;

    fn CMBlockBufferCreateWithMemoryBlock(
        structure_allocator: CFAllocatorRef,
        memory_block: *mut c_void,
        block_length: usize,
        block_allocator: CFAllocatorRef,
        custom_block_source: *const c_void,
        offset_to_data: usize,
        data_length: usize,
        flags: u32,
        block_buffer_out: *mut CMBlockBufferRef,
    ) -> OSStatus;

    fn CMSampleBufferCreateReady(
        allocator: CFAllocatorRef,
        data_buffer: CMBlockBufferRef,
        format_description: CMFormatDescriptionRef,
        num_samples: isize,
        num_sample_timing_entries: isize,
        sample_timing_array: *const c_void,
        num_sample_size_entries: isize,
        sample_size_array: *const usize,
        sample_buffer_out: *mut CMSampleBufferRef,
    ) -> OSStatus;
}

#[link(name = "VideoToolbox", kind = "framework")]
extern "C" {
    static kVTVideoDecoderSpecification_EnableHardwareAcceleratedVideoDecoder: CFStringRef;
    static kVTDecompressionPropertyKey_RealTime: CFStringRef;

    fn VTDecompressionSessionCreate(
        allocator: CFAllocatorRef,
        video_format_description: CMVideoFormatDescriptionRef,
        video_decoder_specification: CFDictionaryRef,
        destination_image_buffer_attributes: CFDictionaryRef,
        output_callback: *const VTDecompressionOutputCallbackRecord,
        decompression_session_out: *mut VTDecompressionSessionRef,
    ) -> OSStatus;

    fn VTDecompressionSessionCanAcceptFormatDescription(
        session: VTDecompressionSessionRef,
        new_format_desc: CMFormatDescriptionRef,
    ) -> u8;

    fn VTDecompressionSessionDecodeFrame(
        session: VTDecompressionSessionRef,
        sample_buffer: CMSampleBufferRef,
        decode_flags: u32,
        source_frame_ref_con: *mut c_void,
        info_flags_out: *mut u32,
    ) -> OSStatus;

    fn VTDecompressionSessionWaitForAsynchronousFrames(
        session: VTDecompressionSessionRef,
    ) -> OSStatus;

    fn VTDecompressionSessionInvalidate(session: VTDecompressionSessionRef);

    fn VTSessionSetProperty(
        session: VTSessionRef,
        property_key: CFStringRef,
        property_value: CFTypeRef,
    ) -> OSStatus;
}

struct CfOwned(*const c_void);

impl CfOwned {
    fn new(ptr: *const c_void) -> Option<Self> {
        if ptr.is_null() {
            None
        } else {
            Some(Self(ptr))
        }
    }

    fn as_mut_ptr(&self) -> *mut c_void {
        self.0 as *mut c_void
    }
}

impl Drop for CfOwned {
    fn drop(&mut self) {
        if !self.0.is_null() {
            unsafe { cf::CFRelease(self.0) };
        }
    }
}

struct OutputSlot {
    status: OSStatus,
    pixel_buffer: CVPixelBufferRef,
}

unsafe impl Send for OutputSlot {}

impl Drop for OutputSlot {
    fn drop(&mut self) {
        if !self.pixel_buffer.is_null() {
            unsafe { cf::CFRelease(self.pixel_buffer) };
            self.pixel_buffer = ptr::null_mut();
        }
    }
}

unsafe extern "C" fn decompression_output_callback(
    decompression_output_ref_con: *mut c_void,
    _source_frame_ref_con: *mut c_void,
    status: OSStatus,
    _info_flags: u32,
    image_buffer: CVImageBufferRef,
    _pts: CMTime,
    _duration: CMTime,
) {
    if decompression_output_ref_con.is_null() {
        return;
    }
    let slot_mutex = &*(decompression_output_ref_con as *const Mutex<OutputSlot>);
    let Ok(mut slot) = slot_mutex.lock() else {
        return;
    };
    slot.status = status;
    if status == 0 && !image_buffer.is_null() {
        if !slot.pixel_buffer.is_null() {
            cf::CFRelease(slot.pixel_buffer);
        }
        cf::CFRetain(image_buffer);
        slot.pixel_buffer = image_buffer;
    }
}

pub fn enable_macos_vt_option() -> bool {
    option2bool(
        OPTION_ENABLE_HWCODEC,
        &Config::get_option(OPTION_ENABLE_HWCODEC),
    )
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

fn append_length_prefixed_nal(dst: &mut Vec<u8>, nal: &[u8]) -> ResultType<()> {
    let Ok(nal_len) = u32::try_from(nal.len()) else {
        bail!("NAL unit exceeds 4 GiB: {}", nal.len());
    };
    dst.extend_from_slice(&nal_len.to_be_bytes());
    dst.extend_from_slice(nal);
    Ok(())
}

pub struct MacosVtDecoder {
    format: CodecFormat,
    vps: Option<Vec<u8>>,
    sps: Option<Vec<u8>>,
    pps: Option<Vec<u8>>,
    format_desc: CMVideoFormatDescriptionRef,
    session: VTDecompressionSessionRef,
    // Retains the most recently decoded CVPixelBuffer for the caller until the next frame or Drop.
    last_frame: CVPixelBufferRef,
    output_slot: Box<Mutex<OutputSlot>>,
    avcc_buf: Vec<u8>,
}

unsafe impl Send for MacosVtDecoder {}

impl MacosVtDecoder {
    pub fn new(format: CodecFormat) -> ResultType<Self> {
        match format {
            CodecFormat::H264 | CodecFormat::H265 => Ok(Self {
                format,
                vps: None,
                sps: None,
                pps: None,
                format_desc: ptr::null_mut(),
                session: ptr::null_mut(),
                last_frame: ptr::null_mut(),
                output_slot: Box::new(Mutex::new(OutputSlot {
                    status: 0,
                    pixel_buffer: ptr::null_mut(),
                })),
                avcc_buf: Vec::new(),
            }),
            _ => bail!("MacosVtDecoder only supports H264 and H265, got {format:?}"),
        }
    }

    pub fn decode_frames(
        &mut self,
        frames: &EncodedVideoFrames,
    ) -> ResultType<Option<ImageTexture>> {
        let mut latest_texture = None;
        for frame in &frames.frames {
            if let Some(tex) = self.decode_annexb(&frame.data)? {
                latest_texture = Some(tex);
            }
        }
        Ok(latest_texture)
    }

    pub fn decode_annexb(&mut self, data: &[u8]) -> ResultType<Option<ImageTexture>> {
        let nals = split_annexb_nals(data);
        if nals.is_empty() {
            return Ok(None);
        }

        let mut params_changed = false;
        let mut has_vcl = false;
        self.avcc_buf.clear();

        match self.format {
            CodecFormat::H264 => {
                for nal in nals {
                    if nal.is_empty() {
                        continue;
                    }
                    let nal_type = nal[0] & 0x1F;
                    match nal_type {
                        7 => {
                            let sps = trim_param_set_trailing_zeros(nal);
                            if self.sps.as_deref() != Some(sps) {
                                self.sps = Some(sps.to_vec());
                                params_changed = true;
                            }
                        }
                        8 => {
                            let pps = trim_param_set_trailing_zeros(nal);
                            if self.pps.as_deref() != Some(pps) {
                                self.pps = Some(pps.to_vec());
                                params_changed = true;
                            }
                        }
                        9 => {}
                        1..=5 => {
                            has_vcl = true;
                            append_length_prefixed_nal(&mut self.avcc_buf, nal)?;
                        }
                        _ => {
                            append_length_prefixed_nal(&mut self.avcc_buf, nal)?;
                        }
                    }
                }
            }
            CodecFormat::H265 => {
                for nal in nals {
                    if nal.len() < 2 {
                        continue;
                    }
                    let nal_type = (nal[0] >> 1) & 0x3F;
                    match nal_type {
                        32 => {
                            let vps = trim_param_set_trailing_zeros(nal);
                            if self.vps.as_deref() != Some(vps) {
                                self.vps = Some(vps.to_vec());
                                params_changed = true;
                            }
                        }
                        33 => {
                            let sps = trim_param_set_trailing_zeros(nal);
                            if self.sps.as_deref() != Some(sps) {
                                self.sps = Some(sps.to_vec());
                                params_changed = true;
                            }
                        }
                        34 => {
                            let pps = trim_param_set_trailing_zeros(nal);
                            if self.pps.as_deref() != Some(pps) {
                                self.pps = Some(pps.to_vec());
                                params_changed = true;
                            }
                        }
                        35 => {}
                        0..=31 => {
                            has_vcl = true;
                            append_length_prefixed_nal(&mut self.avcc_buf, nal)?;
                        }
                        _ => {
                            append_length_prefixed_nal(&mut self.avcc_buf, nal)?;
                        }
                    }
                }
            }
            _ => bail!("unsupported format {:?}", self.format),
        }

        if params_changed || self.session.is_null() {
            self.ensure_session()?;
        }

        if !has_vcl || self.avcc_buf.is_empty() || self.session.is_null() {
            return Ok(None);
        }

        self.decode_avcc_buffer()
    }

    fn ensure_session(&mut self) -> ResultType<()> {
        let new_desc = match self.format {
            CodecFormat::H264 => {
                let (Some(sps), Some(pps)) = (self.sps.as_deref(), self.pps.as_deref()) else {
                    return Ok(());
                };
                let ptrs = [sps.as_ptr(), pps.as_ptr()];
                let sizes = [sps.len(), pps.len()];
                let mut desc: CMVideoFormatDescriptionRef = ptr::null_mut();
                let status = unsafe {
                    CMVideoFormatDescriptionCreateFromH264ParameterSets(
                        ptr::null_mut(),
                        ptrs.len(),
                        ptrs.as_ptr(),
                        sizes.as_ptr(),
                        4,
                        &mut desc,
                    )
                };
                if status != 0 || desc.is_null() {
                    bail!("CMVideoFormatDescriptionCreateFromH264ParameterSets failed: {status}");
                }
                desc
            }
            CodecFormat::H265 => {
                let (Some(vps), Some(sps), Some(pps)) = (
                    self.vps.as_deref(),
                    self.sps.as_deref(),
                    self.pps.as_deref(),
                ) else {
                    return Ok(());
                };
                let ptrs = [vps.as_ptr(), sps.as_ptr(), pps.as_ptr()];
                let sizes = [vps.len(), sps.len(), pps.len()];
                let mut desc: CMVideoFormatDescriptionRef = ptr::null_mut();
                let status = unsafe {
                    CMVideoFormatDescriptionCreateFromHEVCParameterSets(
                        ptr::null_mut(),
                        ptrs.len(),
                        ptrs.as_ptr(),
                        sizes.as_ptr(),
                        4,
                        ptr::null_mut(),
                        &mut desc,
                    )
                };
                if status != 0 || desc.is_null() {
                    bail!("CMVideoFormatDescriptionCreateFromHEVCParameterSets failed: {status}");
                }
                desc
            }
            _ => bail!("unsupported format {:?}", self.format),
        };

        let can_reuse = !self.session.is_null()
            && unsafe { VTDecompressionSessionCanAcceptFormatDescription(self.session, new_desc) }
                != 0;

        if !self.format_desc.is_null() {
            unsafe { cf::CFRelease(self.format_desc) };
        }
        self.format_desc = new_desc;

        if can_reuse {
            return Ok(());
        }

        self.teardown_session();

        let decoder_spec = create_decoder_specification()?;
        let dst_attrs = create_destination_pixel_buffer_attributes()?;
        let callback_record = VTDecompressionOutputCallbackRecord {
            decompression_output_callback: Some(decompression_output_callback),
            decompression_output_ref_con: (&*self.output_slot as *const Mutex<OutputSlot>)
                as *mut c_void,
        };

        let mut session: VTDecompressionSessionRef = ptr::null_mut();
        let status = unsafe {
            VTDecompressionSessionCreate(
                ptr::null_mut(),
                self.format_desc,
                decoder_spec.as_mut_ptr(),
                dst_attrs.as_mut_ptr(),
                &callback_record,
                &mut session,
            )
        };
        if status != 0 || session.is_null() {
            bail!("VTDecompressionSessionCreate failed: {status}");
        }

        let rt_status = unsafe {
            VTSessionSetProperty(
                session,
                kVTDecompressionPropertyKey_RealTime,
                cf::kCFBooleanTrue,
            )
        };
        if rt_status != 0 {
            log::debug!("VTSessionSetProperty(RealTime) returned {rt_status}");
        }

        self.session = session;
        log::info!(
            "created macOS VideoToolbox zero-copy decoder session for {:?}",
            self.format
        );
        Ok(())
    }

    fn decode_avcc_buffer(&mut self) -> ResultType<Option<ImageTexture>> {
        let data_len = self.avcc_buf.len();
        let mut raw_block: CMBlockBufferRef = ptr::null_mut();
        let status = unsafe {
            CMBlockBufferCreateWithMemoryBlock(
                ptr::null_mut(),
                self.avcc_buf.as_mut_ptr() as *mut c_void,
                data_len,
                kCFAllocatorNull,
                ptr::null(),
                0,
                data_len,
                0,
                &mut raw_block,
            )
        };
        if status != 0 || raw_block.is_null() {
            bail!("CMBlockBufferCreateWithMemoryBlock failed: {status}");
        }
        let block_buf = CfOwned::new(raw_block)
            .ok_or_else(|| hbb_common::anyhow::anyhow!("null CMBlockBuffer"))?;

        let sample_sizes = [data_len];
        let mut raw_sample: CMSampleBufferRef = ptr::null_mut();
        let status = unsafe {
            CMSampleBufferCreateReady(
                ptr::null_mut(),
                block_buf.as_mut_ptr(),
                self.format_desc,
                1,
                0,
                ptr::null(),
                sample_sizes.len() as isize,
                sample_sizes.as_ptr(),
                &mut raw_sample,
            )
        };
        if status != 0 || raw_sample.is_null() {
            bail!("CMSampleBufferCreateReady failed: {status}");
        }
        let sample_buf = CfOwned::new(raw_sample)
            .ok_or_else(|| hbb_common::anyhow::anyhow!("null CMSampleBuffer"))?;

        {
            let mut slot = self.output_slot.lock().unwrap();
            slot.status = 0;
            if !slot.pixel_buffer.is_null() {
                unsafe { cf::CFRelease(slot.pixel_buffer) };
                slot.pixel_buffer = ptr::null_mut();
            }
        }

        let mut info_flags: u32 = 0;
        let decode_status = unsafe {
            VTDecompressionSessionDecodeFrame(
                self.session,
                sample_buf.as_mut_ptr(),
                0,
                ptr::null_mut(),
                &mut info_flags,
            )
        };
        if decode_status != 0 {
            bail!("VTDecompressionSessionDecodeFrame failed: {decode_status}");
        }

        if (info_flags & K_VT_DECODE_INFO_ASYNCHRONOUS) != 0 {
            let wait_status =
                unsafe { VTDecompressionSessionWaitForAsynchronousFrames(self.session) };
            if wait_status != 0 {
                bail!("VTDecompressionSessionWaitForAsynchronousFrames failed: {wait_status}");
            }
        }

        let (cb_status, decoded_pb) = {
            let mut slot = self.output_slot.lock().unwrap();
            let pb = slot.pixel_buffer;
            slot.pixel_buffer = ptr::null_mut();
            (slot.status, pb)
        };

        if cb_status != 0 {
            if !decoded_pb.is_null() {
                unsafe { cf::CFRelease(decoded_pb) };
            }
            bail!("VideoToolbox output callback error: {cb_status}");
        }

        if decoded_pb.is_null() {
            log::trace!("VideoToolbox produced no output frame for current access unit");
            return Ok(None);
        }

        if !self.last_frame.is_null() {
            unsafe { cf::CFRelease(self.last_frame) };
        }
        self.last_frame = decoded_pb;

        let w = unsafe { CVPixelBufferGetWidth(decoded_pb) };
        let h = unsafe { CVPixelBufferGetHeight(decoded_pb) };
        Ok(Some(ImageTexture {
            texture: decoded_pb,
            w,
            h,
        }))
    }

    fn teardown_session(&mut self) {
        if !self.session.is_null() {
            unsafe {
                let _ = VTDecompressionSessionWaitForAsynchronousFrames(self.session);
                VTDecompressionSessionInvalidate(self.session);
                cf::CFRelease(self.session);
            }
            self.session = ptr::null_mut();
        }
    }
}

impl Drop for MacosVtDecoder {
    fn drop(&mut self) {
        self.teardown_session();
        if !self.format_desc.is_null() {
            unsafe { cf::CFRelease(self.format_desc) };
            self.format_desc = ptr::null_mut();
        }
        if !self.last_frame.is_null() {
            unsafe { cf::CFRelease(self.last_frame) };
            self.last_frame = ptr::null_mut();
        }
    }
}

fn create_decoder_specification() -> ResultType<CfOwned> {
    unsafe {
        let keys = [kVTVideoDecoderSpecification_EnableHardwareAcceleratedVideoDecoder];
        let values = [cf::kCFBooleanTrue];
        let dict = cf::CFDictionaryCreate(
            ptr::null_mut(),
            keys.as_ptr(),
            values.as_ptr(),
            keys.len() as i64,
            &cf::kCFTypeDictionaryKeyCallBacks,
            &cf::kCFTypeDictionaryValueCallBacks,
        );
        CfOwned::new(dict).ok_or_else(|| {
            hbb_common::anyhow::anyhow!("CFDictionaryCreate(decoder_spec) returned null")
        })
    }
}

fn create_destination_pixel_buffer_attributes() -> ResultType<CfOwned> {
    unsafe {
        let bgra_fmt = K_CV_PIXEL_FORMAT_TYPE_32BGRA;
        let pixfmt_num = CfOwned::new(cf::CFNumberCreate(
            ptr::null_mut(),
            CFNumberType::SInt32,
            (&bgra_fmt as *const i32) as *const c_void,
        ))
        .ok_or_else(|| hbb_common::anyhow::anyhow!("CFNumberCreate(32BGRA) returned null"))?;

        let empty_iosurface_dict = CfOwned::new(cf::CFDictionaryCreate(
            ptr::null_mut(),
            ptr::null(),
            ptr::null(),
            0,
            &cf::kCFTypeDictionaryKeyCallBacks,
            &cf::kCFTypeDictionaryValueCallBacks,
        ))
        .ok_or_else(|| {
            hbb_common::anyhow::anyhow!("CFDictionaryCreate(iosurface_props) returned null")
        })?;

        let keys = [
            kCVPixelBufferPixelFormatTypeKey,
            kCVPixelBufferIOSurfacePropertiesKey,
            kCVPixelBufferMetalCompatibilityKey,
        ];
        let values = [
            pixfmt_num.as_mut_ptr(),
            empty_iosurface_dict.as_mut_ptr(),
            cf::kCFBooleanTrue,
        ];

        let dict = cf::CFDictionaryCreate(
            ptr::null_mut(),
            keys.as_ptr(),
            values.as_ptr(),
            keys.len() as i64,
            &cf::kCFTypeDictionaryKeyCallBacks,
            &cf::kCFTypeDictionaryValueCallBacks,
        );
        CfOwned::new(dict).ok_or_else(|| {
            hbb_common::anyhow::anyhow!("CFDictionaryCreate(dst_attrs) returned null")
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_split_annexb_nals_mixed_start_codes() {
        let stream: &[u8] = &[
            0x00, 0x00, 0x00, 0x01, 0x67, 0x42, 0x00, 0x1e, // 4-byte SPS
            0x00, 0x00, 0x01, 0x68, 0xce, 0x38, 0x80, // 3-byte PPS
            0x00, 0x00, 0x00, 0x01, 0x65, 0x88, 0x84, 0x00, // 4-byte IDR ending with 0x00
        ];
        let nals = split_annexb_nals(stream);
        assert_eq!(nals.len(), 3);
        assert_eq!(nals[0], &[0x67, 0x42, 0x00, 0x1e]);
        assert_eq!(nals[1], &[0x68, 0xce, 0x38, 0x80]);
        assert_eq!(nals[2], &[0x65, 0x88, 0x84, 0x00]);
    }

    #[test]
    fn test_split_annexb_does_not_leak_zero_into_previous_nal() {
        let stream: &[u8] = &[
            0x00, 0x00, 0x00, 0x01, 0x40, 0x01, 0x0c, // HEVC VPS
            0x00, 0x00, 0x00, 0x01, 0x42, 0x01, 0x01, // HEVC SPS
            0x00, 0x00, 0x00, 0x01, 0x44, 0x01, 0xc0, // HEVC PPS
        ];
        let nals = split_annexb_nals(stream);
        assert_eq!(nals.len(), 3);
        assert_eq!(nals[0], &[0x40, 0x01, 0x0c]);
        assert_eq!(nals[1], &[0x42, 0x01, 0x01]);
        assert_eq!(nals[2], &[0x44, 0x01, 0xc0]);
    }

    #[test]
    fn test_macos_vt_decodes_real_h264_and_h265_idr_to_iosurface() {
        // Real 64x64 H.264 Annex-B IDR (SPS + PPS + 2 SEI + 2 IDR slices).
        let h264_idr: &[u8] = &[
            0x00, 0x00, 0x00, 0x01, 0x27, 0x64, 0x00, 0x0a, 0xac, 0x52, 0x31, 0x09, 0xb0, 0x16,
            0xa0, 0x40, 0x40, 0x46, 0x15, 0xaf, 0x7b, 0xe0, 0x20, 0x00, 0x00, 0x00, 0x01, 0x28,
            0xfe, 0x09, 0x8b, 0x00, 0x00, 0x00, 0x01, 0x06, 0x00, 0x07, 0x82, 0xef, 0x04, 0x80,
            0x00, 0x00, 0x40, 0x80, 0x00, 0x00, 0x00, 0x01, 0x06, 0x05, 0x11, 0x03, 0x87, 0xf4,
            0x4e, 0xcd, 0x0a, 0x4b, 0xdc, 0xa1, 0x94, 0x3a, 0xc3, 0xd4, 0x9b, 0x17, 0x1f, 0x00,
            0x80, 0x00, 0x00, 0x00, 0x01, 0x25, 0xb8, 0x20, 0x20, 0xbf, 0xf0, 0x84, 0x35, 0x75,
            0x7f, 0x81, 0xe5, 0x98, 0x7e, 0xe2, 0x9d, 0x72, 0x80, 0xf2, 0xc4, 0x8a, 0x07, 0x3a,
            0x70, 0x00, 0x00, 0x00, 0x01, 0x25, 0x12, 0xe0, 0x80, 0x82, 0xff, 0xf0, 0x84, 0x35,
            0x75, 0x7f, 0x81, 0xe5, 0x98, 0x7e, 0xe2, 0x9d, 0x72, 0x80, 0xf2, 0xc4, 0x8a, 0x07,
            0x3a, 0x70,
        ];
        // Real 64x64 H.265 (HEVC) Annex-B IDR (VPS + SPS + PPS + IDR_N_LP).
        let h265_idr: &[u8] = &[
            0x00, 0x00, 0x00, 0x01, 0x40, 0x01, 0x0c, 0x01, 0xff, 0xff, 0x01, 0x60, 0x00, 0x00,
            0x03, 0x00, 0xb0, 0x00, 0x00, 0x03, 0x00, 0x00, 0x03, 0x00, 0x1e, 0x17, 0x02, 0x40,
            0x00, 0x00, 0x00, 0x01, 0x42, 0x01, 0x01, 0x01, 0x60, 0x00, 0x00, 0x03, 0x00, 0xb0,
            0x00, 0x00, 0x03, 0x00, 0x00, 0x03, 0x00, 0x1e, 0xa0, 0x20, 0x81, 0x05, 0x88, 0x17,
            0x92, 0x42, 0x95, 0x04, 0x96, 0xaa, 0xaa, 0x2f, 0x55, 0x52, 0xa9, 0x73, 0xaa, 0x9f,
            0x51, 0x2a, 0xaa, 0x27, 0x55, 0x38, 0x08, 0x01, 0x00, 0x00, 0x00, 0x01, 0x44, 0x01,
            0xe0, 0x73, 0xc0, 0x4c, 0x90, 0x00, 0x00, 0x00, 0x01, 0x28, 0x01, 0xac, 0x44, 0x8f,
            0xb9, 0xff, 0xdb, 0x17, 0x2c, 0x39, 0x4e,
        ];

        for (format, frame) in [(CodecFormat::H264, h264_idr), (CodecFormat::H265, h265_idr)] {
            let mut decoder = MacosVtDecoder::new(format).expect("create vt decoder");
            // Decode twice to verify session reuse and clean CVPixelBuffer replacement.
            for _ in 0..2 {
                let tex = decoder
                    .decode_annexb(frame)
                    .expect("decode IDR")
                    .expect("expected decoded pixel buffer");
                assert!(!tex.texture.is_null());
                assert_eq!(tex.w, 64);
                assert_eq!(tex.h, 64);
                let surface = unsafe { CVPixelBufferGetIOSurface(tex.texture) };
                assert!(
                    !surface.is_null(),
                    "{:?} CVPixelBuffer must be IOSurface-backed for zero-copy Metal rendering",
                    format
                );
            }
        }
    }
}
