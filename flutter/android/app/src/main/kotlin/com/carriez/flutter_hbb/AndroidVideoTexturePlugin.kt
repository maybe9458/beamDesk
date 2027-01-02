package com.carriez.flutter_hbb

import android.media.MediaCodec
import android.media.MediaCodecInfo
import android.media.MediaCodecList
import android.media.MediaFormat
import android.os.Build
import android.util.Log
import android.view.Surface
import androidx.annotation.Keep
import ffi.FFI
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.MethodCall
import io.flutter.plugin.common.MethodChannel
import io.flutter.view.TextureRegistry
import java.nio.ByteBuffer
import java.util.concurrent.ConcurrentHashMap
import java.util.concurrent.atomic.AtomicLong

private const val TAG = "AndroidVideoTexture"
private const val CHANNEL_NAME = "beamdesk/android_video_texture"
private const val CODEC_H264 = 0
private const val CODEC_H265 = 1
private const val DEFAULT_INITIAL_WIDTH = 1280
private const val DEFAULT_INITIAL_HEIGHT = 720
private const val FIRST_FRAME_MAX_DEQUEUE_ATTEMPTS = 8
private const val FIRST_FRAME_DEQUEUE_TIMEOUT_US = 10_000L
private const val STEADY_DEQUEUE_TIMEOUT_US = 2_000L

private class RgbaSurfaceEntry(
    val handle: Long,
    val textureEntry: TextureRegistry.SurfaceTextureEntry,
    val surface: Surface,
) {
    fun release() {
        runCatching { FFI.unregisterAndroidRgbaSurface(handle) }
        runCatching { surface.release() }
        runCatching { textureEntry.release() }
    }
}

private class GpuSurfaceEntry(
    val handle: Long,
    val textureEntry: TextureRegistry.SurfaceTextureEntry,
    val surface: Surface,
) {
    private val lock = Any()
    private var codec: MediaCodec? = null
    private var currentCodecType: Int = -1
    private var released = false
    private var decodedFrames = 0L
    private var ptsUs = 0L
    private var outputWidth = DEFAULT_INITIAL_WIDTH
    private var outputHeight = DEFAULT_INITIAL_HEIGHT
    private val bufferInfo = MediaCodec.BufferInfo()

    fun decodeFrame(
        codecType: Int,
        data: ByteArray,
        csd0: ByteArray?,
        csd1: ByteArray?,
        reconfigure: Boolean,
        isKeyFrame: Boolean,
    ): Long = synchronized(lock) {
        if (released) return -1L
        try {
            if (codec == null || currentCodecType != codecType || reconfigure) {
                configureLocked(codecType, csd0, csd1)
            }
            val mc = codec ?: return -1L

            if (!queueInputLocked(mc, data, isKeyFrame)) {
                // Drain pending outputs once to free an input slot, then retry.
                drainOutputLocked(mc, drainFirstFrame = false)
                if (!queueInputLocked(mc, data, isKeyFrame)) {
                    Log.w(TAG, "MediaCodec input buffer unavailable for handle=$handle")
                    return 0L
                }
            }

            val rendered = drainOutputLocked(mc, drainFirstFrame = decodedFrames == 0L)
            if (rendered) {
                return (outputWidth.toLong() shl 32) or (outputHeight.toLong() and 0xFFFF_FFFFL)
            }
            return 0L
        } catch (t: Throwable) {
            Log.e(TAG, "MediaCodec decodeFrame failed for handle=$handle: ${t.message}", t)
            releaseCodecLocked()
            return -1L
        }
    }

    fun releaseDecoder() = synchronized(lock) {
        releaseCodecLocked()
    }

    fun releaseAll() = synchronized(lock) {
        released = true
        releaseCodecLocked()
        runCatching { surface.release() }
        runCatching { textureEntry.release() }
    }

    private fun configureLocked(codecType: Int, csd0: ByteArray?, csd1: ByteArray?) {
        releaseCodecLocked()
        val mime = when (codecType) {
            CODEC_H264 -> MediaFormat.MIMETYPE_VIDEO_AVC
            CODEC_H265 -> MediaFormat.MIMETYPE_VIDEO_HEVC
            else -> throw IllegalArgumentException("Unsupported codecType=$codecType")
        }
        val mc = MediaCodec.createDecoderByType(mime)
        try {
            val format = MediaFormat.createVideoFormat(
                mime,
                DEFAULT_INITIAL_WIDTH,
                DEFAULT_INITIAL_HEIGHT,
            )
            if (csd0 != null && csd0.isNotEmpty()) {
                format.setByteBuffer("csd-0", ByteBuffer.wrap(csd0))
            }
            if (csd1 != null && csd1.isNotEmpty()) {
                format.setByteBuffer("csd-1", ByteBuffer.wrap(csd1))
            }
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
                format.setInteger(MediaFormat.KEY_PRIORITY, 0)
            }
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.R) {
                val lowLatencySupported = runCatching {
                    mc.codecInfo.getCapabilitiesForType(mime)
                        .isFeatureSupported(MediaCodecInfo.CodecCapabilities.FEATURE_LowLatency)
                }.getOrDefault(false)
                if (lowLatencySupported) {
                    format.setInteger(MediaFormat.KEY_LOW_LATENCY, 1)
                }
            }
            mc.configure(format, surface, null, 0)
            mc.start()
            codec = mc
            currentCodecType = codecType
            decodedFrames = 0L
            ptsUs = 0L
            outputWidth = DEFAULT_INITIAL_WIDTH
            outputHeight = DEFAULT_INITIAL_HEIGHT
            Log.i(TAG, "Configured Android zero-copy MediaCodec ($mime) for handle=$handle")
        } catch (t: Throwable) {
            runCatching { mc.release() }
            throw t
        }
    }

    private fun queueInputLocked(mc: MediaCodec, data: ByteArray, isKeyFrame: Boolean): Boolean {
        val inIndex = mc.dequeueInputBuffer(10_000L)
        if (inIndex < 0) return false
        val inputBuffer = mc.getInputBuffer(inIndex) ?: return false
        inputBuffer.clear()
        if (data.size > inputBuffer.capacity()) {
            throw IllegalStateException(
                "Encoded frame (${data.size}) exceeds MediaCodec input buffer (${inputBuffer.capacity()})"
            )
        }
        inputBuffer.put(data)
        val flags = if (isKeyFrame) MediaCodec.BUFFER_FLAG_KEY_FRAME else 0
        ptsUs += 16_667L
        mc.queueInputBuffer(inIndex, 0, data.size, ptsUs, flags)
        return true
    }

    private fun drainOutputLocked(mc: MediaCodec, drainFirstFrame: Boolean): Boolean {
        var rendered = false
        var attempts = 0
        while (true) {
            val timeoutUs = when {
                rendered -> 0L
                drainFirstFrame -> FIRST_FRAME_DEQUEUE_TIMEOUT_US
                attempts == 0 -> STEADY_DEQUEUE_TIMEOUT_US
                else -> 0L
            }
            val outIndex = mc.dequeueOutputBuffer(bufferInfo, timeoutUs)
            when {
                outIndex >= 0 -> {
                    mc.releaseOutputBuffer(outIndex, true)
                    decodedFrames += 1L
                    rendered = true
                }
                outIndex == MediaCodec.INFO_OUTPUT_FORMAT_CHANGED -> {
                    applyOutputFormatLocked(mc.outputFormat)
                }
                outIndex == MediaCodec.INFO_TRY_AGAIN_LATER -> {
                    attempts += 1
                    if (!drainFirstFrame || rendered || attempts >= FIRST_FRAME_MAX_DEQUEUE_ATTEMPTS) {
                        break
                    }
                }
                else -> {
                    attempts += 1
                    if (attempts >= FIRST_FRAME_MAX_DEQUEUE_ATTEMPTS) {
                        break
                    }
                }
            }
        }
        return rendered
    }

    private fun applyOutputFormatLocked(format: MediaFormat) {
        val w = if (
            format.containsKey("crop-left") && format.containsKey("crop-right")
        ) {
            format.getInteger("crop-right") - format.getInteger("crop-left") + 1
        } else if (format.containsKey(MediaFormat.KEY_WIDTH)) {
            format.getInteger(MediaFormat.KEY_WIDTH)
        } else {
            outputWidth
        }
        val h = if (
            format.containsKey("crop-top") && format.containsKey("crop-bottom")
        ) {
            format.getInteger("crop-bottom") - format.getInteger("crop-top") + 1
        } else if (format.containsKey(MediaFormat.KEY_HEIGHT)) {
            format.getInteger(MediaFormat.KEY_HEIGHT)
        } else {
            outputHeight
        }
        if (w > 0 && h > 0) {
            outputWidth = w
            outputHeight = h
            runCatching { textureEntry.surfaceTexture().setDefaultBufferSize(w, h) }
        }
    }

    private fun releaseCodecLocked() {
        val mc = codec ?: return
        codec = null
        currentCodecType = -1
        decodedFrames = 0L
        runCatching { mc.stop() }
        runCatching { mc.release() }
    }
}

@Keep
object AndroidVideoTextureBridge {
    private val nextHandle = AtomicLong(1L)
    private val rgbaByTextureId = ConcurrentHashMap<Long, RgbaSurfaceEntry>()
    private val gpuByTextureId = ConcurrentHashMap<Long, GpuSurfaceEntry>()
    private val gpuByHandle = ConcurrentHashMap<Long, GpuSurfaceEntry>()
    @Volatile
    private var h264SupportedCache: Boolean? = null
    @Volatile
    private var h265SupportedCache: Boolean? = null

    private fun allocHandle(): Long {
        while (true) {
            val h = nextHandle.getAndIncrement()
            if (h > 0L) return h
            nextHandle.compareAndSet(h + 1L, 1L)
        }
    }

    fun registerRgbaTexture(renderer: TextureRegistry): Map<String, Long> {
        val entry = renderer.createSurfaceTexture()
        val surface = Surface(entry.surfaceTexture())
        val handle = allocHandle()
        val textureId = entry.id()
        FFI.registerAndroidRgbaSurface(handle, surface)
        rgbaByTextureId[textureId] = RgbaSurfaceEntry(handle, entry, surface)
        return mapOf("textureId" to textureId, "handle" to handle)
    }

    fun unregisterRgbaTexture(textureId: Long) {
        rgbaByTextureId.remove(textureId)?.release()
    }

    fun registerGpuTexture(renderer: TextureRegistry): Map<String, Long> {
        val entry = renderer.createSurfaceTexture()
        val surface = Surface(entry.surfaceTexture())
        val handle = allocHandle()
        val textureId = entry.id()
        val gpuEntry = GpuSurfaceEntry(handle, entry, surface)
        gpuByTextureId[textureId] = gpuEntry
        gpuByHandle[handle] = gpuEntry
        return mapOf("textureId" to textureId, "handle" to handle)
    }

    fun getGpuOutputHandle(textureId: Long): Long? {
        return gpuByTextureId[textureId]?.handle
    }

    fun unregisterGpuTexture(textureId: Long) {
        val entry = gpuByTextureId.remove(textureId) ?: return
        gpuByHandle.remove(entry.handle)
        entry.releaseAll()
    }

    fun releaseAll() {
        val rgbaKeys = rgbaByTextureId.keys.toList()
        for (k in rgbaKeys) {
            rgbaByTextureId.remove(k)?.release()
        }
        val gpuKeys = gpuByTextureId.keys.toList()
        for (k in gpuKeys) {
            val entry = gpuByTextureId.remove(k) ?: continue
            gpuByHandle.remove(entry.handle)
            entry.releaseAll()
        }
    }

    @Keep
    fun supportsCodec(codecType: Int): Boolean {
        val cached = when (codecType) {
            CODEC_H264 -> h264SupportedCache
            CODEC_H265 -> h265SupportedCache
            else -> return false
        }
        if (cached != null) return cached

        val mime = if (codecType == CODEC_H265) {
            MediaFormat.MIMETYPE_VIDEO_HEVC
        } else {
            MediaFormat.MIMETYPE_VIDEO_AVC
        }
        val supported = runCatching {
            val list = MediaCodecList(MediaCodecList.REGULAR_CODECS)
            list.codecInfos.any { info ->
                if (info.isEncoder) return@any false
                if (!info.supportedTypes.any { it.equals(mime, ignoreCase = true) }) {
                    return@any false
                }
                if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.Q) {
                    info.isHardwareAccelerated
                } else {
                    val lower = info.name.lowercase()
                    !lower.startsWith("omx.google.") && !lower.startsWith("c2.android.")
                }
            }
        }.getOrDefault(false)

        if (codecType == CODEC_H264) {
            h264SupportedCache = supported
        } else {
            h265SupportedCache = supported
        }
        Log.i(TAG, "Android zero-copy MediaCodec support mime=$mime -> $supported")
        return supported
    }

    @Keep
    fun decodeFrame(
        handle: Long,
        codecType: Int,
        data: ByteArray,
        csd0: ByteArray?,
        csd1: ByteArray?,
        reconfigure: Boolean,
        isKeyFrame: Boolean,
    ): Long {
        val entry = gpuByHandle[handle] ?: return -1L
        return entry.decodeFrame(codecType, data, csd0, csd1, reconfigure, isKeyFrame)
    }

    @Keep
    fun releaseDecoder(handle: Long) {
        gpuByHandle[handle]?.releaseDecoder()
    }
}

object AndroidVideoTexturePlugin {
    @Volatile
    private var channel: MethodChannel? = null

    fun attach(flutterEngine: FlutterEngine) {
        FFI.setVideoTextureBridge(AndroidVideoTextureBridge)
        val renderer = flutterEngine.renderer
        val methodChannel = MethodChannel(
            flutterEngine.dartExecutor.binaryMessenger,
            CHANNEL_NAME,
        )
        methodChannel.setMethodCallHandler { call: MethodCall, result: MethodChannel.Result ->
            when (call.method) {
                "registerRgbaTexture" -> {
                    try {
                        result.success(AndroidVideoTextureBridge.registerRgbaTexture(renderer))
                    } catch (t: Throwable) {
                        Log.e(TAG, "registerRgbaTexture failed: ${t.message}", t)
                        result.error("rgba_register_failed", t.message, null)
                    }
                }
                "unregisterRgbaTexture" -> {
                    val id = ((call.arguments as? Map<*, *>)?.get("id") as? Number)?.toLong()
                    if (id != null) {
                        AndroidVideoTextureBridge.unregisterRgbaTexture(id)
                    }
                    result.success(null)
                }
                "registerGpuTexture" -> {
                    try {
                        result.success(AndroidVideoTextureBridge.registerGpuTexture(renderer))
                    } catch (t: Throwable) {
                        Log.e(TAG, "registerGpuTexture failed: ${t.message}", t)
                        result.error("gpu_register_failed", t.message, null)
                    }
                }
                "output" -> {
                    val id = ((call.arguments as? Map<*, *>)?.get("id") as? Number)?.toLong()
                    val handle = if (id != null) {
                        AndroidVideoTextureBridge.getGpuOutputHandle(id)
                    } else {
                        null
                    }
                    result.success(handle)
                }
                "unregisterGpuTexture" -> {
                    val id = ((call.arguments as? Map<*, *>)?.get("id") as? Number)?.toLong()
                    if (id != null) {
                        AndroidVideoTextureBridge.unregisterGpuTexture(id)
                    }
                    result.success(null)
                }
                else -> result.notImplemented()
            }
        }
        channel = methodChannel
    }

    fun releaseAll() {
        channel?.setMethodCallHandler(null)
        channel = null
        AndroidVideoTextureBridge.releaseAll()
    }
}
