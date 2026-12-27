package com.netmate.app
import android.content.*
import android.graphics.Color
import android.graphics.Typeface
import android.provider.Settings
import android.view.*
import android.widget.*
import com.netmate.app.auth.AutoAuthWifiRule
import com.netmate.app.auth.WifiFacts
import com.netmate.app.auth.WifiSecurity
import org.json.*

/** MainActivity 首页与常驻顶部主控柱（Control Dock）：实体连接大拨块、实时指标、快速切换与接口详情。 */
internal fun MainActivity.home(){
    val root=column()
    homeBody=root.box().apply{contentDescription="网络连接状态"};homeSignature="";updateStatus()
    if(foregroundStarted)call("snapshot"){status=it as JSONObject;updateStatus()}
}
internal fun MainActivity.rule(item:JSONObject)=AutoAuthWifiRule(item.str("ssid"),item.optBoolean("requiresAuth"),item.optJSONArray("linkedAccountIds").strings(),"",item.optBoolean("autoConnect"),item.optInt("priority",10),item.str("id"),item.str("security").ifBlank{null},item.str("bssid").ifBlank{null})
/** Mirrors AutoAuthPolicy rule selection: best identity score, then the lower priority number. */
internal fun MainActivity.currentRule(network:JSONObject):JSONObject?{
    val ssid=network.str("ssid");val security=network.str("security");val bssid=network.str("bssid")
    return items("wifiRules").map{it to WifiSecurity.match(rule(it),ssid,security,bssid)}.filter{it.second>0}
        .sortedWith(compareByDescending<Pair<JSONObject,Int>>{it.second}.thenBy{it.first.optInt("priority",10)}).firstOrNull()?.first
}
internal fun MainActivity.linkedAccount(rule:JSONObject?):JSONObject?{
    val accounts=items("accounts")
    return rule?.optJSONArray("linkedAccountIds").strings().firstNotNullOfOrNull{id->accounts.firstOrNull{it.str("id")==id}}
        ?: accounts.firstOrNull{it.str("id")==config.str("currentAccountId")}
}
internal data class Metrics(val signal:Int,val signalGrade:String,val speed:Int,val speedGrade:String)
internal fun MainActivity.metricFacts(network:JSONObject):Metrics{
    val signal=if(network.isNull("signal"))-1 else network.optInt("signal",-1)
    val speed=if(network.isNull("linkSpeed"))-1 else network.optInt("linkSpeed",-1)
    return Metrics(signal,when{signal>=75->"优秀";signal>=50->"良好";signal>=25->"一般";else->"较差"},
        speed,when{speed>=500->"优秀";speed>=200->"良好";speed>=100->"一般";speed>=50->"较差";else->"很差"})
}
internal fun MainActivity.patchMetrics(network:JSONObject){
    val (signal,signalGrade,speed,speedGrade)=metricFacts(network)
    val values=listOf((if(signal<0)"未知" else "$signal%") to signalGrade.takeIf{signal>=0},(if(speed<0)"未知" else "$speed Mbps") to speedGrade.takeIf{speed>=0})
    liveMetrics.zip(values).forEach{(views,value)->
        val (shown,graded)=views
        if(shown.text.toString()!=value.first)shown.text=value.first
        val grade=value.second
        if(graded!=null&&grade!=null&&graded.text.toString()!=grade){
            graded.text=grade
            val color=when(grade){"优秀","良好"->{->appearance.success};"一般","较差"->{->appearance.warning};else->{->appearance.danger}}
            graded.setTag(R.id.painter,null);graded.themed{setTextColor(color())}
        }
    }
}

/** 刷新顶部常驻主控柱（Control Dock）：任何页面均可一键控制认证连接与查看状态。 */
internal fun MainActivity.updateDock(){
    val network=status.optJSONObject("network") ?: JSONObject()
    val progress=status.optJSONObject("progress") ?: JSONObject()
    val loaded=status.has("timestamp")
    val wifiConnected=status.optBoolean("wifiConnected")
    val rule=currentRule(network);val account=linkedAccount(rule)
    val requiresAuth=rule?.optBoolean("requiresAuth") ?: status.optBoolean("requiresAuth")
    val online=status.optBoolean("internetReachable")
    val authenticated=status.optBoolean("authenticated")
    val connecting=status.optBoolean("authenticating")
    val paused=status.optBoolean("paused")||config.optBoolean("authPaused")
    val state=progress.str("status")
    val recovering=state in listOf("connecting","awaiting-system","authenticating","verifying","cooldown","failed","cancelled")
    val failed=state in listOf("cooldown","failed","cancelled")

    val sig=listOf(loaded,wifiConnected,network.str("ssid"),network.optInt("frequency",0),authenticated,online,connecting,paused,requiresAuth,state,progress.str("ssid"),account?.str("username"),rule?.str("id")).joinToString("\u0001")
    if(sig==dockSignature && dockBreakerHost.childCount>0)return
    dockSignature=sig
    dockBreakerHost.removeAllViews()

    val ssid=network.str("ssid").ifBlank{"未知"}
    var tone="idle"
    var ssidDisplay="检测中…"
    var statusLine="正在读取网络状态"
    var switchOn=false
    var switchBusy=false
    var thumbText="检测中"
    var ghostText="请稍候"
    var accessible="检测中"
    var onClick:(()->Unit)?=null

    if(!loaded){
        tone="idle";ssidDisplay="检测中…";statusLine="正在获取网络状态"
    }else if(recovering){
        val target=progress.str("ssid").ifBlank{if(wifiConnected)ssid else "自动重连"}
        ssidDisplay=target
        statusLine=when(state){"connecting","awaiting-system"->"正在连接…";"authenticating"->"正在认证…";"verifying"->"确认联网中…";"cooldown"->"等待下一轮重连";"failed"->"连接失败";else->"已取消恢复"}
        if(failed){
            tone="bad";thumbText="重试";ghostText="立即重试";accessible="立即重试";onClick={call("retry")}
        }else{
            tone="warn";switchBusy=true;thumbText="恢复中";ghostText="停止恢复";accessible="停止恢复";onClick={call("stop_recovery")}
        }
    }else if(!wifiConnected){
        tone="bad";ssidDisplay="未连接 WiFi";statusLine="请先连接 WiFi 或切换规则"
        thumbText="离线";ghostText="配置规则";accessible="前往配置设置";onClick={page="设置";render()}
    }else if(rule==null && !requiresAuth){
        val sameName=items("wifiRules").any{it.str("ssid")==ssid}
        tone="idle";ssidDisplay=ssid;statusLine=if(sameName)"同名规则未匹配" else "该 WiFi 尚未配置"
        thumbText="未配置";ghostText="添加规则";accessible="前往配置设置";onClick={page="设置";render()}
    }else if(!requiresAuth){
        tone=if(online)"ok" else "warn";ssidDisplay=ssid;statusLine=if(online)"直连网络 · 外网可达" else "直连网络 · 外网受限"
        switchOn=online;thumbText=if(online)"直连在线" else "外网受限";ghostText="无需认证";accessible="无需认证"
    }else if(account==null){
        tone="warn";ssidDisplay=ssid;statusLine="需要认证 · 尚未关联账号"
        thumbText="无账号";ghostText="添加账号";accessible="添加认证账号";onClick={page="设置";render()}
    }else if(authenticated){
        tone=if(online)"ok" else "warn";ssidDisplay=ssid
        statusLine=if(online)"已认证 · ${account.str("username")}" else "已认证 · 正在探测外网"
        switchOn=true;thumbText=if(online)"在线" else "已认证";ghostText="点击断开";accessible="注销登录";onClick={call("logout")}
    }else if(connecting){
        tone="warn";ssidDisplay=ssid;statusLine="正在认证 ${account.str("username")}…"
        switchBusy=true;thumbText="认证中";ghostText="请稍候";accessible="正在连接"
    }else{
        tone="bad";ssidDisplay=ssid
        statusLine=if(paused)"已注销 · 自动认证已暂停" else "等待校园网门户认证"
        thumbText="未认证";ghostText="点击认证";accessible="立即连接";onClick={call("login")}
    }

    dockTone=tone
    dockLed.themed{background=appearance.lamp(dockTone)}

    val card=LinearLayout(this).apply{
        orientation=LinearLayout.VERTICAL
        setPadding(dp(14),dp(11),dp(14),dp(12))
        themed{background=appearance.rounded(12f,appearance.dockCard,appearance.dockBorder)}
    }
    dockBreakerHost.addView(card,FrameLayout.LayoutParams(-1,-2))

    val top=card.box(false,margins(bottom=10))
    val left=top.box(params=LinearLayout.LayoutParams(0,-2,1f).apply{marginEnd=dp(8)})
    left.text(ssidDisplay,16.5f,800).apply{maxLines=1;ellipsize=android.text.TextUtils.TruncateAt.END}
    left.text(statusLine,11.5f,600){
        when(tone){"ok"->appearance.success;"warn"->appearance.warning;"bad"->appearance.danger;else->appearance.secondary}
    }.apply{maxLines=1;ellipsize=android.text.TextUtils.TruncateAt.END}

    val freq=if(network.isNull("frequency"))0 else network.optInt("frequency")
    val band=when{freq>=5925->"6G";freq>=4900->"5G";freq>0->"2.4G";else->""}
    val sigPct=if(network.isNull("signal"))-1 else network.optInt("signal",-1)
    val metaRight=listOfNotNull(sigPct.takeIf{it>=0}?.let{"$it%"},band.takeIf{it.isNotEmpty()}).joinToString(" · ")
    if(metaRight.isNotEmpty()){
        top.text(metaRight,11f,600){appearance.faint}.apply{typeface=Typeface.MONOSPACE;fontFeatureSettings="tnum";maxLines=1}
    }

    val breakerBtn=Button(this).apply{
        text="";isAllCaps=false;stateListAnimator=null;minWidth=0;minimumWidth=0;minHeight=0;minimumHeight=dp(44)
        contentDescription=accessible
        isEnabled=onClick!=null
        themed{
            alpha=if(isEnabled)1f else .75f
            background=appearance.pressable(appearance.breakerSwitch(switchOn,switchBusy,tone,thumbText,ghostText),10f)
        }
        setOnClickListener{onClick?.invoke()}
    }
    card.addView(breakerBtn,LinearLayout.LayoutParams(-1,dp(44)))
}

internal fun MainActivity.updateStatus(){
    updateDock()
    renderWifiQuickAdd()
    val body=homeBody ?: return
    val network=status.optJSONObject("network") ?: JSONObject();val progress=status.optJSONObject("progress") ?: JSONObject()
    val loaded=status.has("timestamp")
    val rule=currentRule(network);val account=linkedAccount(rule)
    val requiresAuth=rule?.optBoolean("requiresAuth") ?: status.optBoolean("requiresAuth")
    val branch=when{
        !loaded->"loading"
        !status.optBoolean("wifiConnected")->"offline"
        rule==null && !status.optBoolean("requiresAuth")->"unconfigured"
        !requiresAuth->"open"
        account==null->"account"
        else->"full"
    }
    val stable=JSONObject(network.toString()).apply{put("signal",!network.isNull("signal")&&network.optInt("signal",-1)>=0);put("linkSpeed",!network.isNull("linkSpeed")&&network.optInt("linkSpeed",-1)>=0)}
    val signature=listOf(branch,stable,status.optBoolean("authenticated"),status.optBoolean("internetReachable"),status.optBoolean("authenticating"),status.optBoolean("paused"),status.optBoolean("requiresAuth"),progress,rule,account?.str("username"),account?.str("serverUrl"),config.optBoolean("authPaused"),array("wifiRules"),config.optBoolean("heartbeatEnabled",true),config.optInt("heartbeatIntervalSeconds",30)).joinToString("\u0001")
    if(signature==homeSignature){patchMetrics(network);return}
    homeSignature=signature;body.removeAllViews();liveMetrics=emptyList();countdown=null;handler.removeCallbacks(tick)

    if(status.optBoolean("paused")||config.optBoolean("authPaused"))pauseBanner(body){call("login")}

    if(branch=="loading"){
        val box=body.box(params=margins(top=16,bottom=16)).apply{
            setPadding(dp(20),dp(28),dp(20),dp(28));gravity=Gravity.CENTER_HORIZONTAL
            themed{background=appearance.rounded(12f,appearance.fieldFill,appearance.line)}
        }
        box.text("正在获取网络状态",16f,700).apply{gravity=Gravity.CENTER}
        box.secondary("请稍候，正在检查网络连接状态",12.5f).apply{gravity=Gravity.CENTER;layoutParams=margins(top=6)}
        return
    }

    val state=progress.str("status")
    val recovering=state in listOf("connecting","awaiting-system","authenticating","verifying","cooldown","failed","cancelled")
    if(recovering){
        val next=progress.optLong("nextRetryAt")
        val notice=body.box(params=margins(bottom=16)).apply{
            setPadding(dp(14),dp(12),dp(14),dp(12))
            themed{background=appearance.rounded(10f,appearance.warningSoft,appearance.warning)}
        }
        val reason=progress.str("reason").ifBlank{progress.str("message")}
        notice.text(if(state in listOf("cooldown","failed","cancelled"))"自动恢复未完成" else "正在自动恢复连接",14f,700){appearance.warning}
        if(reason.isNotBlank())notice.secondary(reason,12.5f).apply{layoutParams=margins(top=4)}
        if(next>0){
            countdownAt=next
            countdown=notice.text("",12f,600){appearance.text}.apply{typeface=Typeface.MONOSPACE;layoutParams=margins(top=6)}
            tick.run()
        }
        if(state in listOf("awaiting-system","failed","cooldown")){
            notice.button("打开系统 WiFi",Tone.Plain,margins(top=10)){startActivity(Intent(Settings.ACTION_WIFI_SETTINGS))}
        }
    }

    // Contextual notice callouts preserving all NativeUiTest strings (`未连接 WiFi` / `当前 WiFi`).
    when(branch){
        "offline"->{
            val notice=body.box(params=margins(bottom=18)).apply{
                setPadding(dp(14),dp(12),dp(14),dp(12))
                themed{background=appearance.rounded(10f,appearance.fieldFill,appearance.line)}
            }
            notice.text("未连接 WiFi",14.5f,700)
            notice.secondary("连接到校园 WiFi 后自动触发认证与心跳守护；也可从下方已保存规则中切换。",12.5f).apply{layoutParams=margins(top=4)}
        }
        "unconfigured"->{
            val ssid=network.str("ssid")
            val sameName=items("wifiRules").any{it.str("ssid")==ssid}
            val notice=body.box(params=margins(bottom=18)).apply{
                setPadding(dp(14),dp(12),dp(14),dp(12))
                themed{background=appearance.rounded(10f,appearance.fieldFill,appearance.line)}
            }
            notice.text(if(sameName)"同名 WiFi 规则未匹配" else "当前 WiFi 尚未配置规则",14.5f,700)
            notice.secondary(if(sameName)"请在「配置设置」中补充安全类型或 BSSID。" else "当前连接的 WiFi \"$ssid\" 尚未配置，请前往配置设置添加。",12.5f).apply{layoutParams=margins(top=4)}
            notice.button("前往配置设置",Tone.Primary,margins(top=10)){page="设置";render()}
        }
        "account"->{
            val notice=body.box(params=margins(bottom=18)).apply{
                setPadding(dp(14),dp(12),dp(14),dp(12))
                themed{background=appearance.rounded(10f,appearance.fieldFill,appearance.line)}
            }
            notice.text("需要关联校园网认证账号",14.5f,700)
            notice.secondary("当前 WiFi 需要校园网门户认证，请先添加账号并关联。",12.5f).apply{layoutParams=margins(top=4)}
            notice.button("添加认证账号",Tone.Primary,margins(top=10)){page="设置";render()}
        }
    }

    recoveryFailures(body,progress)
    if(branch=="offline"){
        if(config.optBoolean("heartbeatEnabled",true))section(body,"心跳检测 (已暂停)").sectionNote("当前未连接 WiFi，心跳检测功能暂停。连接到 WiFi 后将自动恢复检测。")
        campusPanorama(body)
    }else{
        metrics(body,network)
        wifiList(body,rule)
        details(body,network,if(branch=="full")account else null)
        campusPanorama(body)
        return
    }
    wifiList(body,rule)
}

/** Hand-painted campus panorama shared by the desktop home pages. */
internal fun MainActivity.campusPanorama(parent:LinearLayout){
    val image=ImageView(this).apply{
        id=R.id.campus_panorama
        contentDescription="校园湖畔水彩插画"
        scaleType=ImageView.ScaleType.CENTER_CROP
        setImageResource(if(darkMode)R.drawable.netmate_campus_panorama_night else R.drawable.netmate_campus_panorama_day)
    }
    parent.addView(image,LinearLayout.LayoutParams(-1,dp(156)).apply{topMargin=dp(8)})
}

internal fun MainActivity.pauseBanner(parent:LinearLayout,resume:()->Unit){
    val banner=parent.box(false,margins(bottom=14)).apply{
        setPadding(dp(14),dp(8),dp(8),dp(8))
        themed{background=appearance.rounded(9f,appearance.warningSoft,appearance.warning)}
    }
    banner.text("自动认证已暂停",13.5f,600){appearance.warning}.apply{layoutParams=LinearLayout.LayoutParams(0,-2,1f)}
    banner.button("恢复自动认证",Tone.Primary,LinearLayout.LayoutParams(-2,dp(32))){resume()}.apply{contentDescription="恢复自动认证";setPadding(dp(12),0,dp(12),0)}
}

internal fun MainActivity.recoveryFailures(body:LinearLayout,progress:JSONObject){
    val failed=progress.optJSONArray("failedList")
    if(failed==null||failed.length()==0||progress.str("status").let{it.isEmpty()||it=="idle"})return
    val box=section(body,"本轮失败记录")
    for(i in 0 until failed.length()){
        val item=failed.getJSONObject(i)
        val row=box.box().apply{setPadding(0,dp(10),0,dp(10));themed{background=appearance.bottomLine()}}
        row.text(item.str("ssid"),13.5f,600);row.secondary(item.str("reason"),12f).apply{layoutParams=margins(top=2)}
    }
}

internal fun MainActivity.metrics(body:LinearLayout,network:JSONObject){
    val strip=body.box(params=margins(bottom=20)).apply{themed{background=appearance.inkTop()}}
    fun row(first:Boolean)=strip.box(false).apply{gravity=Gravity.NO_GRAVITY;isBaselineAligned=false;if(!first)themed{background=appearance.topLine()}}
    fun cell(parent:LinearLayout,label:String,weight:Float=1f):LinearLayout{
        val divided=parent.childCount>0
        val cell=parent.box(params=LinearLayout.LayoutParams(0,-1,weight)).apply{setPadding(if(divided)dp(14) else 0,dp(10),dp(8),dp(12));if(divided)themed{background=appearance.startLine()}}
        val head=cell.box(false)
        val iconRes=when(label){
            "信号强度"->R.drawable.netmate_metric_wifi_inkwash
            "协商速率"->R.drawable.netmate_metric_speed_inkwash
            "频段"->R.drawable.netmate_metric_radio_inkwash
            "外网状态"->R.drawable.netmate_metric_globe_inkwash
            else->0
        }
        if(iconRes!=0)head.addView(ImageView(this).apply{
            setImageResource(iconRes);contentDescription=label;scaleType=ImageView.ScaleType.CENTER_INSIDE
        },LinearLayout.LayoutParams(dp(24),dp(24)).apply{marginEnd=dp(5)})
        head.text(label,11.5f,500){appearance.faint}.apply{maxLines=1;ellipsize=android.text.TextUtils.TruncateAt.END};return cell
    }
    fun gradeColor(word:String):()->Int={when(word){"优秀","良好"->appearance.success;"一般","较差"->appearance.warning;else->appearance.danger}}
    fun value(cell:LinearLayout,main:String,grade:String?,color:()->Int={appearance.text}):Pair<TextView,TextView?>{
        val line=cell.box(false,margins(top=2)).apply{gravity=Gravity.BOTTOM}
        val shown=line.text(main,17.5f,700,color).apply{fontFeatureSettings="tnum";maxLines=1}
        val graded=if(grade!=null)line.text(grade,11.5f,500,gradeColor(grade)).apply{maxLines=1;layoutParams=LinearLayout.LayoutParams(-2,-2).apply{marginStart=dp(6);bottomMargin=dp(2)}} else null
        return shown to graded
    }
    val (signal,signalGrade,speed,speedGrade)=metricFacts(network)
    val frequency=if(network.isNull("frequency"))0 else network.optInt("frequency")
    val reachable=status.optBoolean("internetReachable")
    val top=row(true)
    liveMetrics=listOf(
        value(cell(top,"信号强度"),if(signal<0)"未知" else "$signal%",if(signal<0)null else signalGrade),
        value(cell(top,"协商速率"),if(speed<0)"未知" else "$speed Mbps",if(speed<0)null else speedGrade))
    value(cell(top,"频段"),when{frequency>=5925->"6GHz";frequency>=4900->"5GHz";frequency>0->"2.4GHz";else->"未知"},null)
    val bottom=row(false).apply{themed{background=appearance.bottomLine()}}
    value(cell(bottom,"外网状态"),if(reachable)"通畅" else "不可达",null){if(reachable)appearance.success else appearance.danger}
    if(config.optBoolean("heartbeatEnabled",true))
        value(cell(bottom,"心跳守护 · 每 ${config.optInt("heartbeatIntervalSeconds",30)} 秒",2f),if(reachable)"正常" else "异常",null){if(reachable)appearance.success else appearance.danger}
    else value(cell(bottom,"心跳守护",2f),"已关闭",null){appearance.secondary}
}

internal fun MainActivity.details(body:LinearLayout,network:JSONObject,account:JSONObject?){
    val box=section(body,"接口详情")
    header(box).addView(ImageButton(this).apply{contentDescription="刷新 WiFi 信息";scaleType=ImageView.ScaleType.CENTER;setOnClickListener{call("snapshot"){status=it as JSONObject;updateStatus()}}
        themed{setImageDrawable(appearance.icon("refresh",appearance.secondary,16));background=appearance.pressable(appearance.rounded(8f,Color.TRANSPARENT),8f)}},LinearLayout.LayoutParams(dp(32),dp(32)))
    val frequency=if(network.isNull("frequency"))0 else network.optInt("frequency")
    val dns=network.optJSONArray("dns").strings().joinToString(", ")
    val rows=listOf("当前 WiFi" to network.str("ssid"),"IPv4 地址" to network.str("ipv4"),"IPv6 地址" to network.str("ipv6"),"网关" to network.str("gateway"),"DNS" to dns,"BSSID" to network.str("bssid"),
        "WiFi 信道" to if(frequency>0)WifiFacts.channel(frequency).takeIf{it>0}?.toString().orEmpty() else "","安全类型" to network.str("security"),
        "认证账号" to account?.str("username").orEmpty(),"服务器" to account?.str("serverUrl").orEmpty()).filter{it.second.isNotBlank()}
    val mono=setOf("IPv4 地址","IPv6 地址","网关","DNS","BSSID","WiFi 信道","认证账号")
    for((label,value)in rows){
        val row=box.box(false).apply{minimumHeight=dp(40);setPadding(0,dp(8),0,dp(8));themed{background=appearance.bottomLine()}}
        row.secondary(label,13.5f).apply{layoutParams=LinearLayout.LayoutParams(-2,-2).apply{marginEnd=dp(16)}}
        row.text(value,13.5f,500).apply{gravity=Gravity.END;layoutParams=LinearLayout.LayoutParams(0,-2,1f);setTextIsSelectable(true);fontFeatureSettings="tnum";if(label in mono){typeface=Typeface.create(Typeface.MONOSPACE,500,false);textSize=12.5f}}
    }
}

internal fun MainActivity.wifiList(body:LinearLayout,current:JSONObject?){
    val box=section(body,"快速切换 WiFi")
    header(box).secondary("按优先级排序",11.5f).apply{layoutParams=LinearLayout.LayoutParams(-2,-2)}
    val rules=items("wifiRules").sortedBy{it.optInt("priority",10)}
    if(rules.isEmpty())box.sectionNote("暂无 WiFi 配置，可在配置设置中添加")
    val connected=status.optBoolean("wifiConnected")
    for(wifi in rules){
        val id=wifi.str("id");val ssid=wifi.str("ssid");val auth=wifi.optBoolean("requiresAuth");val priority=wifi.optInt("priority",10)
        val active=connected&&current!=null&&current.str("id")==id
        val row=box.box(false).apply{setPadding(0,dp(10),0,dp(10));minimumHeight=dp(56);themed{background=appearance.bottomLine()}}
        rank(row,priority){if(active)appearance.text else appearance.faint}
        val texts=row.box(params=LinearLayout.LayoutParams(0,-2,1f).apply{marginEnd=dp(10)})
        texts.text(ssid,13.5f,600).apply{maxLines=1;ellipsize=android.text.TextUtils.TruncateAt.END}
        texts.secondary(listOf("优先级 $priority",wifi.str("security"),wifi.str("bssid")).filter{it.isNotBlank()}.joinToString(" · "),11.5f).apply{maxLines=1;ellipsize=android.text.TextUtils.TruncateAt.END}
        val tags=texts.box(false,margins(top=4))
        badge(tags,if(auth)"校园网认证" else "直连网络",auth).apply{(layoutParams as LinearLayout.LayoutParams).marginStart=0}
        if(active)row.text("当前连接",11.5f,600){appearance.success}.apply{
            gravity=Gravity.CENTER;setPadding(dp(8),dp(3),dp(8),dp(3));layoutParams=LinearLayout.LayoutParams(-2,-2);contentDescription="当前 WiFi $ssid"
            themed{background=appearance.rounded(5f,appearance.successSoft)}
        } else row.button("切换",Tone.Plain,LinearLayout.LayoutParams(dp(62),dp(28))){call("connect",JSONObject().put("id",id)){feedback.text="正在连接 $ssid"}}.apply{contentDescription="切换到 WiFi $ssid";minimumHeight=dp(28);setPadding(0,0,0,0)}
    }
}

internal fun MainActivity.rank(row:LinearLayout,priority:Int,color:()->Int)=row.text(String.format(java.util.Locale.ROOT,"%02d",priority),14f,700,color).apply{
    typeface=Typeface.create(Typeface.MONOSPACE,700,false);fontFeatureSettings="tnum";maxLines=1;contentDescription="优先级 $priority";layoutParams=LinearLayout.LayoutParams(dp(32),-2)
}
