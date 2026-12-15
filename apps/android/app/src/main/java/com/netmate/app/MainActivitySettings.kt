package com.netmate.app
import android.Manifest
import android.app.*
import android.os.*
import android.content.*
import android.content.pm.PackageManager
import android.net.Uri
import android.provider.Settings
import android.view.*
import android.view.inputmethod.EditorInfo
import android.content.res.Configuration
import android.content.res.ColorStateList
import android.graphics.Color
import android.graphics.Typeface
import android.text.InputType
import android.widget.*
import androidx.recyclerview.widget.LinearLayoutManager
import androidx.recyclerview.widget.RecyclerView
import androidx.core.content.FileProvider
import androidx.core.widget.doAfterTextChanged
import com.netmate.app.auth.AutoAuthWifiRule
import com.netmate.app.auth.WifiFacts
import com.netmate.app.auth.WifiSecurity
import com.netmate.app.ipc.*
import com.netmate.app.service.BackgroundService
import org.json.*
import java.io.File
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
    if(pending.isEmpty()||!config.has("revision"))return
    val base=inFlight.takeIf{saving}
    val next=JSONObject((base ?: config).toString());val edits=pending.toList();pending.clear()
    if(runCatching{edits.forEach{it(next)}}.isFailure)return
    // The running save, if it succeeds, advances the revision by one.
    if(base!=null)next.put("revision",next.optLong("revision")+1)
    call("save_config",next,silent=true)
}
internal fun MainActivity.debounce(key:String,action:()->Unit){debounces[key]?.let{handler.removeCallbacks(it)};val task=Runnable{debounces.remove(key);action()};debounces[key]=task;handler.postDelayed(task,600)}
// MARK: 设置页

internal fun MainActivity.settings(){
    val root=column()
    if(config.optBoolean("authPaused"))pauseBanner(root){call("login"){feedback.text="已恢复自动认证";config.put("authPaused",false);rerender()}}
    generalSettings(root);notificationSettings(root)
    updateCard=section(root,null);renderUpdate();call("update_state",silent=true){updateState=it as JSONObject;renderUpdate();if(updateState.str("state")=="downloading")handler.postDelayed(pollUpdate,1000)}
    permissions(root)
    nearbyCard=section(root,null);renderNearby()
    accounts(root);wifis(root)
}
internal fun MainActivity.generalSettings(root:LinearLayout){
    val box=section(root,"通用设置")
    fun flag(key:String,label:String,description:String?,default:Boolean,last:Boolean=false,changed:(Boolean)->Unit={})=box.switchRow(label,description,config.optBoolean(key,default),last){on->mutate{it.put(key,on)};changed(on)}
    flag("autoLaunch","开机自动启动",null,false)
    // SettingsScreen shows the heartbeat fields after the last switch row.
    val heartbeat=LinearLayout(this).apply{orientation=LinearLayout.VERTICAL}
    flag("heartbeatEnabled","启用心跳检测","自动检测网络连接状态",true){on->heartbeat.visibility=if(on)View.VISIBLE else View.GONE}
    flag("enabled","断线自动重连","校园网认证失效时自动登录；WiFi 断开时按优先级重连已开启自动连接的 WiFi",true)
    flag("startupAutoConnect","启动时自动连接","后台服务启动时若未连接 WiFi，按优先级连接已配置的 WiFi",false)
    flag("keepCurrentConnection","保持当前连接","启动时已连接其他 WiFi 则不切换；关闭后会建议切换到最高优先级的已配置 WiFi",true)
    flag("autoUpdate","自动检查更新","启动时检查 GitHub 新版本（12 小时内只检查一次）",true,last=true)
    box.addView(heartbeat,LinearLayout.LayoutParams(-1,-2));heartbeat.visibility=if(config.optBoolean("heartbeatEnabled",true))View.VISIBLE else View.GONE
    fun number(parent:LinearLayout,key:String,label:String,unit:String,shortUnit:String,range:IntRange,default:Int,description:String){
        val current=config.optInt(key,default)
        // .set row: label and current value on the left, a short monospace field and its unit on the right.
        val row=parent.box(false).apply{setPadding(0,dp(10),0,dp(10));minimumHeight=dp(52);themed{background=appearance.bottomLine()}}
        val header=row.box(params=LinearLayout.LayoutParams(0,-2,1f).apply{marginEnd=dp(12)})
        header.text(label,14f,500);val value=header.secondary("当前值: $current $unit",12.5f).apply{layoutParams=margins(top=2)}
        val field=row.input(null,current.toString(),"${range.first}-${range.last}",numeric=true,description=description,params=LinearLayout.LayoutParams(dp(84),-2)).apply{typeface=Typeface.MONOSPACE;fontFeatureSettings="tnum";gravity=Gravity.END or Gravity.CENTER_VERTICAL}
        row.text(shortUnit,13f,500){appearance.secondary}.apply{layoutParams=LinearLayout.LayoutParams(-2,-2).apply{marginStart=dp(8)}}
        field.doAfterTextChanged{text->val number=text?.toString()?.toIntOrNull();if(number!=null&&number in range){value.text="当前值: $number $unit";debounce(key){mutate{it.put(key,number)}}}else debounces.remove(key)?.let{handler.removeCallbacks(it)}}
    }
    number(heartbeat,"heartbeatIntervalSeconds","心跳检测间隔","秒","秒",15..300,30,"心跳间隔（秒）")
    number(heartbeat,"failureThreshold","连续失败阈值","次","次",1..10,3,"连续失败阈值")
    number(box,"wifiRetries","每个 WiFi 最多尝试次数（含首次）","次","次",1..10,3,"WiFi 重试次数")
    number(box,"wifiCooldownMinutes","冷却期时长","分钟","分",0..1440,5,"冷却期时长（分钟）")
}
internal fun MainActivity.notificationSettings(root:LinearLayout){
    val box=section(root,"通知设置")
    val labels=listOf("wifiDisconnected" to "WiFi 断开","reconnectSuccess" to "自动重连成功","reconnectFailed" to "自动重连全部失败","authRecovered" to "认证恢复成功")
    val current=config.optJSONObject("notifications") ?: JSONObject()
    labels.forEachIndexed{i,(key,label)->box.switchRow(label,null,current.optBoolean(key,true),i==labels.lastIndex){on->mutate{next->next.put("notifications",JSONObject((next.optJSONObject("notifications") ?: JSONObject()).toString()).put(key,on))}}}
}
/** UpdateCard.tsx: current version, status message and the action for the current download state. */
internal fun MainActivity.renderUpdate(){
    val box=updateCard ?: return;box.removeAllViews()
    sectionHead(box,"应用更新");box.secondary("当前版本 ${BuildConfig.VERSION_NAME}",13f).apply{layoutParams=margins(top=10)}
    val state=updateState.str("state")
    val message=if(updateBusy)"正在处理…" else updateMessage.ifBlank{updateState.str("error").ifBlank{updateState.str("message")}}
    if(message.isNotBlank())box.text(message,14f).apply{accessibilityLiveRegion=View.ACCESSIBILITY_LIVE_REGION_POLITE;layoutParams=margins(top=8)}
    fun action(label:String,op:String,done:(JSONObject)->Unit){
        box.button(label,Tone.Link,LinearLayout.LayoutParams(-2,-2)){
            updateBusy=true;updateMessage="";renderUpdate()
            call(op,silent=true,failed={updateBusy=false;updateMessage=it;renderUpdate()}){result->updateBusy=false;done(result as JSONObject);renderUpdate()}
        }.apply{contentDescription=label;setPadding(0,dp(12),dp(16),dp(12));enable(!updateBusy,Tone.Link)}
    }
    when(state){
        "downloading"->{box.text("下载进度 ${updateState.optInt("progress")}%",14f).apply{contentDescription="下载进度";layoutParams=margins(top=8)};action("取消下载","update_cancel"){updateState=it}}
        "downloaded"->{
            box.text("版本 ${updateState.str("version")} 已下载并通过校验",14f).apply{layoutParams=margins(top=8)}
            val allowed=updateState.optBoolean("installAllowed",true)
            if(!allowed)box.secondary("安装需要允许此应用安装更新。授权后返回此页继续安装。",13f)
            action(if(allowed)"安装更新" else "授权安装更新","update_install"){updateMessage=if(it.str("state")=="permission-required")"授权后请返回并点击安装更新" else "请在系统安装器中确认更新";handler.post(pollUpdate)}
            action("删除下载","update_cancel"){updateState=it}
        }
        else->{
            val row=box.box(false,margins(top=4))
            fun act(label:String,op:String,done:(JSONObject)->Unit){
                row.button(label,Tone.Link,LinearLayout.LayoutParams(-2,-2).apply{marginEnd=dp(8)}){
                    updateBusy=true;updateMessage="";renderUpdate()
                    call(op,silent=true,failed={updateBusy=false;updateMessage=it;renderUpdate()}){result->updateBusy=false;done(result as JSONObject);renderUpdate()}
                }.apply{contentDescription=label;setPadding(0,dp(12),dp(8),dp(12));enable(!updateBusy,Tone.Link)}
            }
            act("检查更新","update_check"){release=it.takeIf{r->r.has("version")};updateMessage=release?.let{r->"新版本 ${r.str("version")} 可用"} ?: "当前已是最新版本"}
            if(release!=null||state=="failed")act(if(state=="failed")"重试下载" else "下载更新","update_download"){updateState=it;handler.removeCallbacks(pollUpdate);handler.postDelayed(pollUpdate,1000)}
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
/** NearbyWifi.tsx: scan, then select a network for the add form or edit the saved rule. */
internal fun MainActivity.renderNearby(){
    val box=nearbyCard ?: return;box.removeAllViews()
    sectionHead(box,"附近 WiFi")
    box.button(if(scanning)"扫描中…" else "扫描附近 WiFi",Tone.Link,LinearLayout.LayoutParams(-2,-2)){
        scanning=true;scanError="";renderNearby()
        call("scan",silent=true,failed={scanning=false;scanError=it;renderNearby()}){result->scanning=false;val array=result as JSONArray;nearby=(0 until array.length()).map(array::getJSONObject);renderNearby()}
    }.apply{setPadding(0,dp(12),dp(12),dp(12));enable(!scanning,Tone.Link)}
    if(scanError.isNotBlank())box.text(scanError,14f){appearance.danger}.apply{accessibilityLiveRegion=View.ACCESSIBILITY_LIVE_REGION_ASSERTIVE}
    val found=nearby ?: return
    if(found.isEmpty())box.text("未发现网络，请开启 WiFi 和定位服务，或手动添加。",14f)
    found.forEachIndexed{i,network->
        val saved=items("wifiRules").map{it to WifiSecurity.match(rule(it),network.str("ssid"),network.str("security"),network.str("bssid"))}.filter{it.second>0}.maxByOrNull{it.second}?.first
        val signal=((network.optInt("rssi",-100)+100)*100/60).coerceIn(0,100)
        val row=box.box(false).apply{setPadding(0,dp(8),0,dp(8));themed{background=appearance.bottomLine()}}
        row.text("${network.str("ssid")} · $signal% · ${network.str("security")}${if(network.str("bssid").isNotBlank())" · ${network.str("bssid")}" else ""}${if(saved!=null)" · 已保存" else ""}",14f).apply{layoutParams=LinearLayout.LayoutParams(0,-2,1f)}
        row.button(if(saved!=null)"编辑" else "选择",Tone.Link,LinearLayout.LayoutParams(-2,-2)){
            if(saved!=null)wifiEditor(saved) else wifiForm?.let{form->form.ssid.setText(network.str("ssid"));form.security.setText(network.str("security"));form.bssid.setText(network.str("bssid"));scroller?.post{scroller?.smoothScrollTo(0,form.card.top)}}
        }.apply{contentDescription="${text}网络 ${network.str("ssid")}"}
    }
}
internal val ispValues=listOf("campus","cmcc","cucc","ctcc")
internal val ispLabels=listOf("校园网","中国移动","中国联通","中国电信")
internal fun MainActivity.ispLabel(value:String)=ispLabels.getOrElse(ispValues.indexOf(value)){value.ifBlank{"校园网"}}
internal fun MainActivity.passwordEdit(value:String,clear:Boolean)=JSONObject().put("action",if(clear)"clear" else if(value.isNotEmpty())"replace" else "keep").apply{if(value.isNotEmpty())put("value",value)}
internal fun MainActivity.accounts(root:LinearLayout):View{
    val box=section(root,"账号管理").apply{contentDescription="账号配置"}
    header(box).secondary("按顺序依次认证",12f).apply{layoutParams=LinearLayout.LayoutParams(-2,-2)}
    val list=box.box(params=margins(bottom=8))
    val accounts=items("accounts")
    if(accounts.isEmpty())list.sectionNote("暂无账号，请添加账号以使用登录功能")
    for(account in accounts){
        val id=account.str("id");val current=config.str("currentAccountId")==id
        val row=list.box(false).apply{setPadding(0,dp(12),0,dp(12));themed{background=appearance.bottomLine()}}
        row.addView(View(this).apply{importantForAccessibility=View.IMPORTANT_FOR_ACCESSIBILITY_NO;themed{background=appearance.miniCard(current)}},LinearLayout.LayoutParams(dp(20),dp(20)).apply{marginEnd=dp(10)})
        val texts=row.box(params=LinearLayout.LayoutParams(0,-2,1f).apply{marginEnd=dp(8)})
        texts.text(account.str("username"),14f,600).apply{typeface=Typeface.create(Typeface.MONOSPACE,600,false);letterSpacing=.06f;maxLines=1;ellipsize=android.text.TextUtils.TruncateAt.END}
        texts.secondary(listOf(ispLabel(account.str("isp")),account.str("serverUrl")).filter{it.isNotBlank()}.joinToString(" · "),12f).apply{layoutParams=margins(top=2);maxLines=1;ellipsize=android.text.TextUtils.TruncateAt.END}
        val actions=row.box(false,LinearLayout.LayoutParams(-2,-2))
        if(current)actions.text("使用中",12.5f,600){appearance.success}.apply{contentDescription="使用账号 ${account.str("username")}";layoutParams=LinearLayout.LayoutParams(-2,-2).apply{marginEnd=dp(4)}}
        else actions.button("使用",Tone.Plain,LinearLayout.LayoutParams(-2,dp(32))){mutate{it.put("currentAccountId",id)};config.put("currentAccountId",id);rerender()}.apply{setPadding(dp(10),0,dp(10),0);contentDescription="使用账号 ${account.str("username")}"}
        actions.button("编辑",Tone.Plain,LinearLayout.LayoutParams(-2,dp(32)).apply{marginStart=dp(6)}){accountEditor(account)}.apply{setPadding(dp(10),0,dp(10),0);contentDescription="编辑账号 ${account.str("username")}"}
        actions.button("删除",Tone.Delete,LinearLayout.LayoutParams(-2,dp(32)).apply{marginStart=dp(6)}){confirmRemoveAccount(account)}.apply{setPadding(dp(10),0,dp(10),0);contentDescription="删除账号 ${account.str("username")}"}
    }
    box.subHeader("添加新账号")
    val username=box.input("用户名",hint="请输入学号/用户名")
    val password=box.input("密码",hint="请输入密码",password=true)
    val isp=box.ispPicker("campus")
    val server=box.input("服务器地址","http://10.10.102.50:801","http://...")
    box.button("保存并添加账号"){
        if(username.text.isBlank()){feedback.text="请输入账号";return@button}
        val item=JSONObject().put("id",UUID.randomUUID().toString()).put("name",username.text.toString().trim()).put("username",username.text.toString().trim()).put("serverUrl",server.text.toString().trim()).put("isp",ispValues[isp.selectedItemPosition]).put("passwordEdit",passwordEdit(password.text.toString(),false))
        mutate(structural=true){next->next.put("accounts",JSONArray(items("accounts",next)+item));if(next.str("currentAccountId").isBlank())next.put("currentAccountId",item.str("id"))}
    }
    return box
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
/** WifiConfigCard.tsx: rules numbered by priority (gold rank), badge, 编辑 / 连接 / auto-connect switch / 删除, then the add form. */
internal fun MainActivity.wifis(root:LinearLayout):View{
    val box=section(root,"WiFi 配置")
    box.sectionNote("配置需要自动连接的 WiFi 网络。启用心跳检测后，断线时会按优先级尝试切换网络。")
    val list=box.box(params=margins(bottom=8))
    val rules=items("wifiRules").sortedBy{it.optInt("priority",10)}
    if(rules.isEmpty())list.sectionNote("暂无 WiFi 配置")
    val accounts=items("accounts")
    for(wifi in rules){
        val id=wifi.str("id");val ssid=wifi.str("ssid");val priority=wifi.optInt("priority",10);val auth=wifi.optBoolean("requiresAuth");val system=systemOnly(wifi.str("security"))
        val row=list.box(false).apply{setPadding(0,dp(11),0,dp(11));themed{background=appearance.bottomLine()}}
        rank(row,priority){appearance.gold}
        val texts=row.box(params=LinearLayout.LayoutParams(0,-2,1f).apply{marginEnd=dp(8)})
        texts.text(ssid,14f,600).apply{maxLines=1;ellipsize=android.text.TextUtils.TruncateAt.END}
        texts.secondary(listOf("优先级 $priority",wifi.str("security")).filter{it.isNotBlank()}.joinToString(" · "),12f).apply{layoutParams=margins(top=2);maxLines=1;ellipsize=android.text.TextUtils.TruncateAt.END}
        val badges=texts.box(false,margins(top=5))
        badge(badges,if(auth)"需要认证" else "无需认证",auth).apply{(layoutParams as LinearLayout.LayoutParams).marginStart=0}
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
        bottom.addView(Switch(this).apply{contentDescription="自动连接 $ssid";isEnabled=!system;isChecked=wifi.optBoolean("autoConnect")&&!system;tint();setOnCheckedChangeListener{_,on->mutate{next->next.put("wifiRules",JSONArray(items("wifiRules",next).map{if(it.str("id")==id)it.put("autoConnect",on) else it}))}}},LinearLayout.LayoutParams(-2,-2))
        bottom.button("删除",Tone.Delete,LinearLayout.LayoutParams(-2,dp(32)).apply{marginStart=dp(6)}){
            AlertDialog.Builder(this).setTitle("删除 WiFi").setMessage("确定删除 WiFi $ssid？").setPositiveButton("删除"){_,_->mutate(structural=true){next->next.put("wifiRules",JSONArray(items("wifiRules",next).filter{it.str("id")!=id}))}}.setNegativeButton("取消",null).show().also(::track)
        }.apply{setPadding(dp(10),0,dp(10),0);contentDescription="删除 WiFi $ssid"}
    }
    val form=box.box()
    form.subHeader("添加 WiFi")
    val ssid=form.input("WiFi 名称 (SSID)",hint="请输入 WiFi 名称")
    val security=form.input("安全类型",hint="WPA2 / WPA3 / WPA2-WPA3 / Open")
    val bssid=form.input("BSSID（可选）",hint="aa:bb:cc:dd:ee:ff")
    val password=form.input("WiFi 密码",hint="请输入 WiFi 密码（可选）",password=true)
    wifiForm=WifiForm(box,ssid,security,bssid)
    val linked=mutableListOf<String>()
    val accountBox=dialogBox()
    val auth=form.switchRow("需要校园网认证",null,false,last=true){on->accountBox.visibility=if(on)View.VISIBLE else View.GONE}
    form.addView(accountBox,LinearLayout.LayoutParams(-1,-2));accountBox.visibility=View.GONE
    accountChooser(accountBox,linked)
    val priority=form.input("优先级","10","请输入优先级（1-99，数字越小优先级越高）",numeric=true,params=margins(top=12,bottom=20))
    form.button("添加 WiFi"){
        val value=priority.text.toString().toIntOrNull()
        if(ssid.text.isBlank()){feedback.text="请输入 WiFi 名称";return@button}
        if(value==null||value !in 1..99){feedback.text="优先级需为 1–99";return@button}
        val item=JSONObject().put("id",UUID.randomUUID().toString()).put("ssid",ssid.text.toString().trim()).put("priority",value).put("security",security.text.toString().trim().ifBlank{null}).put("bssid",bssid.text.toString().trim().ifBlank{null})
            .put("autoConnect",true).put("requiresAuth",auth.isChecked).put("linkedAccountIds",JSONArray(if(auth.isChecked)linked else emptyList<String>())).put("passwordEdit",passwordEdit(password.text.toString(),false))
        mutate(structural=true){next->next.put("wifiRules",JSONArray(items("wifiRules",next)+item))}
    }
    return box
}
/** Linked accounts in try order; the order follows the account list, as in the RN picker. */
internal fun MainActivity.accountChooser(parent:LinearLayout,linked:MutableList<String>){
    val accounts=items("accounts")
    parent.label("关联账号").apply{(layoutParams as LinearLayout.LayoutParams).topMargin=dp(12)}
    if(accounts.isEmpty()){parent.secondary("请先添加账号",13f);return}
    for(account in accounts){
        val id=account.str("id")
        parent.addView(CheckBox(this).apply{text="${account.str("username")} (${ispLabel(account.str("isp"))})";isChecked=id in linked;minHeight=dp(44);themed{setTextColor(appearance.text);buttonTintList=ColorStateList.valueOf(appearance.gold)}
            setOnCheckedChangeListener{_,on->linked.remove(id);if(on){linked.add(id);linked.sortBy{lid->accounts.indexOfFirst{it.str("id")==lid}}}}},LinearLayout.LayoutParams(-1,-2))
    }
}
internal fun MainActivity.editDialog(title:String,box:LinearLayout,onSave:()->Unit){
    box.setPadding(dp(24),dp(8),dp(24),0)
    val scroll=ScrollView(this).apply{addView(box)}
    val dialog=AlertDialog.Builder(this).setTitle(title).setView(scroll).setPositiveButton("保存",null).setNegativeButton("取消",null).create()
    dialog.setOnShowListener{dialog.getButton(AlertDialog.BUTTON_POSITIVE).setOnClickListener{try{onSave();dialog.dismiss()}catch(e:Exception){feedback.text=e.message}}}
    activeDialog=dialog;dialog.show();track(dialog)
}
internal fun MainActivity.dialogBox()=LinearLayout(this).apply{orientation=LinearLayout.VERTICAL}
internal fun MainActivity.accountEditor(previous:JSONObject){
    val box=dialogBox()
    val username=box.input("用户名",previous.str("username"),"请输入学号/用户名")
    val password=box.input("密码",hint=if(previous.optBoolean("hasPassword"))"留空保留已保存密码" else "请输入密码",password=true)
    val clear=CheckBox(this).apply{text="清空已保存密码";themed{setTextColor(appearance.text);buttonTintList=ColorStateList.valueOf(appearance.gold)}};box.addView(clear,margins(bottom=12))
    val isp=box.ispPicker(previous.str("isp"))
    val server=box.input("服务器地址",previous.str("serverUrl"),"http://...")
    editDialog("编辑账号",box){
        require(username.text.isNotBlank()){"请输入账号"}
        val id=previous.str("id")
        val item=JSONObject().put("id",id).put("name",username.text.toString().trim()).put("username",username.text.toString().trim()).put("serverUrl",server.text.toString().trim()).put("isp",ispValues[isp.selectedItemPosition]).put("passwordEdit",passwordEdit(password.text.toString(),clear.isChecked))
        mutate(structural=true){next->next.put("accounts",JSONArray(items("accounts",next).map{if(it.str("id")==id)item else it}))}
    }
}
internal fun MainActivity.wifiEditor(previous:JSONObject){
    val box=dialogBox()
    val ssid=box.input("WiFi 名称 (SSID)",previous.str("ssid"),"请输入 WiFi 名称")
    val security=box.input("安全类型",previous.str("security"),"WPA2 / WPA3 / WPA2-WPA3 / Open")
    val bssid=box.input("BSSID（可选）",previous.str("bssid"),"aa:bb:cc:dd:ee:ff")
    val password=box.input("WiFi 密码",hint="留空保留已保存密码",password=true)
    val clear=CheckBox(this).apply{text="清空密码（开放网络）";themed{setTextColor(appearance.text);buttonTintList=ColorStateList.valueOf(appearance.gold)}};box.addView(clear,margins(bottom=12))
    val priority=box.input("优先级",previous.optInt("priority",10).toString(),"1-99",numeric=true)
    val auto=box.switchRow("允许自动连接",null,previous.optBoolean("autoConnect",true)){}
    val linked=previous.optJSONArray("linkedAccountIds").strings().toMutableList()
    val accountBox=dialogBox()
    val auth=box.switchRow("需要校园网认证",null,previous.optBoolean("requiresAuth"),last=true){on->accountBox.visibility=if(on)View.VISIBLE else View.GONE}
    box.addView(accountBox,LinearLayout.LayoutParams(-1,-2));accountBox.visibility=if(auth.isChecked)View.VISIBLE else View.GONE
    accountChooser(accountBox,linked)
    editDialog("编辑 WiFi",box){
        val value=priority.text.toString().toIntOrNull();require(value!=null&&value in 1..99){"优先级需为 1–99"};require(ssid.text.isNotBlank()){"请输入 WiFi 名称"}
        val id=previous.str("id")
        val item=JSONObject().put("id",id).put("ssid",ssid.text.toString().trim()).put("priority",value).put("security",security.text.toString().trim().ifBlank{null}).put("bssid",bssid.text.toString().trim().ifBlank{null})
            .put("autoConnect",auto.isChecked).put("requiresAuth",auth.isChecked).put("linkedAccountIds",JSONArray(linked)).put("passwordEdit",passwordEdit(password.text.toString(),clear.isChecked))
        mutate(structural=true){next->next.put("wifiRules",JSONArray(items("wifiRules",next).map{if(it.str("id")==id)item else it}))}
    }
}
// ---- 运行日志 (LogsScreen.tsx) ----
internal val logLevels=listOf("all" to "全部","info" to "信息","success" to "成功","warn" to "警告","error" to "错误","debug" to "调试")
/** .level-*: info and debug in text-2 (debug at weight 400), success ok, warn warn, error bad. */
