use jni::objects::JByteBuffer;
use jni::objects::JString;
use jni::objects::JValue;
use jni::sys::jboolean;
use jni::JNIEnv;
use jni::{
    objects::{GlobalRef, JClass, JObject},
    strings::JNIString,
    JavaVM,
};

use base::message_proto::MultiClipboards;
use hbb_common::protobuf::Message;
use jni::errors::{Error as JniError, Result as JniResult};
use lazy_static::lazy_static;
use serde::Deserialize;
use std::{
    collections::HashMap,
    ops::Not,
    os::raw::c_void,
    ptr,
    sync::{
        atomic::{AtomicI32, Ordering},
        Mutex, RwLock,
    },
    time::{Duration, Instant},
};

static ANDROID_NETWORK_TYPE: AtomicI32 = AtomicI32::new(0);

const WINDOW_FORMAT_RGBA_8888: i32 = 1;

#[repr(C)]
struct ANativeWindowBuffer {
    width: i32,
    height: i32,
    stride: i32,
    format: i32,
    bits: *mut c_void,
    reserved: [u32; 6],
}

#[link(name = "android")]
extern "C" {
    fn ANativeWindow_fromSurface(
        env: *mut jni::sys::JNIEnv,
        surface: jni::sys::jobject,
    ) -> *mut c_void;
    fn ANativeWindow_release(window: *mut c_void);
    fn ANativeWindow_setBuffersGeometry(
        window: *mut c_void,
        width: i32,
        height: i32,
        format: i32,
    ) -> i32;
    fn ANativeWindow_lock(
        window: *mut c_void,
        out_buffer: *mut ANativeWindowBuffer,
        in_out_dirty_bounds: *mut c_void,
    ) -> i32;
    fn ANativeWindow_unlockAndPost(window: *mut c_void) -> i32;
}

struct RgbaSurfaceWindow {
    window: *mut c_void,
    width: i32,
    height: i32,
}

unsafe impl Send for RgbaSurfaceWindow {}

impl Drop for RgbaSurfaceWindow {
    fn drop(&mut self) {
        if !self.window.is_null() {
            unsafe { ANativeWindow_release(self.window) };
            self.window = ptr::null_mut();
        }
    }
}

lazy_static! {
    static ref JVM: RwLock<Option<JavaVM>> = RwLock::new(None);
    static ref MAIN_SERVICE_CTX: RwLock<Option<GlobalRef>> = RwLock::new(None); // MainService -> video service / audio service / info
    static ref APPLICATION_CONTEXT: RwLock<Option<GlobalRef>> = RwLock::new(None);
    static ref VIDEO_TEXTURE_BRIDGE: RwLock<Option<GlobalRef>> = RwLock::new(None);
    static ref RGBA_SURFACES: Mutex<HashMap<usize, RgbaSurfaceWindow>> = Mutex::new(HashMap::new());
    static ref VIDEO_RAW: Mutex<FrameRaw> = Mutex::new(FrameRaw::new("video", MAX_VIDEO_FRAME_TIMEOUT));
    static ref AUDIO_RAW: Mutex<FrameRaw> = Mutex::new(FrameRaw::new("audio", MAX_AUDIO_FRAME_TIMEOUT));
    static ref NDK_CONTEXT_INITED: Mutex<bool> = Default::default();
    static ref MEDIA_CODEC_INFOS: RwLock<Option<MediaCodecInfos>> = RwLock::new(None);
    static ref CLIPBOARD_MANAGER: RwLock<Option<GlobalRef>> = RwLock::new(None);
    static ref CLIPBOARDS_HOST: Mutex<Option<MultiClipboards>> = Mutex::new(None);
    static ref CLIPBOARDS_CLIENT: Mutex<Option<MultiClipboards>> = Mutex::new(None);
}

const MAX_VIDEO_FRAME_TIMEOUT: Duration = Duration::from_millis(100);
const MAX_AUDIO_FRAME_TIMEOUT: Duration = Duration::from_millis(1000);

struct FrameRaw {
    name: &'static str,
    data: Vec<u8>,
    ready: bool,
    last_update: Instant,
    timeout: Duration,
    enable: bool,
}

impl FrameRaw {
    fn new(name: &'static str, timeout: Duration) -> Self {
        FrameRaw {
            name,
            data: Vec::new(),
            ready: false,
            last_update: Instant::now(),
            timeout,
            enable: false,
        }
    }

    fn set_enable(&mut self, value: bool) {
        self.enable = value;
        self.ready = false;
        self.data = Vec::new();
    }

    fn update(&mut self, data: *mut u8, len: usize) {
        if self.enable.not() || data.is_null() || len == 0 {
            return;
        }
        let src = unsafe { std::slice::from_raw_parts(data, len) };
        self.data.clear();
        self.data.extend_from_slice(src);
        self.ready = true;
        self.last_update = Instant::now();
    }

    fn take<'a>(&mut self, dst: &mut Vec<u8>, last: &mut Vec<u8>) -> Option<()> {
        if self.enable.not() || !self.ready {
            return None;
        }
        if self.last_update.elapsed() > self.timeout {
            log::trace!("Failed to take {} raw,timeout!", self.name);
            return None;
        }
        self.ready = false;
        // Never true: `last` starts empty and only `would_block_if_equal` fills it. Left off on
        // purpose: Android sends a frame only when the screen recomposes, so repeats are rare.
        if last.len() == self.data.len() && crate::would_block_if_equal(last, &self.data).is_err()
        {
            return None;
        }
        std::mem::swap(dst, &mut self.data);
        Some(())
    }
}

pub fn get_video_raw<'a>(dst: &mut Vec<u8>, last: &mut Vec<u8>) -> Option<()> {
    VIDEO_RAW.lock().ok()?.take(dst, last)
}

pub fn get_audio_raw<'a>(dst: &mut Vec<u8>, last: &mut Vec<u8>) -> Option<()> {
    AUDIO_RAW.lock().ok()?.take(dst, last)
}

pub fn get_clipboards(client: bool) -> Option<MultiClipboards> {
    if client {
        CLIPBOARDS_CLIENT.lock().ok()?.take()
    } else {
        CLIPBOARDS_HOST.lock().ok()?.take()
    }
}

#[no_mangle]
pub extern "system" fn Java_ffi_FFI_onVideoFrameUpdate(
    env: JNIEnv,
    _class: JClass,
    buffer: JObject,
) {
    let jb = JByteBuffer::from(buffer);
    if let Ok(data) = env.get_direct_buffer_address(&jb) {
        if let Ok(len) = env.get_direct_buffer_capacity(&jb) {
            VIDEO_RAW.lock().unwrap().update(data, len);
        }
    }
}

#[no_mangle]
pub extern "system" fn Java_ffi_FFI_onAudioFrameUpdate(
    env: JNIEnv,
    _class: JClass,
    buffer: JObject,
) {
    let jb = JByteBuffer::from(buffer);
    if let Ok(data) = env.get_direct_buffer_address(&jb) {
        if let Ok(len) = env.get_direct_buffer_capacity(&jb) {
            AUDIO_RAW.lock().unwrap().update(data, len);
        }
    }
}

#[no_mangle]
pub extern "system" fn Java_ffi_FFI_onClipboardUpdate(
    env: JNIEnv,
    _class: JClass,
    buffer: JByteBuffer,
) {
    if let Ok(data) = env.get_direct_buffer_address(&buffer) {
        if let Ok(len) = env.get_direct_buffer_capacity(&buffer) {
            let data = unsafe { std::slice::from_raw_parts(data, len) };
            if let Ok(clips) = MultiClipboards::parse_from_bytes(&data[1..]) {
                let is_client = data[0] == 1;
                if is_client {
                    *CLIPBOARDS_CLIENT.lock().unwrap() = Some(clips);
                } else {
                    *CLIPBOARDS_HOST.lock().unwrap() = Some(clips);
                }
            }
        }
    }
}

#[no_mangle]
pub extern "system" fn Java_ffi_FFI_setFrameRawEnable(
    env: JNIEnv,
    _class: JClass,
    name: JString,
    value: jboolean,
) {
    let mut env = env;
    if let Ok(name) = env.get_string(&name) {
        let name: String = name.into();
        let value = value.eq(&1);
        if name.eq("video") {
            VIDEO_RAW.lock().unwrap().set_enable(value);
        } else if name.eq("audio") {
            AUDIO_RAW.lock().unwrap().set_enable(value);
        }
    };
}

#[no_mangle]
pub extern "system" fn Java_ffi_FFI_init(env: JNIEnv, _class: JClass, ctx: JObject) {
    log::debug!("MainService init from java");
    if let Ok(jvm) = env.get_java_vm() {
        let java_vm = jvm.get_java_vm_pointer() as *mut c_void;
        let mut jvm_lock = JVM.write().unwrap();
        if jvm_lock.is_none() {
            *jvm_lock = Some(jvm);
        }
        drop(jvm_lock);
        if let Ok(context) = env.new_global_ref(ctx) {
            let context_jobject = context.as_obj().as_raw() as *mut c_void;
            *MAIN_SERVICE_CTX.write().unwrap() = Some(context);
            init_ndk_context(java_vm, context_jobject);
        }
    }
}

#[no_mangle]
pub extern "system" fn Java_ffi_FFI_setClipboardManager(
    env: JNIEnv,
    _class: JClass,
    clipboard_manager: JObject,
) {
    log::debug!("ClipboardManager init from java");
    if let Ok(jvm) = env.get_java_vm() {
        let java_vm = jvm.get_java_vm_pointer() as *mut c_void;
        let mut jvm_lock = JVM.write().unwrap();
        if jvm_lock.is_none() {
            *jvm_lock = Some(jvm);
        }
        drop(jvm_lock);
        if let Ok(manager) = env.new_global_ref(clipboard_manager) {
            *CLIPBOARD_MANAGER.write().unwrap() = Some(manager);
        }
    }
}

#[derive(Debug, Deserialize, Clone)]
pub struct MediaCodecInfo {
    pub name: String,
    pub is_encoder: bool,
    #[serde(default)]
    pub hw: Option<bool>, // api 29+
    pub mime_type: String,
    pub surface: bool,
    pub nv12: bool,
    #[serde(default)]
    pub low_latency: Option<bool>, // api 30+, decoder
    pub min_bitrate: u32,
    pub max_bitrate: u32,
    pub min_width: usize,
    pub max_width: usize,
    pub min_height: usize,
    pub max_height: usize,
}

#[derive(Debug, Deserialize, Clone)]
pub struct MediaCodecInfos {
    pub version: usize,
    pub w: usize, // aligned
    pub h: usize, // aligned
    pub codecs: Vec<MediaCodecInfo>,
}

#[no_mangle]
pub extern "system" fn Java_ffi_FFI_setCodecInfo(env: JNIEnv, _class: JClass, info: JString) {
    let mut env = env;
    if let Ok(info) = env.get_string(&info) {
        let info: String = info.into();
        if let Ok(infos) = serde_json::from_str::<MediaCodecInfos>(&info) {
            *MEDIA_CODEC_INFOS.write().unwrap() = Some(infos);
        }
    }
}

pub fn get_codec_info() -> Option<MediaCodecInfos> {
    MEDIA_CODEC_INFOS.read().unwrap().as_ref().cloned()
}

pub fn clear_codec_info() {
    *MEDIA_CODEC_INFOS.write().unwrap() = None;
}

// another way to fix "reference table overflow" error caused by new_string and call_main_service_pointer_input frequently calld
// is below, but here I change kind from string to int for performance
/*
        env.with_local_frame(10, || {
            let kind = env.new_string(kind)?;
            env.call_method(
                ctx,
                "rustPointerInput",
                "(Ljava/lang/String;III)V",
                &[
                    JValue::Object(&JObject::from(kind)),
                    JValue::Int(mask),
                    JValue::Int(x),
                    JValue::Int(y),
                ],
            )?;
            Ok(JObject::null())
        })?;
*/
pub fn call_main_service_pointer_input(kind: &str, mask: i32, x: i32, y: i32) -> JniResult<()> {
    if let (Some(jvm), Some(ctx)) = (
        JVM.read().unwrap().as_ref(),
        MAIN_SERVICE_CTX.read().unwrap().as_ref(),
    ) {
        let mut env = jvm.attach_current_thread_as_daemon()?;
        let kind = if kind == "touch" { 0 } else { 1 };
        env.call_method(
            ctx,
            "rustPointerInput",
            "(IIII)V",
            &[
                JValue::Int(kind),
                JValue::Int(mask),
                JValue::Int(x),
                JValue::Int(y),
            ],
        )?;
        return Ok(());
    } else {
        return Err(JniError::ThrowFailed(-1));
    }
}

pub fn call_main_service_key_event(data: &[u8]) -> JniResult<()> {
    if let (Some(jvm), Some(ctx)) = (
        JVM.read().unwrap().as_ref(),
        MAIN_SERVICE_CTX.read().unwrap().as_ref(),
    ) {
        let mut env = jvm.attach_current_thread_as_daemon()?;
        let data = env.byte_array_from_slice(data)?;

        env.call_method(
            ctx,
            "rustKeyEventInput",
            "([B)V",
            &[JValue::Object(&JObject::from(data))],
        )?;
        return Ok(());
    } else {
        return Err(JniError::ThrowFailed(-1));
    }
}

fn _call_clipboard_manager<S, T>(name: S, sig: T, args: &[JValue]) -> JniResult<()>
where
    S: Into<JNIString>,
    T: Into<JNIString> + AsRef<str>,
{
    if let (Some(jvm), Some(cm)) = (
        JVM.read().unwrap().as_ref(),
        CLIPBOARD_MANAGER.read().unwrap().as_ref(),
    ) {
        let mut env = jvm.attach_current_thread()?;
        env.call_method(cm, name, sig, args)?;
        return Ok(());
    } else {
        return Err(JniError::ThrowFailed(-1));
    }
}

pub fn call_clipboard_manager_update_clipboard(data: &[u8]) -> JniResult<()> {
    if let (Some(jvm), Some(cm)) = (
        JVM.read().unwrap().as_ref(),
        CLIPBOARD_MANAGER.read().unwrap().as_ref(),
    ) {
        let mut env = jvm.attach_current_thread()?;
        let data = env.byte_array_from_slice(data)?;

        env.call_method(
            cm,
            "rustUpdateClipboard",
            "([B)V",
            &[JValue::Object(&JObject::from(data))],
        )?;
        return Ok(());
    } else {
        return Err(JniError::ThrowFailed(-1));
    }
}

pub fn call_clipboard_manager_enable_client_clipboard(enable: bool) -> JniResult<()> {
    _call_clipboard_manager(
        "rustEnableClientClipboard",
        "(Z)V",
        &[JValue::Bool(jboolean::from(enable))],
    )
}

pub fn call_main_service_get_by_name(name: &str) -> JniResult<String> {
    if let (Some(jvm), Some(ctx)) = (
        JVM.read().unwrap().as_ref(),
        MAIN_SERVICE_CTX.read().unwrap().as_ref(),
    ) {
        let mut env = jvm.attach_current_thread_as_daemon()?;
        let res = env.with_local_frame(10, |env| -> JniResult<String> {
            let name = env.new_string(name)?;
            let res = env
                .call_method(
                    ctx,
                    "rustGetByName",
                    "(Ljava/lang/String;)Ljava/lang/String;",
                    &[JValue::Object(&JObject::from(name))],
                )?
                .l()?;
            let res = JString::from(res);
            let res = env.get_string(&res)?;
            let res = res.to_string_lossy().to_string();
            Ok(res)
        })?;
        Ok(res)
    } else {
        return Err(JniError::ThrowFailed(-1));
    }
}

pub fn call_main_service_set_by_name(
    name: &str,
    arg1: Option<&str>,
    arg2: Option<&str>,
) -> JniResult<()> {
    if let (Some(jvm), Some(ctx)) = (
        JVM.read().unwrap().as_ref(),
        MAIN_SERVICE_CTX.read().unwrap().as_ref(),
    ) {
        let mut env = jvm.attach_current_thread_as_daemon()?;
        env.with_local_frame(10, |env| -> JniResult<()> {
            let name = env.new_string(name)?;
            let arg1 = env.new_string(arg1.unwrap_or(""))?;
            let arg2 = env.new_string(arg2.unwrap_or(""))?;

            env.call_method(
                ctx,
                "rustSetByName",
                "(Ljava/lang/String;Ljava/lang/String;Ljava/lang/String;)V",
                &[
                    JValue::Object(&JObject::from(name)),
                    JValue::Object(&JObject::from(arg1)),
                    JValue::Object(&JObject::from(arg2)),
                ],
            )?;
            Ok(())
        })?;
        return Ok(());
    } else {
        return Err(JniError::ThrowFailed(-1));
    }
}

// Difference between MainService, MainActivity, JNI_OnLoad:
//  jvm is the same, ctx is differen and ctx of JNI_OnLoad is null.
//  cpal: all three works
//  Service(GetByName, ...): only ctx from MainService works, so use 2 init context functions
// On app start: JNI_OnLoad or MainActivity init context
// On service start first time: MainService replace the context

fn init_ndk_context(java_vm: *mut c_void, context_jobject: *mut c_void) {
    let mut lock = NDK_CONTEXT_INITED.lock().unwrap();
    if *lock {
        unsafe {
            ndk_context::release_android_context();
        }
        *lock = false;
    }
    unsafe {
        ndk_context::initialize_android_context(java_vm, context_jobject);
        #[cfg(feature = "hwcodec")]
        hwcodec::android::ffmpeg_set_java_vm(java_vm);
    }
    *lock = true;
}

fn try_init_rustls_platform_verifier(env: &mut JNIEnv, context_jobject: *mut c_void) {
    use hbb_common::config::ANDROID_RUSTLS_PLATFORM_VERIFIER_INITIALIZED as INITIALIZED;
    use std::sync::atomic::Ordering;
    let initialized = INITIALIZED.load(Ordering::Relaxed);
    if !initialized {
        let ctx_for_rustls = unsafe { JObject::from_raw(context_jobject as jni::sys::jobject) };
        if let Err(e) =
            hbb_common::rustls_platform_verifier::android::init_hosted(env, ctx_for_rustls)
        {
            log::error!("Failed to initialize rustls-platform-verifier: {:?}", e);
        } else {
            INITIALIZED.store(true, Ordering::Relaxed);
            log::info!("rustls-platform-verifier initialized successfully");
        }
    }
}

// https://cjycode.com/flutter_rust_bridge/guides/how-to/ndk-init
#[no_mangle]
pub extern "C" fn JNI_OnLoad(vm: jni::JavaVM, res: *mut std::os::raw::c_void) -> jni::sys::jint {
    if let Ok(env) = vm.get_env() {
        let vm = vm.get_java_vm_pointer() as *mut std::os::raw::c_void;
        init_ndk_context(vm, res);
    }
    jni::JNIVersion::V6.into()
}

#[no_mangle]
pub extern "system" fn Java_ffi_FFI_onAppStart(mut env: JNIEnv, _class: JClass, ctx: JObject) {
    if ctx.is_null() {
        log::error!("application context is null");
        return;
    }
    if APPLICATION_CONTEXT.read().unwrap().is_some() {
        log::info!("application context already initialized");
        return;
    }
    if let Ok(jvm) = env.get_java_vm() {
        if let Ok(context) = env.new_global_ref(ctx) {
            let java_vm = jvm.get_java_vm_pointer() as *mut c_void;
            let context_jobject = context.as_obj().as_raw() as *mut c_void;
            *APPLICATION_CONTEXT.write().unwrap() = Some(context);
            *JVM.write().unwrap() = Some(jvm);
            if let Err(error) = base::fs::android::initialize(call_document_storage) {
                log::error!("Unable to initialize document storage: {}", error);
            }
            try_init_rustls_platform_verifier(&mut env, context_jobject);
        }
    }
}

fn call_document_storage(request: &str) -> hbb_common::ResultType<String> {
    use hbb_common::anyhow::anyhow;

    const LOCAL_REFS: i32 = 4;
    let context = APPLICATION_CONTEXT
        .read()
        .unwrap()
        .clone()
        .ok_or(anyhow!("Android application context is unavailable"))?;
    let jvm = JVM.read().unwrap();
    let jvm = jvm.as_ref().ok_or(anyhow!("Android VM is unavailable"))?;
    let mut env = jvm.attach_current_thread_as_daemon()?;
    let result = env.with_local_frame(LOCAL_REFS, |env| -> JniResult<String> {
        let request = env.new_string(request)?;
        let value = env
            .call_method(
                &context,
                "rustDocumentStorage",
                "(Ljava/lang/String;)Ljava/lang/String;",
                &[JValue::Object(&JObject::from(request))],
            )?
            .l()?;
        let value = JString::from(value);
        let value = env.get_string(&value)?;
        Ok(value.into())
    });
    if result.is_err() && env.exception_check()? {
        env.exception_clear()?;
    }
    Ok(result?)
}

#[no_mangle]
pub extern "system" fn Java_ffi_FFI_setVideoTextureBridge(
    env: JNIEnv,
    _class: JClass,
    bridge: JObject,
) {
    if bridge.is_null() {
        *VIDEO_TEXTURE_BRIDGE.write().unwrap() = None;
        return;
    }
    if let Ok(jvm) = env.get_java_vm() {
        let mut jvm_lock = JVM.write().unwrap();
        if jvm_lock.is_none() {
            *jvm_lock = Some(jvm);
        }
    }
    if let Ok(global_bridge) = env.new_global_ref(bridge) {
        *VIDEO_TEXTURE_BRIDGE.write().unwrap() = Some(global_bridge);
        log::info!("Android video texture bridge registered");
    }
}

#[no_mangle]
pub extern "system" fn Java_ffi_FFI_registerAndroidRgbaSurface(
    env: JNIEnv,
    _class: JClass,
    handle: jni::sys::jlong,
    surface: JObject,
) {
    if handle <= 0 || surface.is_null() {
        return;
    }
    let window =
        unsafe { ANativeWindow_fromSurface(env.get_native_interface(), surface.as_raw()) };
    if window.is_null() {
        log::error!("ANativeWindow_fromSurface returned null for handle={handle}");
        return;
    }
    RGBA_SURFACES.lock().unwrap().insert(
        handle as usize,
        RgbaSurfaceWindow {
            window,
            width: 0,
            height: 0,
        },
    );
}

#[no_mangle]
pub extern "system" fn Java_ffi_FFI_unregisterAndroidRgbaSurface(
    _env: JNIEnv,
    _class: JClass,
    handle: jni::sys::jlong,
) {
    if handle <= 0 {
        return;
    }
    RGBA_SURFACES.lock().unwrap().remove(&(handle as usize));
}

#[no_mangle]
pub extern "system" fn Java_ffi_FFI_setNetworkType(
    _env: JNIEnv,
    _class: JClass,
    network_type: jni::sys::jint,
) {
    ANDROID_NETWORK_TYPE.store(network_type, Ordering::Relaxed);
}

pub fn get_network_type() -> i32 {
    ANDROID_NETWORK_TYPE.load(Ordering::Relaxed)
}

pub fn has_video_texture_bridge() -> bool {
    JVM.read().unwrap().is_some() && VIDEO_TEXTURE_BRIDGE.read().unwrap().is_some()
}

pub fn render_rgba_to_surface(
    handle: usize,
    data: &[u8],
    width: usize,
    height: usize,
    src_stride: usize,
) -> bool {
    if handle == 0 || width == 0 || height == 0 || src_stride < width * 4 {
        return false;
    }
    if data.len() < src_stride.saturating_mul(height) {
        return false;
    }
    let mut surfaces = RGBA_SURFACES.lock().unwrap();
    let Some(entry) = surfaces.get_mut(&handle) else {
        return false;
    };
    if entry.window.is_null() {
        return false;
    }
    let w = width as i32;
    let h = height as i32;
    if entry.width != w || entry.height != h {
        let rc = unsafe {
            ANativeWindow_setBuffersGeometry(entry.window, w, h, WINDOW_FORMAT_RGBA_8888)
        };
        if rc != 0 {
            log::error!("ANativeWindow_setBuffersGeometry({w}x{h}) failed: {rc}");
            return false;
        }
        entry.width = w;
        entry.height = h;
    }

    let mut buffer = ANativeWindowBuffer {
        width: 0,
        height: 0,
        stride: 0,
        format: 0,
        bits: ptr::null_mut(),
        reserved: [0; 6],
    };
    let lock_rc = unsafe { ANativeWindow_lock(entry.window, &mut buffer, ptr::null_mut()) };
    if lock_rc != 0 {
        return false;
    }
    if buffer.bits.is_null() || buffer.stride <= 0 || buffer.height <= 0 {
        unsafe { ANativeWindow_unlockAndPost(entry.window) };
        return false;
    }

    let copy_rows = height.min(buffer.height as usize);
    let copy_cols = width.min(buffer.width.max(0) as usize);
    let copy_bytes = copy_cols * 4;
    let dst_stride = (buffer.stride as usize) * 4;
    if copy_bytes > 0 && dst_stride >= copy_bytes {
        unsafe {
            let src_base = data.as_ptr();
            let dst_base = buffer.bits as *mut u8;
            if src_stride == dst_stride && copy_bytes == src_stride {
                ptr::copy_nonoverlapping(src_base, dst_base, copy_rows * copy_bytes);
            } else {
                for row in 0..copy_rows {
                    ptr::copy_nonoverlapping(
                        src_base.add(row * src_stride),
                        dst_base.add(row * dst_stride),
                        copy_bytes,
                    );
                }
            }
        }
    }

    let post_rc = unsafe { ANativeWindow_unlockAndPost(entry.window) };
    post_rc == 0
}

pub fn call_video_supports_codec(codec_type: i32) -> bool {
    let bridge = VIDEO_TEXTURE_BRIDGE.read().unwrap().clone();
    let Some(bridge) = bridge else {
        return false;
    };
    let jvm_guard = JVM.read().unwrap();
    let Some(jvm) = jvm_guard.as_ref() else {
        return false;
    };
    let Ok(mut env) = jvm.attach_current_thread_as_daemon() else {
        return false;
    };
    let res = env.with_local_frame(4, |env| -> JniResult<bool> {
        env.call_method(&bridge, "supportsCodec", "(I)Z", &[JValue::Int(codec_type)])?
            .z()
    });
    if res.is_err() && env.exception_check().unwrap_or(false) {
        let _ = env.exception_clear();
    }
    res.unwrap_or(false)
}

pub fn call_video_decode_frame(
    handle: usize,
    codec_type: i32,
    data: &[u8],
    csd0: Option<&[u8]>,
    csd1: Option<&[u8]>,
    reconfigure: bool,
    is_key_frame: bool,
) -> hbb_common::ResultType<i64> {
    use hbb_common::anyhow::anyhow;

    let bridge = VIDEO_TEXTURE_BRIDGE
        .read()
        .unwrap()
        .clone()
        .ok_or_else(|| anyhow!("Android video texture bridge unavailable"))?;
    let jvm_guard = JVM.read().unwrap();
    let jvm = jvm_guard
        .as_ref()
        .ok_or_else(|| anyhow!("Android JVM unavailable"))?;
    let mut env = jvm.attach_current_thread_as_daemon()?;
    let result = env.with_local_frame(16, |env| -> JniResult<i64> {
        let data_arr = JObject::from(env.byte_array_from_slice(data)?);
        let csd0_obj = match csd0 {
            Some(bytes) => JObject::from(env.byte_array_from_slice(bytes)?),
            None => JObject::null(),
        };
        let csd1_obj = match csd1 {
            Some(bytes) => JObject::from(env.byte_array_from_slice(bytes)?),
            None => JObject::null(),
        };
        env.call_method(
            &bridge,
            "decodeFrame",
            "(JI[B[B[BZZ)J",
            &[
                JValue::Long(handle as i64),
                JValue::Int(codec_type),
                JValue::Object(&data_arr),
                JValue::Object(&csd0_obj),
                JValue::Object(&csd1_obj),
                JValue::Bool(jboolean::from(reconfigure)),
                JValue::Bool(jboolean::from(is_key_frame)),
            ],
        )?
        .j()
    });
    if result.is_err() && env.exception_check().unwrap_or(false) {
        let _ = env.exception_clear();
    }
    Ok(result?)
}

pub fn call_video_release_decoder(handle: usize) {
    let bridge = VIDEO_TEXTURE_BRIDGE.read().unwrap().clone();
    let Some(bridge) = bridge else {
        return;
    };
    let jvm_guard = JVM.read().unwrap();
    let Some(jvm) = jvm_guard.as_ref() else {
        return;
    };
    let Ok(mut env) = jvm.attach_current_thread_as_daemon() else {
        return;
    };
    let res = env.with_local_frame(4, |env| -> JniResult<()> {
        env.call_method(
            &bridge,
            "releaseDecoder",
            "(J)V",
            &[JValue::Long(handle as i64)],
        )?;
        Ok(())
    });
    if res.is_err() && env.exception_check().unwrap_or(false) {
        let _ = env.exception_clear();
    }
}
