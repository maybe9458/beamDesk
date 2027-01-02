package com.carriez.flutter_hbb

import android.content.Context
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.os.Build
import android.os.Handler
import android.os.Looper
import android.telephony.TelephonyManager
import android.util.Log
import ffi.FFI
import io.flutter.embedding.engine.FlutterEngine
import io.flutter.plugin.common.MethodCall
import io.flutter.plugin.common.MethodChannel

private const val NET_TAG = "AndroidNetworkMonitor"
private const val NET_CHANNEL_NAME = "beamdesk/android_network"

// Must match BackNotification.NetworkType in message.proto.
private const val NET_UNKNOWN = 0
private const val NET_WIFI = 1
private const val NET_CELLULAR = 2
private const val NET_4G = 3
private const val NET_5G = 4

object AndroidNetworkMonitor {
    private val mainHandler = Handler(Looper.getMainLooper())
    private val lock = Any()

    @Volatile
    private var appContext: Context? = null
    @Volatile
    private var channel: MethodChannel? = null
    @Volatile
    private var currentCode: Int = NET_UNKNOWN
    private var callbackRegistered = false
    private var networkCallback: ConnectivityManager.NetworkCallback? = null

    fun ensureStarted(context: Context) {
        val ctx = context.applicationContext
        synchronized(lock) {
            appContext = ctx
            refreshLocked(ctx, forceNotify = true)
            if (!callbackRegistered && Build.VERSION.SDK_INT >= Build.VERSION_CODES.N) {
                val cm = ctx.getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager
                if (cm != null) {
                    val cb = object : ConnectivityManager.NetworkCallback() {
                        override fun onAvailable(network: Network) {
                            refreshFromCallback()
                        }

                        override fun onCapabilitiesChanged(
                            network: Network,
                            networkCapabilities: NetworkCapabilities,
                        ) {
                            refreshFromCallback()
                        }

                        override fun onLost(network: Network) {
                            refreshFromCallback()
                        }
                    }
                    runCatching {
                        cm.registerDefaultNetworkCallback(cb)
                        networkCallback = cb
                        callbackRegistered = true
                    }.onFailure {
                        Log.w(NET_TAG, "registerDefaultNetworkCallback failed: ${it.message}")
                    }
                }
            }
        }
    }

    fun attach(context: Context, flutterEngine: FlutterEngine) {
        ensureStarted(context)
        val methodChannel = MethodChannel(
            flutterEngine.dartExecutor.binaryMessenger,
            NET_CHANNEL_NAME,
        )
        methodChannel.setMethodCallHandler { call: MethodCall, result: MethodChannel.Result ->
            when (call.method) {
                "getNetworkType" -> {
                    val ctx = appContext ?: context.applicationContext
                    val code = synchronized(lock) {
                        refreshLocked(ctx, forceNotify = false)
                        currentCode
                    }
                    result.success(codeToName(code))
                }
                else -> result.notImplemented()
            }
        }
        channel = methodChannel
    }

    fun detachChannel() {
        channel?.setMethodCallHandler(null)
        channel = null
    }

    private fun refreshFromCallback() {
        val ctx = appContext ?: return
        synchronized(lock) {
            refreshLocked(ctx, forceNotify = false)
        }
    }

    private fun refreshLocked(context: Context, forceNotify: Boolean) {
        val next = queryNetworkCode(context)
        val changed = next != currentCode
        currentCode = next
        if (changed || forceNotify) {
            runCatching { FFI.setNetworkType(next) }
        }
        if (changed) {
            val name = codeToName(next)
            mainHandler.post {
                channel?.invokeMethod("onNetworkTypeChanged", name)
            }
        }
    }

    private fun queryNetworkCode(context: Context): Int {
        val cm = context.getSystemService(Context.CONNECTIVITY_SERVICE) as? ConnectivityManager
            ?: return NET_UNKNOWN
        return runCatching {
            if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.M) {
                val active = cm.activeNetwork ?: return@runCatching NET_UNKNOWN
                val caps = cm.getNetworkCapabilities(active) ?: return@runCatching NET_UNKNOWN
                when {
                    caps.hasTransport(NetworkCapabilities.TRANSPORT_WIFI) ||
                        caps.hasTransport(NetworkCapabilities.TRANSPORT_ETHERNET) -> NET_WIFI
                    caps.hasTransport(NetworkCapabilities.TRANSPORT_CELLULAR) ->
                        classifyCellular(context, cm)
                    else -> NET_UNKNOWN
                }
            } else {
                @Suppress("DEPRECATION")
                val info = cm.activeNetworkInfo ?: return@runCatching NET_UNKNOWN
                @Suppress("DEPRECATION")
                when (info.type) {
                    ConnectivityManager.TYPE_WIFI,
                    ConnectivityManager.TYPE_ETHERNET -> NET_WIFI
                    ConnectivityManager.TYPE_MOBILE -> classifySubtype(info.subtype)
                    else -> NET_UNKNOWN
                }
            }
        }.getOrDefault(NET_UNKNOWN)
    }

    private fun classifyCellular(context: Context, cm: ConnectivityManager): Int {
        val tm = context.getSystemService(Context.TELEPHONY_SERVICE) as? TelephonyManager
        if (tm != null && Build.VERSION.SDK_INT >= Build.VERSION_CODES.N) {
            val dataType = runCatching { tm.dataNetworkType }.getOrNull()
            if (dataType != null && dataType != TelephonyManager.NETWORK_TYPE_UNKNOWN) {
                return classifySubtype(dataType)
            }
        }
        // Fallback when READ_PHONE_STATE is not granted on Android 11+.
        val legacySubtype = runCatching {
            @Suppress("DEPRECATION")
            cm.activeNetworkInfo?.subtype
        }.getOrNull()
        if (legacySubtype != null && legacySubtype != TelephonyManager.NETWORK_TYPE_UNKNOWN) {
            return classifySubtype(legacySubtype)
        }
        return NET_CELLULAR
    }

    private fun classifySubtype(subtype: Int): Int {
        // 20 = NETWORK_TYPE_NR (5G), 13 = LTE, 18 = IWLAN, 19 = LTE_CA (4G)
        return when (subtype) {
            20 -> NET_5G
            TelephonyManager.NETWORK_TYPE_LTE, 18, 19 -> NET_4G
            else -> NET_CELLULAR
        }
    }

    private fun codeToName(code: Int): String = when (code) {
        NET_WIFI -> "wifi"
        NET_CELLULAR -> "cellular"
        NET_4G -> "4g"
        NET_5G -> "5g"
        else -> "unknown"
    }
}
