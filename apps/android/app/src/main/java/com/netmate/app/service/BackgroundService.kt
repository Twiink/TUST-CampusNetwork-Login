package com.netmate.app.service

import android.app.Notification
import android.app.NotificationChannel
import android.app.NotificationManager
import android.app.PendingIntent
import android.app.Service
import android.content.Context
import android.content.Intent
import android.content.pm.ServiceInfo
import android.net.ConnectivityManager
import android.net.Network
import android.net.NetworkCapabilities
import android.net.NetworkRequest
import android.os.Build
import android.os.Handler
import android.os.IBinder
import android.os.Looper
import androidx.core.app.NotificationCompat
import com.netmate.app.MainActivity
import com.netmate.app.R
import com.netmate.app.auth.AutoAuthEngine
import com.netmate.app.auth.AutoAuthResult
import com.netmate.app.auth.AutoAuthStore
import com.netmate.app.auth.LocalAddresses
import com.netmate.app.auth.ReconnectEvents
import org.json.JSONObject
import java.text.SimpleDateFormat
import java.util.Date
import java.util.Locale

/**
 * 后台服务
 *
 * 前台服务常驻，负责原生自动认证（对齐参考实现 tust-portal-desktop 的后台循环）：
 * - WiFi 网络事件（连上、能力变化如强制门户/验证状态）发生后短暂延迟立即检查
 * - 按心跳间隔定时检查，覆盖认证过期、被门户踢下线等无网络事件的情况
 * 检查与登录逻辑在 AutoAuthEngine 中，与 WorkManager 兜底任务和 JS 前台触发共用。
 */
class BackgroundService : Service() {

    companion object {
        const val CHANNEL_ID = "netmate_background_service"
        const val NOTIFICATION_ID = 1001
        const val ACTION_START = "com.netmate.app.service.START"
        const val ACTION_STOP = "com.netmate.app.service.STOP"
        const val EXTRA_INTERVAL = "interval"

        private const val DEFAULT_INTERVAL_MS = 30_000L
        private const val MIN_INTERVAL_MS = 15_000L
        /** 网络刚连上时 DHCP/门户重定向尚未就绪，稍等再检查 */
        private const val NETWORK_EVENT_DELAY_MS = 3_000L

        @Volatile
        private var isRunning = false

        /** 进程内只在首次启动服务时执行一次「启动时自动连接」 */
        @Volatile
        private var startupHandled = false

        @Volatile private var active: BackgroundService? = null
        fun configurationChanged() { active?.let { service -> service.handler.post { service.scheduleHeartbeat() } } }
        fun isServiceRunning(): Boolean = isRunning
    }

    private val handler = Handler(Looper.getMainLooper())
    private var networkCallback: ConnectivityManager.NetworkCallback? = null
    private var intervalMs = DEFAULT_INTERVAL_MS
    private var wifiConnected = false
    private var statusText = "等待网络"
    private var lastNotification: String? = null
    /** 当前 WiFi 的 SSID（连接期间记录，断开时用于重连与通知） */
    private var currentSsid: String? = null

    private val periodicCheck = object : Runnable {
        override fun run() {
            // 「启用心跳检测」关闭时不定时检测，只由网络事件与 WorkManager 兜底触发
            if (AutoAuthStore.profileOrNull(this@BackgroundService)?.heartbeatEnabled != false) {
                requestCheck("interval")
            }
            scheduleHeartbeat()
        }
    }

    private val networkEventCheck = Runnable { requestCheck(AutoAuthEngine.TRIGGER_NETWORK) }

    private val resultListener: (AutoAuthResult) -> Unit = { result ->
        val time = formatTime(result.timestamp)
        statusText = if (result.success) {
            "已自动认证 · $time"
        } else {
            "自动认证失败 · $time · ${result.message}"
        }
        handler.post { refreshNotification() }
    }

    private val recoveryListener: (JSONObject) -> Unit = { progress ->
        val target = progress.optString("ssid")
        statusText = when (progress.optString("status")) {
            "connecting" -> "正在连接 $target · ${progress.optInt("attempt")}/${progress.optInt("maxAttempts")}"
            "awaiting-system" -> "等待系统连接 $target，请在 WiFi 设置中确认"
            "authenticating" -> "正在认证 $target"
            "verifying" -> "正在确认 $target 的互联网连接"
            "success" -> "网络已恢复 · $target"
            "cooldown" -> "已断链 · ${formatTime(progress.optLong("nextRetryAt"))} 再次尝试"
            "failed" -> "网络恢复失败 · ${progress.optString("reason", "所有候选均不可用")}"
            "cancelled" -> progress.optString("reason", "自动恢复已停止")
            else -> statusText
        }
        handler.post { refreshNotification() }
    }
    private val stateListener: (JSONObject) -> Unit = { state ->
        wifiConnected = state.optBoolean("wifiConnected")
        if (state.optBoolean("internetReachable")) statusText = "互联网可达"
        else if (state.optBoolean("authenticated")) statusText = "门户已认证 · 互联网不可达"
        handler.post { refreshNotification() }
    }

    override fun onCreate() {
        super.onCreate()
        active = this
        createNotificationChannel()
        AutoAuthEngine.addListener(resultListener)
        AutoAuthEngine.statusListeners.add(stateListener)
        ReconnectEvents.listeners.add(recoveryListener)
    }

    override fun onStartCommand(intent: Intent?, flags: Int, startId: Int): Int {
        if (intent?.action == ACTION_STOP) {
            stopEverything()
            stopForeground(STOP_FOREGROUND_REMOVE)
            stopSelf()
            return START_NOT_STICKY
        }

        // Android requires startForeground soon after startForegroundService; nothing may run first.
        startInForeground(createNotification())
        // Suggestion sync makes several system calls and a disk commit; keep it off the
        // main thread so the UI's Binder connection to this process is served promptly.
        // It runs on every start: opening the app is the documented way to retry it.
        AutoAuthEngine.runConnection {
            runCatching { AutoAuthStore.loadProfile(this)?.let { com.netmate.app.auth.WifiSuggestions.reconcile(this, it) } }.onFailure {
                com.netmate.app.logging.NetMateLogs.log(this, "warn", "WiFi 建议未能恢复，请打开应用重试同步", "wifi")
            }
        }
        // Each app start re-sends START; the network watch and heartbeat are already live.
        if (isRunning) return START_STICKY
        isRunning = true
        AutoAuthEngine.runConnection { com.netmate.app.logging.NetMateLogs.log(this, "info", "后台服务已启动", "service") }

        startNetworkWatch()
        scheduleHeartbeat()

        if (!startupHandled) {
            startupHandled = true
            AutoAuthEngine.onStartup(this)
        }

        return START_STICKY
    }

    private fun scheduleHeartbeat() {
        handler.removeCallbacks(periodicCheck)
        val profile = AutoAuthStore.profileOrNull(this)
        intervalMs = ((profile?.heartbeatIntervalSeconds ?: 30) * 1000L).coerceIn(MIN_INTERVAL_MS, 300_000L)
        if (profile?.heartbeatEnabled != false) handler.postDelayed(periodicCheck, intervalMs)
    }

    override fun onBind(intent: Intent?): IBinder? = null

    override fun onDestroy() {
        AutoAuthEngine.stopReconnect(this)
        stopEverything()
        AutoAuthEngine.removeListener(resultListener)
        AutoAuthEngine.statusListeners.remove(stateListener)
        ReconnectEvents.listeners.remove(recoveryListener)
        active = null
        super.onDestroy()
    }

    private fun stopEverything() {
        com.netmate.app.logging.NetMateLogs.log(this, "info", "后台服务已停止", "service")
        handler.removeCallbacks(periodicCheck)
        handler.removeCallbacks(networkEventCheck)
        stopNetworkWatch()
        isRunning = false
    }

    private fun startInForeground(notification: Notification) {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.UPSIDE_DOWN_CAKE) {
            startForeground(NOTIFICATION_ID, notification, ServiceInfo.FOREGROUND_SERVICE_TYPE_SPECIAL_USE)
        } else {
            startForeground(NOTIFICATION_ID, notification)
        }
    }

    private fun requestCheck(trigger: String) {
        AutoAuthEngine.checkAsync(this, trigger)
    }

    /**
     * 创建通知渠道 (Android 8.0+)
     */
    private fun createNotificationChannel() {
        if (Build.VERSION.SDK_INT >= Build.VERSION_CODES.O) {
            val channel = NotificationChannel(
                CHANNEL_ID,
                "后台服务",
                NotificationManager.IMPORTANCE_LOW
            ).apply {
                description = "NetMate 校园网自动认证服务"
                setShowBadge(false)
            }

            val notificationManager = getSystemService(NotificationManager::class.java)
            notificationManager.createNotificationChannel(channel)
        }
    }

    /**
     * 创建前台通知
     */
    private fun createNotification(): Notification {
        val pendingIntent = PendingIntent.getActivity(
            this,
            0,
            Intent(this, MainActivity::class.java),
            PendingIntent.FLAG_IMMUTABLE
        )

        val title = if (wifiConnected) "NetMate 自动认证运行中" else "NetMate 等待 WiFi"
        return NotificationCompat.Builder(this, CHANNEL_ID)
            .setContentTitle(title)
            .setContentText(statusText)
            .setSmallIcon(R.drawable.ic_netmate)
            .setContentIntent(pendingIntent)
            .setOngoing(true)
            .setSilent(true)
            .build()
    }

    private fun refreshNotification() {
        if (!isRunning) return
        val key = "$wifiConnected:$statusText"
        if (key == lastNotification) return
        lastNotification = key
        val notificationManager = getSystemService(Context.NOTIFICATION_SERVICE) as NotificationManager
        notificationManager.notify(NOTIFICATION_ID, createNotification())
    }

    /**
     * 监听 WiFi 网络事件：连上或能力变化（强制门户、验证状态）时尽快检查一次
     */
    private fun startNetworkWatch() {
        stopNetworkWatch()

        val callback = object : ConnectivityManager.NetworkCallback() {
            override fun onAvailable(network: Network) {
                val ssid = AutoAuthEngine.readSsid(this@BackgroundService, network)
                handler.post {
                    if (ssid != null) currentSsid = ssid
                    wifiConnected = true
                    statusText = "WiFi 已连接 · ${formatTime(System.currentTimeMillis())}"
                    refreshNotification()
                    scheduleNetworkEventCheck()
                }
            }

            /** Last (captive, validated) pair per network; signal and bandwidth updates repeat it. */
            private val reachability = java.util.concurrent.ConcurrentHashMap<Network, Pair<Boolean, Boolean>>()

            override fun onCapabilitiesChanged(network: Network, capabilities: NetworkCapabilities) {
                val captive = capabilities.hasCapability(NetworkCapabilities.NET_CAPABILITY_CAPTIVE_PORTAL)
                val validated = capabilities.hasCapability(NetworkCapabilities.NET_CAPABILITY_VALIDATED)
                if (reachability.put(network, captive to validated) == captive to validated) return
                if (captive || !validated) {
                    handler.post { scheduleNetworkEventCheck() }
                }
            }

            override fun onLost(network: Network) {
                reachability.remove(network)
                handler.post {
                    // 切换 WiFi 时旧网络的 onLost 可能晚于新网络的 onAvailable，仍有 WiFi 时不算断开
                    if (LocalAddresses.wifiNetworks(connectivityManager).any { it != network }) {
                        return@post
                    }
                    val lostSsid = currentSsid
                    currentSsid = null
                    wifiConnected = false
                    statusText = "WiFi 未连接 · ${formatTime(System.currentTimeMillis())}"
                    handler.removeCallbacks(networkEventCheck)
                    refreshNotification()
                    AutoAuthEngine.onWifiLost(this@BackgroundService, lostSsid)
                }
            }
        }
        val request = NetworkRequest.Builder()
            .addTransportType(NetworkCapabilities.TRANSPORT_WIFI)
            .build()
        connectivityManager.registerNetworkCallback(request, callback)
        networkCallback = callback

        // The snapshot makes several system calls; read it off the main thread.
        AutoAuthEngine.runConnection {
            val snapshot = com.netmate.app.auth.WifiEnvironment.snapshot(this)
            handler.post {
                if (networkCallback !== callback) return@post
                wifiConnected = snapshot.connected
                if (currentSsid == null) currentSsid = snapshot.ssid
                refreshNotification()
            }
        }
    }

    /** 合并短时间内的多次网络事件，只检查一次 */
    private fun scheduleNetworkEventCheck() {
        handler.removeCallbacks(networkEventCheck)
        handler.postDelayed(networkEventCheck, NETWORK_EVENT_DELAY_MS)
    }

    private fun stopNetworkWatch() {
        networkCallback?.let {
            try {
                connectivityManager.unregisterNetworkCallback(it)
            } catch (_: Exception) {
                // callback 未注册时忽略
            }
        }
        networkCallback = null
    }

    private val connectivityManager: ConnectivityManager
        get() = getSystemService(Context.CONNECTIVITY_SERVICE) as ConnectivityManager

    private fun formatTime(timestamp: Long): String =
        SimpleDateFormat("HH:mm:ss", Locale.getDefault()).format(Date(timestamp))
}
