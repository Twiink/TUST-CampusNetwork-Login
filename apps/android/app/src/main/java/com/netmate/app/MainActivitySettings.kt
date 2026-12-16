package com.netmate.app
import android.Manifest
import android.app.AlertDialog
import android.content.Intent
import android.content.pm.PackageManager
import android.graphics.Typeface
import android.net.Uri
import android.os.PowerManager
import android.provider.Settings
import android.view.Gravity
import android.view.View
import android.view.WindowManager
import android.widget.*
import androidx.core.widget.doAfterTextChanged
import com.netmate.app.auth.WifiSecurity
import org.json.JSONArray
import org.json.JSONObject
import java.util.UUID

/** MainActivity 配置设置页：常规与通知设置、应用内更新、权限引导、附近扫描、账号与 WiFi 管理及编辑弹窗。 */
internal fun MainActivity.mutate(structural:Boolean=false,edit:(JSONObject)->Unit){pending.add(edit);if(structural)pendingRefresh=true;flush()}
internal fun MainActivity.flush(){
    if(saving||pending.isEmpty())return
    val next=JSONObject(config.toString());val edits=pending.toList();pending.clear()
    try{edits.forEach{it(next)}}catch(e:Exception){feedback.text=e.message;return}
    saving=true;inFlight=next
    call("save_config",next,failed={saving=false;inFlight=null;pendingRefresh=false;call("config",silent=true){config=it as JSONObject;if(page=="设置")rerender()}}){
        config=it as JSONObject;saving=false;inFlight=null;feedback.text="已保存并应用"
        if(pending.isNotEmpty())flush() else if(pendingRefresh){pendingRefresh=false;if(page=="设置")rerender()}
    }
}
/**
 * Leaving the screen drops replies, so a chained save cannot follow a running one. Queued
 * edits are applied to the revision the running save will produce and sent in one request.
 */
internal fun MainActivity.flushOnLeave(){
    if(pending.isEmpty()||config.length()==0)return
    val base=inFlight.takeIf{saving}
    val next=JSONObject((base ?: config).toString());val edits=pending.toList();pending.clear()
    if(runCatching{edits.forEach{it(next)}}.isFailure)return
    // The running save, if it succeeds, advances the revision by one.
    if(base!=null)next.put("revision",next.optLong("revision")+1)
    call("save_config",next,silent=true)
}
internal fun MainActivity.debounce(key:String,action:()->Unit){debounces[key]?.let{handler.removeCallbacks(it)};val task=Runnable{debounces.remove(key);action()};debounces[key]=task;handler.postDelayed(task,600)}
// MARK: 设置页

private const val DEFAULT_PORTAL_URL = "http://10.10.102.50:801"

internal fun MainActivity.settings() {
    val root = column()
    if (config.length() == 0) {
        root.secondary("加载中…")
        return
    }
    if (config.optBoolean("authPaused")) {
        pauseBanner(root) {
            call("login") {
                feedback.text = "已恢复自动认证"
                config.put("authPaused", false)
                rerender()
            }
        }
    }
    setupGuide(root)
    accounts(root)
    wifis(root)
    generalSettings(root)
    notificationSettings(root)
    permissions(root)
}

internal fun MainActivity.panel(parent: LinearLayout, title: String? = null): LinearLayout {
    val card = parent.box(params = margins(bottom = 14)).apply {
        setPadding(dp(12), dp(10), dp(12), dp(10))
        themed { background = appearance.rounded(12f, appearance.fieldFill, appearance.line) }
    }
    title?.let { card.text(it, 16f, 700).apply { layoutParams = margins(bottom = 6) } }
    return card
}

private fun MainActivity.setupGuide(root: LinearLayout) {
    val hasAccount = items("accounts").isNotEmpty()
    val hasWifi = items("wifiRules").isNotEmpty()
    if (hasAccount && hasWifi) return

    val guide = panel(root, "首次配置")
    for ((done, label, action) in listOf(
        Triple(hasAccount, "添加校园网账号", { accountEditor() }),
        Triple(hasWifi, "添加需要守护的 WiFi", { wifiEditor(network = status.optJSONObject("network")) }),
    )) {
        if (done) continue
        val line = guide.box(false)
        line.secondary(label, 13f).layoutParams = LinearLayout.LayoutParams(0, -2, 1f)
        line.button("添加", Tone.Plain, LinearLayout.LayoutParams(-2, -2), action)
            .contentDescription = label
    }
}

private fun MainActivity.generalSettings(root: LinearLayout) {
    val general = panel(root, "通用设置")
    val timing = panel(root, "检测与重连参数")
    val heartbeat = timing.box()
    heartbeat.visibility = if (config.optBoolean("heartbeatEnabled", true)) View.VISIBLE else View.GONE

    general.switchRow("开机自动启动", null, config.optBoolean("autoLaunch")) { on ->
        mutate { it.put("autoLaunch", on) }
    }
    general.switchRow("启用心跳检测", "按间隔探测网络连通性", config.optBoolean("heartbeatEnabled", true)) { on ->
        heartbeat.visibility = if (on) View.VISIBLE else View.GONE
        mutate { it.put("heartbeatEnabled", on) }
    }
    general.switchRow("断线自动重连", "认证失效时自动重登，WiFi 断开时按优先级重连", config.optBoolean("enabled", true)) { on ->
        mutate { it.put("enabled", on) }
    }
    general.switchRow("启动时自动连接", "未连接 WiFi 时按优先级选择网络", config.optBoolean("startupAutoConnect")) { on ->
        mutate { it.put("startupAutoConnect", on) }
    }
    general.switchRow("保持当前连接", "启动时保留已连接的其他 WiFi", config.optBoolean("keepCurrentConnection", true)) { on ->
        mutate { it.put("keepCurrentConnection", on) }
    }
    general.switchRow("自动检查更新", null, config.optBoolean("autoUpdate", true)) { on ->
        mutate { it.put("autoUpdate", on) }
    }

    numberSetting(heartbeat, "heartbeatIntervalSeconds", "心跳检测间隔", "15–300 秒", "秒", 15..300, 30, "心跳间隔（秒）")
    numberSetting(heartbeat, "failureThreshold", "连续失败阈值", "达到阈值后重新认证", "次", 1..10, 3)
    numberSetting(timing, "wifiRetries", "单网络尝试次数", "单个 WiFi 最多尝试 1–10 次", "次", 1..10, 3)
    numberSetting(timing, "wifiCooldownMinutes", "重连冷却时长", "0 分钟表示不冷却", "分钟", 0..1440, 5)
}

private fun MainActivity.numberSetting(
    parent: LinearLayout, key: String, title: String, detail: String, unit: String,
    range: IntRange, default: Int, accessibleName: String = title,
) {
    var saved = config.optInt(key, default)
    val row = parent.box(false).apply {
        setPadding(0, dp(8), 0, dp(8))
        themed { background = appearance.bottomLine() }
    }
    val copy = row.box(params = LinearLayout.LayoutParams(0, -2, 1f).apply { marginEnd = dp(10) })
    copy.text(title, 14f, 500)
    copy.secondary(detail, 12f)
    val field = row.input(null, saved.toString(), "${range.first}–${range.last}", numeric = true,
        description = accessibleName, params = LinearLayout.LayoutParams(dp(68), -2)).apply {
        typeface = Typeface.MONOSPACE
        gravity = Gravity.CENTER
    }
    row.secondary(unit, 12f).layoutParams = margins(start = 6, width = -2)
    field.doAfterTextChanged { value ->
        val number = value?.toString()?.toIntOrNull()
        if (number != null && number in range) {
            debounce(key) {
                saved = number
                mutate { it.put(key, number) }
            }
        } else {
            debounces.remove(key)?.let { handler.removeCallbacks(it) }
        }
    }
    field.setOnFocusChangeListener { _, focused ->
        val value = field.text.toString().toIntOrNull()
        if (!focused && (value == null || value !in range)) field.setText(saved.toString())
    }
}

private fun MainActivity.notificationSettings(root: LinearLayout) {
    val box = panel(root, "通知设置")
    val current = config.optJSONObject("notifications") ?: JSONObject()
    val labels = listOf("wifiDisconnected" to "WiFi 断开", "reconnectSuccess" to "自动重连成功",
        "reconnectFailed" to "自动重连全部失败", "authRecovered" to "认证恢复成功")
    for ((key, label) in labels) {
        box.switchRow(label, null, current.optBoolean(key, true)) { on ->
            mutate { next ->
                val notices = next.optJSONObject("notifications") ?: JSONObject()
                next.put("notifications", notices.put(key, on))
            }
        }
    }
}

internal fun MainActivity.granted(permission:String)=checkSelfPermission(permission)==PackageManager.PERMISSION_GRANTED
/** PermissionsCard.tsx: each permission with its state and an action when it is not granted. */
internal fun MainActivity.permissions(root:LinearLayout):View{
    val power=getSystemService(PowerManager::class.java)
    val list=listOf(
        Triple("位置权限","读取当前 WiFi 名称，判断是否需要校园网认证",granted(Manifest.permission.ACCESS_FINE_LOCATION)) to {requestPermissions(arrayOf(Manifest.permission.ACCESS_FINE_LOCATION,Manifest.permission.ACCESS_COARSE_LOCATION),17)},
        Triple("附近 WiFi 设备","Android 13 及以上需要此权限才能管理 WiFi 连接",granted(Manifest.permission.NEARBY_WIFI_DEVICES)) to {requestPermissions(arrayOf(Manifest.permission.NEARBY_WIFI_DEVICES),18)},
        Triple("通知权限","显示后台自动认证状态和结果",granted(Manifest.permission.POST_NOTIFICATIONS)) to {requestPermissions(arrayOf(Manifest.permission.POST_NOTIFICATIONS),19)},
        Triple("允许后台运行","不受电池优化限制，避免后台自动认证被系统停止",power.isIgnoringBatteryOptimizations(packageName)) to {startActivity(Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS,Uri.parse("package:$packageName")))},
        Triple("后台位置权限（可选）","应用在后台时也能读取 WiFi 名称，使 WiFi 规则在后台生效",granted(Manifest.permission.ACCESS_BACKGROUND_LOCATION)) to {startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS,Uri.parse("package:$packageName")))},
    )
    val box=section(root,"权限状态")
    list.forEachIndexed{i,(item,request)->
        val (title,description,ok)=item
        val row=box.box(false).apply{setPadding(0,dp(10),0,dp(10));themed{background=appearance.bottomLine()}}
        val texts=row.box(params=LinearLayout.LayoutParams(0,-2,1f).apply{marginEnd=dp(12)})
        texts.text(title,14f,500);texts.secondary(description,12.5f).apply{layoutParams=margins(top=2)}
        texts.text(if(ok)"已开启" else "未开启",12f,600){if(ok)appearance.success else appearance.warning}.apply{layoutParams=margins(top=4)}
        if(!ok)row.button(if(i>=3)"去设置" else "开启",Tone.Tinted,LinearLayout.LayoutParams(-2,-2)){request()}.apply{contentDescription="${text}$title"}
    }
    box.button("重新运行权限引导",Tone.Link,LinearLayout.LayoutParams(-2,-2).apply{topMargin=dp(8)}){
        val missing=listOf(Manifest.permission.ACCESS_FINE_LOCATION,Manifest.permission.ACCESS_COARSE_LOCATION,Manifest.permission.NEARBY_WIFI_DEVICES,Manifest.permission.POST_NOTIFICATIONS).filterNot(::granted)
        if(missing.isNotEmpty())requestPermissions(missing.toTypedArray(),17) else if(!power.isIgnoringBatteryOptimizations(packageName))startActivity(Intent(Settings.ACTION_REQUEST_IGNORE_BATTERY_OPTIMIZATIONS,Uri.parse("package:$packageName"))) else startActivity(Intent(Settings.ACTION_APPLICATION_DETAILS_SETTINGS,Uri.parse("package:$packageName")))
    }.apply{setPadding(0,dp(12),dp(12),dp(12))}
    return box
}
/** Keep roaming access points together, with the strongest representative first. */
internal fun groupScannedNetworks(networks: List<JSONObject>): Collection<List<JSONObject>> =
    networks.filter { it.optString("ssid").isNotBlank() }
        .sortedByDescending { it.optInt("rssi", Int.MIN_VALUE) }
        .groupBy { it.optString("ssid") to WifiSecurity.normalize(it.optString("security")) }.values

internal fun MainActivity.renderWifiQuickAdd() {
    val box = wifiQuickAdd ?: return
    val network = status.optJSONObject("network") ?: JSONObject()
    val ssid = network.str("ssid")
    val identity = listOf(ssid, network.str("security"), network.str("bssid"), config.optLong("revision"))
    if (box.tag == identity) return
    box.tag = identity
    box.removeAllViews()
    box.visibility = if (ssid.isNotBlank() && currentRule(network) == null) View.VISIBLE else View.GONE
    if (box.visibility != View.VISIBLE) return

    val copy = box.box(params = LinearLayout.LayoutParams(0, -2, 1f))
    copy.text("当前已连接「$ssid」", 14f, 600)
    copy.secondary("尚未加入守护列表")
    box.button("一键添加此 WiFi", Tone.Plain) { wifiEditor(network = network) }
}

internal fun MainActivity.renderNearby() {
    val box = nearbyCard ?: return
    box.removeAllViews()
    scanButton?.apply {
        text = if (scanning) "扫描中…" else "扫描附近 WiFi"
        enable(!scanning, Tone.Plain)
    }
    if (scanError.isNotBlank()) {
        box.text(scanError, 13f) { appearance.danger }
            .accessibilityLiveRegion = View.ACCESSIBILITY_LIVE_REGION_ASSERTIVE
    }
    val found = nearby ?: return
    val groups = groupScannedNetworks(found)
    val header = box.box(false)
    val title = if (groups.isEmpty()) "未发现附近 WiFi" else "附近 WiFi（共 ${groups.size} 个）"
    header.text(title, 13f, 600).layoutParams = LinearLayout.LayoutParams(0, -2, 1f)
    header.button("收起", Tone.Muted) { nearby = null; scanError = ""; renderNearby() }

    if (groups.isEmpty()) box.secondary("请确认 WiFi 和定位已开启，或手动添加。")
    for (group in groups) {
        val network = group.first()
        val ssid = network.str("ssid")
        val saved = group.firstNotNullOfOrNull { currentRule(it) }
        val details = buildList {
            if (!network.isNull("rssi")) add("信号 ${((network.optInt("rssi") + 100) * 100 / 60).coerceIn(0, 100)}%")
            network.str("security").takeIf(String::isNotBlank)?.let(::add)
            if (group.size > 1) add("${group.size} 个接入点")
            if (saved != null) add("已添加")
        }
        val row = box.box(false).apply {
            setPadding(0, dp(6), 0, dp(6))
            themed { background = appearance.bottomLine() }
        }
        val copy = row.box(params = LinearLayout.LayoutParams(0, -2, 1f))
        copy.text(ssid, 14f, 600)
        if (details.isNotEmpty()) copy.secondary(details.joinToString(" · "))
        row.button(if (saved != null) "编辑" else "添加", Tone.Plain) {
            if (saved != null) wifiEditor(saved) else wifiEditor(network = network)
        }.apply { contentDescription = "${text}网络 $ssid" }
    }
}
internal val ispValues=listOf("campus","cmcc","cucc","ctcc")
internal val ispLabels=listOf("校园网","中国移动","中国联通","中国电信")
internal fun MainActivity.ispLabel(value:String)=ispLabels.getOrElse(ispValues.indexOf(value)){value.ifBlank{"校园网"}}
private fun passwordEdit(value: String, clear: Boolean): JSONObject = when {
    clear -> JSONObject().put("action", "clear")
    value.isEmpty() -> JSONObject().put("action", "keep")
    else -> JSONObject().put("action", "replace").put("value", value)
}
private fun MainActivity.accounts(root: LinearLayout) {
    val box = panel(root).apply { contentDescription = "账号配置" }
    val head = box.box(false)
    head.text("校园网账号", 16f, 700).layoutParams = LinearLayout.LayoutParams(0, -2, 1f)
    head.button("添加账号", Tone.Plain) { accountEditor() }
    val list = box.box()
    val accounts = items("accounts")
    if (accounts.isEmpty()) list.sectionNote("添加学号和密码后，连接校园网时可自动认证。")
    for(account in accounts){
        val id=account.str("id");val current=config.str("currentAccountId")==id
        val row=list.box(false).apply{setPadding(0,dp(12),0,dp(12));themed{background=appearance.bottomLine()}}
        row.addView(View(this).apply{importantForAccessibility=View.IMPORTANT_FOR_ACCESSIBILITY_NO;themed{background=appearance.miniCard(current)}},LinearLayout.LayoutParams(dp(20),dp(20)).apply{marginEnd=dp(10)})
        val texts=row.box(params=LinearLayout.LayoutParams(0,-2,1f).apply{marginEnd=dp(8)})
        texts.text(account.str("username"),14f,600).apply{typeface=Typeface.create(Typeface.MONOSPACE,600,false);letterSpacing=.06f;maxLines=1;ellipsize=android.text.TextUtils.TruncateAt.END}
        texts.secondary(listOf(ispLabel(account.str("isp")),account.str("serverUrl")).filter{it.isNotBlank()}.joinToString(" · "),12f).apply{layoutParams=margins(top=2);maxLines=1;ellipsize=android.text.TextUtils.TruncateAt.END}
        val actions=row.box(false,LinearLayout.LayoutParams(-2,-2))
        if(current)actions.text("默认账号",12.5f,600){appearance.success}.apply{contentDescription="使用账号 ${account.str("username")}";layoutParams=LinearLayout.LayoutParams(-2,-2).apply{marginEnd=dp(4)}}
        else actions.button("设为默认",Tone.Plain,LinearLayout.LayoutParams(-2,dp(32))){mutate(structural = true) { it.put("currentAccountId", id) }}.apply{setPadding(dp(10),0,dp(10),0);contentDescription="使用账号 ${account.str("username")}"}
        actions.button("编辑",Tone.Plain,LinearLayout.LayoutParams(-2,dp(32)).apply{marginStart=dp(6)}){accountEditor(account)}.apply{setPadding(dp(10),0,dp(10),0);contentDescription="编辑账号 ${account.str("username")}"}
        actions.button("删除",Tone.Delete,LinearLayout.LayoutParams(-2,dp(32)).apply{marginStart=dp(6)}){confirmRemoveAccount(account)}.apply{setPadding(dp(10),0,dp(10),0);contentDescription="删除账号 ${account.str("username")}"}
    }
}

internal fun MainActivity.items(field:String,source:JSONObject)=(source.optJSONArray(field) ?: JSONArray()).let{a->(0 until a.length()).map{a.getJSONObject(it)}}
internal fun MainActivity.confirmRemoveAccount(account:JSONObject){
    AlertDialog.Builder(this).setTitle("删除账号").setMessage("确定删除账号 ${account.str("username")}？").setPositiveButton("删除"){_,_->
        val id=account.str("id")
        mutate(structural=true){next->
            next.put("accounts",JSONArray(items("accounts",next).filter{it.str("id")!=id}))
            if(next.str("currentAccountId")==id)next.put("currentAccountId",JSONObject.NULL)
            next.put("wifiRules",JSONArray(items("wifiRules",next).map{w->w.put("linkedAccountIds",JSONArray(w.optJSONArray("linkedAccountIds").strings().filter{it!=id}))}))
        }
    }.setNegativeButton("取消",null).show().also(::track)
}
internal fun MainActivity.systemOnly(security:String)=WifiSecurity.systemSettingsOnly(security)
private fun MainActivity.wifis(root: LinearLayout) {
    val box = panel(root, "WiFi 网络")
    val head = box.box(false, margins(bottom = 8)).apply { gravity = Gravity.END }
    scanButton = head.button("扫描附近 WiFi", Tone.Plain) {
        if (!scanning && remote != null) {
            scanning = true
            scanError = ""
            renderNearby()
            call("scan", silent = true, failed = {
                scanning = false
                scanError = it
                renderNearby()
            }) { result ->
                scanning = false
                val array = result as JSONArray
                nearby = (0 until array.length()).map(array::getJSONObject)
                renderNearby()
            }
        }
    }
    head.button("添加 WiFi", Tone.Plain) { wifiEditor() }
    wifiQuickAdd = box.box(false, margins(bottom = 8))
    renderWifiQuickAdd()
    nearbyCard = box.box()
    renderNearby()

    val list = box.box()
    val rules = items("wifiRules").sortedBy { it.optInt("priority", 10) }
    if (rules.isEmpty()) list.sectionNote("暂无已配置的 WiFi 网络")
    val accounts = items("accounts")
    for(wifi in rules){
        val id=wifi.str("id");val ssid=wifi.str("ssid");val priority=wifi.optInt("priority",10);val auth=wifi.optBoolean("requiresAuth");val system=systemOnly(wifi.str("security"))
        val row=list.box(false).apply{setPadding(0,dp(11),0,dp(11));themed{background=appearance.bottomLine()}}
        val texts=row.box(params=LinearLayout.LayoutParams(0,-2,1f).apply{marginEnd=dp(8)})
        texts.text(ssid,14f,600).apply{maxLines=1;ellipsize=android.text.TextUtils.TruncateAt.END}
        texts.secondary(listOf("优先级 $priority",wifi.str("security")).filter{it.isNotBlank()}.joinToString(" · "),12f).apply{layoutParams=margins(top=2);maxLines=1;ellipsize=android.text.TextUtils.TruncateAt.END}
        val badges=texts.box(false,margins(top=5))
        badge(badges,if(auth)"需要认证" else "免认证",auth).apply{(layoutParams as LinearLayout.LayoutParams).marginStart=0}
        if(system)texts.secondary("此安全类型通过系统 WiFi 设置连接，自动连接不可用",12f).apply{layoutParams=margins(top=4)}
        if(auth){
            val linked=wifi.optJSONArray("linkedAccountIds").strings().mapNotNull{lid->accounts.firstOrNull{it.str("id")==lid}}
            if(linked.isEmpty())texts.text("关联账号: 未关联 (可能已删除)",12f){appearance.danger}.apply{layoutParams=margins(top=4)}
            else texts.secondary("关联账号: ${linked.joinToString(" / "){"${it.str("username")} (${ispLabel(it.str("isp"))})"}}",12f).apply{layoutParams=margins(top=4)}
        }
        val actions=row.box(params=LinearLayout.LayoutParams(-2,-2)).apply{gravity=Gravity.CENTER_HORIZONTAL}
        val top=actions.box(false,LinearLayout.LayoutParams(-2,-2))
        top.button("编辑",Tone.Plain,LinearLayout.LayoutParams(-2,dp(32))){wifiEditor(wifi)}.apply{setPadding(dp(10),0,dp(10),0);contentDescription="编辑 WiFi $ssid"}
        top.button("连接",Tone.Plain,LinearLayout.LayoutParams(-2,dp(32)).apply{marginStart=dp(6)}){call("connect",JSONObject().put("id",id)){feedback.text="正在连接 $ssid"}}.apply{setPadding(dp(10),0,dp(10),0);contentDescription="连接 WiFi $ssid"}
        val bottom=actions.box(false,LinearLayout.LayoutParams(-2,-2).apply{topMargin=dp(4)})
        bottom.addView(Switch(this).apply {
            text = "自动重连"
            textSize = 12f
            switchPadding = dp(6)
            contentDescription = "$ssid 断开后自动重连"
            isEnabled = !system
            isChecked = wifi.optBoolean("autoConnect") && !system
            tint()
            themed { setTextColor(appearance.secondary) }
            setOnCheckedChangeListener { _, on ->
                mutate { next ->
                    val rules = items("wifiRules", next)
                    next.put("wifiRules", JSONArray(rules.map { if (it.str("id") == id) it.put("autoConnect", on) else it }))
                }
            }
        }, LinearLayout.LayoutParams(-2,-2))
        bottom.button("删除",Tone.Delete,LinearLayout.LayoutParams(-2,dp(32)).apply{marginStart=dp(6)}){
            AlertDialog.Builder(this).setTitle("删除 WiFi").setMessage("确定删除 WiFi $ssid？").setPositiveButton("删除"){_,_->mutate(structural=true){next->next.put("wifiRules",JSONArray(items("wifiRules",next).filter{it.str("id")!=id}))}}.setNegativeButton("取消",null).show().also(::track)
        }.apply{setPadding(dp(10),0,dp(10),0);contentDescription="删除 WiFi $ssid"}
    }
}

internal fun MainActivity.editDialog(
    title: String, box: LinearLayout, saveLabel: String = "保存", onSave: () -> Unit,
) {
    box.setPadding(dp(24), dp(8), dp(24), dp(8))
    val error = box.text("", 13f) { appearance.danger }.apply {
        visibility = View.GONE
        accessibilityLiveRegion = View.ACCESSIBILITY_LIVE_REGION_ASSERTIVE
    }
    val scroll = ScrollView(this).apply {
        isVerticalScrollBarEnabled = false
        addView(box)
    }
    val dialog = AlertDialog.Builder(this).setTitle(title).setView(scroll)
        .setPositiveButton(saveLabel, null).setNegativeButton("取消", null).create()
    dialog.setOnShowListener {
        dialog.window?.setSoftInputMode(WindowManager.LayoutParams.SOFT_INPUT_STATE_ALWAYS_HIDDEN)
        dialog.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener {
            try {
                onSave()
                dialog.dismiss()
            } catch (e: IllegalArgumentException) {
                error.text = e.message
                error.visibility = View.VISIBLE
                scroll.post { scroll.fullScroll(View.FOCUS_DOWN) }
            }
        }
    }
    dialog.show()
    track(dialog)
}

internal fun MainActivity.dialogBox() = LinearLayout(this).apply { orientation = LinearLayout.VERTICAL }

private fun MainActivity.advancedOptions(parent: LinearLayout, expanded: Boolean = false): LinearLayout {
    val fields = dialogBox().apply { visibility = if (expanded) View.VISIBLE else View.GONE }
    parent.button("高级选项", Tone.Plain, margins(bottom = 12)) {
        fields.visibility = if (fields.visibility == View.VISIBLE) View.GONE else View.VISIBLE
    }
    parent.addView(fields, margins())
    return fields
}

private fun MainActivity.clearSavedSecret(parent: LinearLayout, title: String): CheckBox =
    CheckBox(this).apply {
        text = title
        themed { setTextColor(appearance.text) }
        parent.addView(this, margins(bottom = 12))
    }

internal fun MainActivity.accountEditor(previous: JSONObject? = null) {
    val box = dialogBox()
    val username = box.input("学号 / 用户名", previous?.str("username").orEmpty(), "请输入学号或校园网用户名")
    val secret = box.input("密码", "", if (previous?.optBoolean("hasPassword") == true) "留空保留原密码" else "请输入校园网密码", true)
    val isp = box.ispPicker(previous?.str("isp") ?: "campus")
    val advanced = advancedOptions(box)
    val name = previous?.let { advanced.input("显示名称", it.str("name")) }
    val server = advanced.input("登录服务器地址", previous?.str("serverUrl") ?: DEFAULT_PORTAL_URL)
    val clear = previous?.let { clearSavedSecret(advanced, "清空已保存密码") }

    val adding = previous == null
    editDialog(if (adding) "添加校园网账号" else "编辑校园网账号", box,
        if (adding) "保存并添加" else "保存") {
        val user = username.text.toString().trim()
        val id = previous?.str("id") ?: UUID.randomUUID().toString()
        require(user.isNotEmpty()) { "请输入学号或校园网用户名" }
        require(!adding || secret.text.isNotEmpty()) { "请输入密码" }
        require(items("accounts").none { it.str("id") != id && it.str("username") == user }) { "该用户名已存在" }
        val item = JSONObject().put("id", id).put("username", user)
            .put("name", name?.text?.toString()?.trim().orEmpty().ifBlank { user })
            .put("serverUrl", server.text.toString().trim().ifBlank { DEFAULT_PORTAL_URL })
            .put("isp", ispValues[isp.selectedItemPosition])
            .put("passwordEdit", passwordEdit(secret.text.toString(), clear?.isChecked == true))
        mutate(structural = true) { next ->
            val accounts = items("accounts", next)
            next.put("accounts", JSONArray(if (adding) accounts + item else accounts.map {
                if (it.str("id") == id) item else it
            }))
            if (adding && next.str("currentAccountId").isBlank()) next.put("currentAccountId", id)
        }
    }
}

internal fun MainActivity.wifiEditor(previous: JSONObject? = null, network: JSONObject? = null) {
    val adding = previous == null
    val box = dialogBox()
    val ssid = box.input("WiFi 名称 (SSID)", (previous ?: network)?.str("ssid").orEmpty(), "例如：TUST")
    val initialAuth = previous?.optBoolean("requiresAuth") ?: true
    val accountBox = dialogBox().apply { visibility = if (initialAuth) View.VISIBLE else View.GONE }
    val auth = box.switchRow("需要校园网认证", "家庭 WiFi 或手机热点可关闭", initialAuth) { on ->
        accountBox.visibility = if (on) View.VISIBLE else View.GONE
    }
    box.addView(accountBox, margins(top = 8, bottom = 8))
    val accounts = items("accounts")
    val linked = previous?.optJSONArray("linkedAccountIds").strings()
    val selected = if (adding && accounts.isNotEmpty()) {
        Dropdown(accounts.map { "${it.str("username")} · ${ispLabel(it.str("isp"))}" }, "关联认证账号").apply {
            accountBox.label("关联认证账号")
            setSelection(accounts.indexOfFirst { it.str("id") == config.str("currentAccountId") }.coerceAtLeast(0))
            accountBox.addView(this, margins(bottom = 6))
        }
    } else null
    if (accounts.isEmpty()) accountBox.secondary("还没有可用的校园网账号")
    val choices = if (adding || accounts.isEmpty()) emptyList() else {
        accountBox.secondary("关联账号（勾选参与认证的账号，右侧填尝试顺序）")
        accounts.map { account ->
            val id = account.str("id")
            val line = accountBox.box(false, margins(top = 4))
            val check = CheckBox(this).apply {
                text = "${account.str("username")} · ${ispLabel(account.str("isp"))}"
                isChecked = id in linked
                themed { setTextColor(appearance.text) }
            }
            line.addView(check, LinearLayout.LayoutParams(0, -2, 1f))
            val order = linked.indexOf(id).let { if (it < 0) 100 else it + 1 }
            val field = line.input(null, order.toString(), "顺序", numeric = true,
                description = "账号认证顺序 ${account.str("username")}", params = LinearLayout.LayoutParams(dp(64), -2))
            Triple(id, check, field)
        }
    }
    val auto = box.switchRow("断开后自动重连", null, previous?.optBoolean("autoConnect") ?: true) {}
    val initialSecurity = (previous ?: network)?.str("security").orEmpty()
    val encrypted = network != null && WifiSecurity.normalize(initialSecurity) !in setOf("", "open")
    val addOptions = if (adding) advancedOptions(box, encrypted) else null
    val priority = (addOptions ?: box).input("优先级（1–99，越小越优先）", (previous?.optInt("priority", 10) ?: 10).toString(),
        "1–99", numeric = true, description = "WiFi 优先级")
    val advanced = addOptions ?: advancedOptions(box)
    val security = advanced.input("安全类型（留空自动识别）", initialSecurity, "WPA2 / WPA3 / Open")
    val bssid = advanced.input("BSSID（可选，限定接入点）", previous?.str("bssid").orEmpty(), "aa:bb:cc:dd:ee:ff")
    val secret = advanced.input("WiFi 密码", "", if (adding) "开放网络可留空" else "留空保留原密码", true)
    val clear = previous?.let { clearSavedSecret(advanced, "清空已保存密码") }
    fun refreshAutoConnect(value: String) {
        auto.isEnabled = !systemOnly(value)
    }
    refreshAutoConnect(initialSecurity)
    security.doAfterTextChanged { refreshAutoConnect(it.toString()) }

    editDialog(if (adding) "添加 WiFi 网络" else "编辑 WiFi 网络", box, if (adding) "添加 WiFi" else "保存") {
        val name = ssid.text.toString().trim()
        val value = priority.text.toString().toIntOrNull()
        val authEnabled = auth.isChecked
        val id = previous?.str("id") ?: UUID.randomUUID().toString()
        val typed = security.text.toString().trim()
        val ap = bssid.text.toString().trim()
        val pass = secret.text.toString()
        val resolved = if (adding && pass.isNotEmpty() && WifiSecurity.normalize(typed) in setOf("", "open")) "WPA2" else typed
        val chosen = if (adding) listOfNotNull(accounts.getOrNull(selected?.selectedItemPosition ?: -1)?.str("id"))
        else choices.filter { it.second.isChecked }
            .sortedBy { it.third.text.toString().toIntOrNull()?.coerceIn(1, 100) ?: 100 }.map { it.first }

        require(name.isNotEmpty()) { "请输入 WiFi 名称" }
        require(name.toByteArray().size <= 32) { "WiFi 名称最多 32 字节" }
        require(value != null && value in 1..99) { "优先级需为 1–99" }
        require(!adding || !authEnabled || chosen.isNotEmpty()) { "需要校园网认证的 WiFi 请先添加账号" }
        require(!adding || items("wifiRules").none { rule ->
            rule.str("ssid") == name && ((typed.isEmpty() && ap.isEmpty()) ||
                (WifiSecurity.normalize(rule.str("security")) == WifiSecurity.normalize(resolved) &&
                    rule.str("bssid").equals(ap, ignoreCase = true)))
        }) { "该 WiFi 已在守护列表中" }
        val item = JSONObject().put("id", id).put("ssid", name).put("priority", value)
            .put("security", resolved.ifBlank { null }).put("bssid", ap.ifBlank { null })
            .put("autoConnect", auto.isEnabled && auto.isChecked).put("requiresAuth", authEnabled)
            .put("linkedAccountIds", JSONArray(if (authEnabled) chosen else emptyList<String>()))
            .put("passwordEdit", passwordEdit(pass, clear?.isChecked == true))
        mutate(structural = true) { next ->
            val rules = items("wifiRules", next)
            next.put("wifiRules", JSONArray(if (adding) rules + item else rules.map {
                if (it.str("id") == id) item else it
            }))
        }
    }
}
