package com.netmate.app.receiver

import android.content.BroadcastReceiver
import android.content.Context
import android.content.Intent
import com.netmate.app.logging.NetMateLogs
import com.netmate.app.auth.AutoAuthStore
import com.netmate.app.auth.AutoAuthWorker
import com.netmate.app.service.BackgroundService

/**
 * 开机自启广播接收器
 */
class BootReceiver : BroadcastReceiver() {

    override fun onReceive(context: Context, intent: Intent) {
        if (intent.action == Intent.ACTION_BOOT_COMPLETED ||
            intent.action == "android.intent.action.QUICKBOOT_POWERON") {

            val enabled = AutoAuthStore.profileOrNull(context)?.enabled == true
            if (enabled) {
                // 只有真正启用了认证才写入开机恢复日志；NetMateLogs 会把 SQLite
                // 初始化交给 journal 线程，不能在广播主线程中同步打开数据库。
                NetMateLogs.log(context, "debug", "开机完成，恢复自动认证", "boot")
                // 自动认证的 JobScheduler 兜底不依赖开机自启开关，只要开启了自动认证就恢复
                AutoAuthWorker.schedule(context)
            }

            // 检查是否启用了开机自启（从 SharedPreferences 读取）
            val prefs = context.getSharedPreferences("netmate_native_settings_v1", Context.MODE_PRIVATE)
            val autoStartEnabled = prefs.getBoolean("auto_start_on_boot", false)

            if (autoStartEnabled) {
                NetMateLogs.log(context, "info", "开机自启已启用，启动后台服务", "boot")

                val serviceIntent = Intent(context, BackgroundService::class.java).apply {
                    action = BackgroundService.ACTION_START
                }

                try {
                    context.startForegroundService(serviceIntent)
                } catch (e: Exception) {
                    // 部分系统/厂商限制开机拉起前台服务；此时由 JobScheduler 兜底，用户打开应用后服务会再次启动
                    NetMateLogs.log(context, "warn", "系统未允许开机启动后台服务，已保留周期任务兜底", "boot")
                }
            }
        }
    }
}
