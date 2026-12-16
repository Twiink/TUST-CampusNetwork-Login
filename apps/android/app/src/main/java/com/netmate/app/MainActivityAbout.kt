package com.netmate.app

import android.content.ActivityNotFoundException
import android.content.Intent
import android.net.Uri
import android.view.Gravity
import android.view.View
import android.widget.ImageView
import android.widget.LinearLayout
import org.json.JSONObject

internal fun MainActivity.about() {
    val root = column()
    val hero = root.box(params = margins(top = 14, bottom = 24)).apply {
        gravity = Gravity.CENTER_HORIZONTAL
    }
    hero.addView(ImageView(this).apply {
        setImageResource(R.mipmap.ic_launcher)
        importantForAccessibility = View.IMPORTANT_FOR_ACCESSIBILITY_NO
    }, LinearLayout.LayoutParams(dp(56), dp(56)))
    val title = hero.box(false, margins(top = 8, bottom = 6, width = -2))
    title.text("NetMate", 26f, 800)
    badge(title, "v${BuildConfig.VERSION_NAME}", false)
    hero.secondary("天津科技大学校园网自动认证与跨平台 WiFi 守护工具", 13f).gravity = Gravity.CENTER
    hero.secondary("Android 原生客户端 · 本地后台守护", 12f).apply {
        layoutParams = margins(top = 6)
        gravity = Gravity.CENTER
    }

    val project = panel(root)
    updateCard = project.box()
    renderUpdate()
    call("update_state", silent = true) {
        updateState = it as JSONObject
        renderUpdate()
        if (page == "关于" && updateState.str("state") == "downloading") {
            handler.removeCallbacks(pollUpdate)
            handler.postDelayed(pollUpdate, 1000)
        }
    }
    val repository = "https://github.com/Twiink/TUST-CampusNetwork-Login"
    for ((name, detail, action, link) in listOf(
        listOf("开源仓库", "GitHub · TUST-CampusNetwork-Login", "访问仓库", repository),
        listOf("问题反馈", "提交问题报告或功能建议", "前往反馈", "$repository/issues"),
    )) {
        val row = project.box(false).apply {
            setPadding(0, dp(10), 0, dp(10))
            themed { background = appearance.topLine() }
        }
        val copy = row.box(params = LinearLayout.LayoutParams(0, -2, 1f))
        copy.text(name, 14f, 600)
        copy.secondary(detail)
        row.button(action, Tone.Plain) {
            try {
                startActivity(Intent(Intent.ACTION_VIEW, Uri.parse(link)))
            } catch (_: ActivityNotFoundException) {
                feedback.text = "无法打开链接"
            }
        }
    }

    val capabilities = listOf(
        "自动重连" to "断线后按优先级重连，失败后进入冷却期",
        "校园网认证" to "连接门户网络后自动登录",
        "心跳检测" to "定时检查网络连通性",
        "实时指标与日志" to "查看信号、速率与最近 7 天的运行记录",
    )
    for (pair in capabilities.chunked(2)) {
        val line = root.box(false, margins(bottom = 10)).apply { gravity = Gravity.TOP }
        for ((index, entry) in pair.withIndex()) {
            val card = line.box(params = LinearLayout.LayoutParams(0, -1, 1f).apply {
                if (index == 1) marginStart = dp(10)
            }).apply {
                setPadding(dp(12), dp(10), dp(12), dp(10))
                themed { background = appearance.rounded(10f, appearance.fieldFill, appearance.line) }
            }
            card.text(entry.first, 14f, 600)
            card.secondary(entry.second).layoutParams = margins(top = 4)
        }
    }
    val footer = root.box(false, margins(top = 8))
    footer.secondary("© 2026 NetMate").layoutParams = LinearLayout.LayoutParams(0, -2, 1f)
    footer.button("关闭界面", Tone.Plain) { finish() }
}

internal fun MainActivity.renderUpdate() {
    val box = updateCard ?: return
    box.removeAllViews()
    box.text("软件更新", 14f, 600)
    val state = updateState.str("state")
    val message = when {
        updateBusy -> "正在处理…"
        updateMessage.isNotBlank() -> updateMessage
        state == "downloading" -> "正在下载更新 ${updateState.optInt("progress")}%"
        state == "downloaded" -> "版本 ${updateState.str("version")} 已下载并通过校验"
        else -> updateState.str("error").ifBlank { updateState.str("message") }.ifBlank { "点击检查是否有新版本" }
    }
    box.secondary(message, 13f).apply {
        layoutParams = margins(top = 4, bottom = 6)
        accessibilityLiveRegion = View.ACCESSIBILITY_LIVE_REGION_POLITE
    }
    val actions = box.box(false, margins(bottom = 8))
    fun action(label: String, op: String, done: (JSONObject) -> Unit) {
        actions.button(label, Tone.Plain) {
            if (remote != null) {
                updateBusy = true
                updateMessage = ""
                renderUpdate()
                call(op, silent = true, failed = {
                    updateBusy = false
                    updateMessage = it
                    renderUpdate()
                }) {
                    updateBusy = false
                    done(it as JSONObject)
                    renderUpdate()
                }
            }
        }.enable(!updateBusy, Tone.Plain)
    }
    when (state) {
        "downloading" -> action("取消下载", "update_cancel") { updateState = it }
        "downloaded" -> {
            val allowed = updateState.optBoolean("installAllowed", true)
            action(if (allowed) "安装更新" else "授权安装更新", "update_install") {
                updateMessage = if (it.str("state") == "permission-required") "授权后请返回并点击安装更新"
                else "请在系统安装器中确认更新"
                handler.post(pollUpdate)
            }
            action("删除下载", "update_cancel") { updateState = it }
        }
        else -> {
            action("检查更新", "update_check") {
                release = it.takeIf { result -> result.has("version") }
                updateMessage = release?.let { result -> "发现新版本 ${result.str("version")}" } ?: "当前已是最新版本"
            }
            if (release != null || state == "failed") {
                action(if (state == "failed") "重试下载" else "下载更新", "update_download") {
                    updateState = it
                    handler.removeCallbacks(pollUpdate)
                    handler.postDelayed(pollUpdate, 1000)
                }
            }
        }
    }
}
