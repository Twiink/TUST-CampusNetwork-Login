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

/** MainActivity 首页（运行状态）：账号卡、状态同步、指标条、WiFi 详情与快速切换。 */
internal fun MainActivity.home(){
    val root=column()
    homeBody=root.box();homeSignature="";updateStatus()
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
/** Same text and colours the strip would be built with; the known/unknown switch rebuilds instead. */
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
internal fun MainActivity.updateStatus(){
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
    // Signal and link speed change on every scan; they are patched below, not rebuilt.
    val stable=JSONObject(network.toString()).apply{put("signal",!network.isNull("signal")&&network.optInt("signal",-1)>=0);put("linkSpeed",!network.isNull("linkSpeed")&&network.optInt("linkSpeed",-1)>=0)}
    val signature=listOf(branch,stable,status.optBoolean("authenticated"),status.optBoolean("internetReachable"),status.optBoolean("authenticating"),status.optBoolean("paused"),status.optBoolean("requiresAuth"),progress,rule,account?.str("username"),account?.str("serverUrl"),config.optBoolean("authPaused"),array("wifiRules"),config.optBoolean("heartbeatEnabled",true),config.optInt("heartbeatIntervalSeconds",30)).joinToString("\u0001")
    if(signature==homeSignature){patchMetrics(network);return}
    homeSignature=signature;body.removeAllViews();liveMetrics=emptyList();countdown=null;handler.removeCallbacks(tick)
    if(status.optBoolean("paused")||config.optBoolean("authPaused"))pauseBanner(body){call("login")}
    accountCard(body,branch,network,progress,rule,account)
    if(branch=="loading")return
    recoveryFailures(body,progress)
    if(branch=="offline"){
        if(config.optBoolean("heartbeatEnabled",true))section(body,"心跳检测 (已暂停)").sectionNote("当前未连接 WiFi，心跳检测功能暂停。连接到 WiFi 后将自动恢复检测。")
    }else{
        metrics(body,network)
        details(body,network,if(branch=="full")account else null)
    }
    wifiList(body,rule)
}
/** .banner: gold outline with the paused notice and the resume action, as on the Linux home and settings pages. */
internal fun MainActivity.pauseBanner(parent:LinearLayout,resume:()->Unit){
    val banner=parent.box(false,margins(bottom=16)).apply{setPadding(dp(14),dp(8),dp(8),dp(8));themed{background=appearance.rounded(8f,Color.TRANSPARENT,appearance.gold)}}
    banner.text("自动认证已暂停",14f,600){appearance.goldText}.apply{layoutParams=LinearLayout.LayoutParams(0,-2,1f)}
    banner.button("恢复自动认证",Tone.Plain,LinearLayout.LayoutParams(-2,dp(34))){resume()}.apply{contentDescription="恢复自动认证";setPadding(dp(12),0,dp(12),0)}
}
/** "2023101234" → "2023 1012 34", printed like the number on a campus card. */
internal fun MainActivity.cardNumber(username:String)=username.chunked(4).joinToString(" ")
/**
 * Copy for the home account card and the text under it (linux.rs `Face`). [tone] is the lamp colour: ok, warn, bad or
 * idle. [void] draws an empty dashed outline instead of a face (no WiFi, no rule or no account).
 */
internal class Face(var tone:String,var void:Boolean,val backs:Int,val issuer:String,var place:String,var status:String,var headline:String,var body:String,
    val meta:MutableList<Pair<String,String>>,val notes:MutableList<Pair<String,String>>)
internal fun MainActivity.actionParams()=LinearLayout.LayoutParams(-2,dp(34)).apply{marginEnd=dp(8)}
/** .note: an outlined 12sp tag; gold and bad variants colour the border and the text. */
internal fun MainActivity.note(value:String,kind:String)=TextView(this).apply{text=value;textSize=12f;maxLines=2;setPadding(dp(8),dp(1),dp(8),dp(2));themed{setTextColor(appearance.noteColor(kind));background=appearance.note(kind)}}
/**
 * The account card deck (linux.rs `account_card`), drawn in its 456×298 design frame and scaled to the phone width:
 * up to two cards behind the face for further linked accounts, the gold chip, the status lamp and title, the card
 * number and the meta fields. While AutoAuthStatus reports a recovery, its phase replaces the status, copy, meta and
 * actions, and the magnetic stripe shows the attempt progress. Headline, copy, notes and actions follow under the card.
 */
internal fun MainActivity.accountCard(body:LinearLayout,branch:String,network:JSONObject,progress:JSONObject,rule:JSONObject?,account:JSONObject?){
    val ssid=network.str("ssid").ifBlank{"未知"}
    val online=status.optBoolean("internetReachable")
    val authenticated=status.optBoolean("authenticated");val connecting=status.optBoolean("authenticating")
    val heartbeat=config.optBoolean("heartbeatEnabled",true)
    val accounts=items("accounts")
    val linked=rule?.optJSONArray("linkedAccountIds").strings().count{id->accounts.any{it.str("id")==id}}
    val count=maxOf(linked,if(account!=null)1 else 0)
    var action:((LinearLayout)->Unit)?=null
    val face=when(branch){
        "loading"->Face("idle",true,0,"TUST · 校园网认证","","正在获取网络状态","","请稍候，正在检查网络连接状态",mutableListOf(),mutableListOf())
        "offline"->Face("bad",true,0,"TUST · 校园网认证","无 WiFi","未连接 WiFi","先连上 WiFi","当前设备未连接到任何 WiFi 网络，请先连接 WiFi。",
            mutableListOf("当前 WiFi" to "无","心跳检测" to if(heartbeat)"已暂停" else "已关闭"),
            mutableListOf("连接到 WiFi 后才能使用网络认证功能" to "").apply{if(heartbeat)add("心跳检测已暂停" to "bad")})
        "unconfigured"->{
            val sameName=items("wifiRules").any{it.str("ssid")==network.str("ssid")}
            Face("idle",true,0,"TUST · 未配置",ssid,if(sameName)"请选择当前 WiFi 规则" else "该 WiFi 未配置",if(sameName)"选择 WiFi 规则" else "添加这个 WiFi",
                if(sameName)"同名 WiFi 身份信息不足或规则不匹配，请在配置设置中选择安全类型及 BSSID 后重试。" else "当前连接的 WiFi \"$ssid\" 尚未配置，请前往\"配置设置\"添加此 WiFi 的配置。",
                mutableListOf("当前 WiFi" to ssid,"WiFi 规则" to if(sameName)"未匹配" else "未配置"),mutableListOf("点击下方\"配置设置\"添加 WiFi 配置" to ""))
        }
        "open"->Face(if(online)"ok" else "warn",false,0,"TUST · 无需认证",ssid,"无需认证",if(online)"互联网可达" else "互联网暂不可达",
            if(online)"当前 WiFi 无需校园网认证，互联网可达。" else "当前 WiFi 无需校园网认证，互联网暂不可达。",
            mutableListOf("当前 WiFi" to ssid,"WiFi 规则" to "无需认证","互联网" to if(online)"可达" else "不可达"),
            mutableListOf("此 WiFi 已配置为「无需认证」" to "gold","如家庭 WiFi、手机热点等网络" to ""))
        "account"->{
            action={row->row.button("添加认证账号",Tone.Plain,actionParams()){page="设置";render()}.apply{contentDescription="添加认证账号"}}
            Face("idle",true,0,"TUST · 校园网认证",ssid,"未配置账户","还差一个账号","该 WiFi 需要校园网认证，但尚未关联账户。请前往\"配置设置\"添加账户并关联到此 WiFi。",
                mutableListOf("当前 WiFi" to ssid,"WiFi 规则" to "需要认证","关联账户" to "无"),mutableListOf("点击下方\"配置设置\"添加账户并关联" to ""))
        }
        else->{
            action={row->
                val label=if(authenticated)"注销登录" else if(connecting)"正在连接..." else "立即连接"
                val tone=if(connecting&&!authenticated)Tone.Primary else Tone.Plain
                row.button(label,tone,actionParams()){call(if(authenticated)"logout" else "login")}.apply{contentDescription=label;enable(!connecting||authenticated,tone)}
            }
            Face(if(authenticated&&online)"ok" else "warn",false,minOf(count-1,2).coerceAtLeast(0),"TUST · 校园网认证",ssid,
                if(authenticated){if(online)"已认证并联网" else "已认证，互联网不可达"} else "需要认证",
                if(authenticated){if(online)"一切正常" else "正在检查互联网"} else if(connecting)"正在认证" else "等待认证",
                if(authenticated){if(online)"当前 WiFi 已通过认证且可访问互联网。" else "门户已确认认证成功，正在检查互联网连接。"} else "当前 WiFi 需要校园网认证，请点击下方按钮进行认证。",
                mutableListOf("当前 WiFi" to ssid,"运营商" to ispLabel(account?.str("isp").orEmpty()),"关联账户" to "$count 个","WiFi 规则" to if(rule!=null)"需要认证" else "自动识别"),
                mutableListOf((if(rule!=null)"此 WiFi 已配置为「需要认证」" else "根据当前网络信息识别为校园网") to "gold","如校园网 CMCC/CUCC/CTCC" to ""))
        }
    }
    // AutoAuthStatus recovery: the phase takes over the card while it runs or after it failed.
    val state=progress.str("status")
    val recovering=state in listOf("connecting","awaiting-system","authenticating","verifying","cooldown","failed","cancelled")
    val attempt=progress.optInt("attempt");val max=progress.optInt("maxAttempts")
    if(recovering){
        val failed=state in listOf("cooldown","failed","cancelled")
        val failures=progress.optJSONArray("failedList")
        val target=progress.str("ssid")
        face.void=false;face.tone=if(failed)"bad" else "warn"
        face.status=when(state){"connecting","awaiting-system"->"正在连接";"authenticating"->"正在认证";"verifying"->"正在确认联网";"cooldown"->"等待下一轮重连";"failed"->"连接失败";else->"已取消"}
        face.headline=if(failed&&failures!=null&&failures.length()>0)"所有 WiFi 连接失败" else "WiFi 自动重连"
        val reason=progress.str("reason").ifBlank{progress.str("message")}
        face.body=listOfNotNull(target.takeIf{it.isNotBlank()}?.let{"目标 WiFi：$it"},if(state=="awaiting-system")"请在系统 WiFi 中确认连接" else null,reason.takeIf{it.isNotBlank()}).joinToString("\n")
        face.meta.clear();face.notes.clear()
        val currentSsid=if(status.optBoolean("wifiConnected"))network.str("ssid") else ""
        face.meta.add("当前 WiFi" to currentSsid.ifBlank{"无"})
        if(target.isNotBlank()){face.place=target;if(target!=currentSsid)face.meta.add("目标 WiFi" to target)}
        if(max>0)face.meta.add("尝试" to "第 $attempt / $max 次")
        val home=action
        action={row->
            if(failed)row.button("立即重试",Tone.Primary,actionParams()){call("retry")}.apply{contentDescription="立即重试"}
            if(state in listOf("awaiting-system","failed","cooldown"))row.button("打开系统 WiFi",Tone.Plain,actionParams()){startActivity(Intent(Settings.ACTION_WIFI_SETTINGS))}.apply{contentDescription="打开系统 WiFi"}
            if(!failed||state=="cooldown")row.button("停止恢复",Tone.Plain,actionParams()){call("stop_recovery")}.apply{contentDescription="停止恢复"}
            // The home action stays reachable after a failure; while connecting it would only repeat the title.
            if(failed)home?.invoke(row)
        }
    }
    val void=face.void
    fun tint(main:Boolean):()->Int={if(void){if(main)appearance.text else appearance.secondary}else{if(main)appearance.faceText else appearance.faceText2}}
    // The deck is drawn at 456dp and scaled to the phone width; small card text keeps a readable size after scaling.
    val scale=((resources.displayMetrics.widthPixels-dp(32)).toFloat()/dp(456)).coerceIn(.5f,1f)
    fun size(design:Float,least:Float)=maxOf(design,least/scale)
    val fit=FitWidth(this,dp(456),dp(298)).apply{contentDescription="网络连接状态"}
    body.addView(fit,LinearLayout.LayoutParams(-1,-2))
    val deck=FrameLayout(this);fit.addView(deck)
    val backs=if(void)0 else face.backs
    for(back in listOf(intArrayOf(2,45,11,409,257),intArrayOf(1,24,16,424,266)).drop(2-backs))
        deck.addView(View(this).apply{importantForAccessibility=View.IMPORTANT_FOR_ACCESSIBILITY_NO;themed{background=appearance.back(back[0],dp(15).toFloat())}},FrameLayout.LayoutParams(dp(back[3]),dp(back[4])).apply{leftMargin=dp(back[1]);topMargin=dp(back[2])})
    val card=FrameLayout(this).apply{themed{background=appearance.face(void,dp(16).toFloat())}}
    deck.addView(card,FrameLayout.LayoutParams(dp(440),dp(276)).apply{topMargin=dp(22)})
    val inner=LinearLayout(this).apply{orientation=LinearLayout.VERTICAL;setPadding(dp(24),dp(22),dp(24),dp(22))}
    card.addView(inner,FrameLayout.LayoutParams(-1,-1))
    val top=inner.box(false)
    top.text(face.issuer,size(11.5f,10f),400,tint(false)).apply{letterSpacing=.12f;maxLines=1}
    top.text(face.place,size(11.5f,10f),400,tint(false)).apply{letterSpacing=.12f;maxLines=1;ellipsize=android.text.TextUtils.TruncateAt.END;gravity=Gravity.END;layoutParams=LinearLayout.LayoutParams(0,-2,1f).apply{marginStart=dp(12)}}
    inner.addView(View(this).apply{importantForAccessibility=View.IMPORTANT_FOR_ACCESSIBILITY_NO;themed{background=appearance.chip(void,resources.displayMetrics.density)}},LinearLayout.LayoutParams(dp(46),dp(34)).apply{topMargin=dp(18);bottomMargin=dp(14)})
    val line=inner.box(false)
    // The 12dp lamp's 5dp ring overhangs its box, as the CSS box-shadow does.
    line.addView(View(this).apply{importantForAccessibility=View.IMPORTANT_FOR_ACCESSIBILITY_NO;background=appearance.lamp(face.tone)},LinearLayout.LayoutParams(dp(22),dp(22)).apply{marginStart=-dp(5);marginEnd=dp(8)})
    line.text(face.status,34f,700,tint(true)).apply{letterSpacing=.01f;maxLines=1;ellipsize=android.text.TextUtils.TruncateAt.END;accessibilityLiveRegion=View.ACCESSIBILITY_LIVE_REGION_POLITE;layoutParams=LinearLayout.LayoutParams(0,-2,1f)}
    inner.addView(View(this),LinearLayout.LayoutParams(-1,0,1f))
    val dots="•••• •••• ••"
    val number=if(!void&&branch=="full"&&account!=null&&account.str("username").isNotBlank())cardNumber(account.str("username")) else dots
    inner.text(number,size(19f,15f),400){if(void)appearance.faint else appearance.faceText}.apply{typeface=Typeface.MONOSPACE;letterSpacing=.2f;maxLines=1;fontFeatureSettings="tnum";setTextIsSelectable(number!=dots)}
    if(face.meta.isNotEmpty()){
        // The current WiFi comes first and takes the room the other fields leave, ellipsized; four fields close the gap.
        val crowded=face.meta.size>3
        val meta=inner.box(false,margins(top=8)).apply{gravity=Gravity.TOP}
        face.meta.forEachIndexed{i,(key,value)->
            val flexible=i==0&&face.meta.size>1
            val cell=meta.box(params=LinearLayout.LayoutParams(if(flexible)0 else -2,-2).apply{if(flexible)weight=1f;if(i>0)marginStart=dp(if(crowded)18 else 26)})
            cell.text(key,size(11f,10f),400,tint(false)).apply{maxLines=1}
            cell.text(value,size(13f,12f),500,tint(true)).apply{maxLines=1;ellipsize=android.text.TextUtils.TruncateAt.END}
        }
    }
    if(recovering&&attempt>0&&max>0)card.addView(View(this).apply{contentDescription="尝试进度 $attempt / $max";background=appearance.stripe(attempt.toFloat()/max,dp(16).toFloat())},FrameLayout.LayoutParams(-1,dp(6),Gravity.BOTTOM))
    // Under the card: headline, copy, outlined notes and the actions.
    val side=body.box(params=margins(top=16,bottom=24))
    if(face.headline.isNotBlank())side.text(face.headline,21f,700)
    if(face.body.isNotBlank())side.secondary(face.body,14f).apply{layoutParams=margins(top=6);setLineSpacing(dp(2).toFloat(),1f)}
    val notes=FlowRow(this,dp(6),dp(6))
    for((value,kind) in face.notes)notes.addView(note(value,kind))
    val next=if(recovering)progress.optLong("nextRetryAt") else 0L
    if(next>0){countdownAt=next;countdown=note("","").also{notes.addView(it)};tick.run()}
    if(notes.childCount>0)side.addView(notes,margins(top=12))
    val actions=scrollingRow(side,margins(top=14))
    action?.invoke(actions)
    if(actions.childCount==0)(actions.parent as View).visibility=View.GONE
}
/** 本轮尝试: per-network reasons from the recovery's failed list. */
internal fun MainActivity.recoveryFailures(body:LinearLayout,progress:JSONObject){
    val failed=progress.optJSONArray("failedList")
    if(failed==null||failed.length()==0||progress.str("status").let{it.isEmpty()||it=="idle"})return
    val box=section(body,"本轮尝试")
    for(i in 0 until failed.length()){
        val item=failed.getJSONObject(i)
        val row=box.box().apply{setPadding(0,dp(10),0,dp(10));themed{background=appearance.bottomLine()}}
        row.text(item.str("ssid"),14f,600);row.secondary(item.str("reason"),12f).apply{layoutParams=margins(top=2)}
    }
}
/** Metric strip: cells under a 1.5dp ink rule, split by hairlines, wrapped onto two rows on a phone. */
internal fun MainActivity.metrics(body:LinearLayout,network:JSONObject){
    val strip=body.box(params=margins(bottom=24)).apply{themed{background=appearance.inkTop()}}
    fun row(first:Boolean)=strip.box(false).apply{gravity=Gravity.NO_GRAVITY;isBaselineAligned=false;if(!first)themed{background=appearance.topLine()}}
    fun cell(parent:LinearLayout,label:String,weight:Float=1f):LinearLayout{
        val divided=parent.childCount>0
        val cell=parent.box(params=LinearLayout.LayoutParams(0,-1,weight)).apply{setPadding(if(divided)dp(16) else 0,dp(9),dp(8),dp(12));if(divided)themed{background=appearance.startLine()}}
        cell.secondary(label,11.5f).apply{maxLines=1;ellipsize=android.text.TextUtils.TruncateAt.END};return cell
    }
    fun gradeColor(word:String):()->Int={when(word){"优秀","良好"->appearance.success;"一般","较差"->appearance.warning;else->appearance.danger}}
    fun value(cell:LinearLayout,main:String,grade:String?,color:()->Int={appearance.text}):Pair<TextView,TextView?>{
        val line=cell.box(false,margins(top=2)).apply{gravity=Gravity.BOTTOM}
        val shown=line.text(main,18f,700,color).apply{fontFeatureSettings="tnum";maxLines=1}
        val graded=if(grade!=null)line.text(grade,11.5f,400,gradeColor(grade)).apply{maxLines=1;layoutParams=LinearLayout.LayoutParams(-2,-2).apply{marginStart=dp(6);bottomMargin=dp(3)}} else null
        return shown to graded
    }
    val (signal,signalGrade,speed,speedGrade)=metricFacts(network)
    val frequency=if(network.isNull("frequency"))0 else network.optInt("frequency")
    val reachable=status.optBoolean("internetReachable")
    val top=row(true)
    liveMetrics=listOf(
        value(cell(top,"信号强度"),if(signal<0)"未知" else "$signal%",if(signal<0)null else signalGrade),
        value(cell(top,"连接速度"),if(speed<0)"未知" else "$speed Mbps",if(speed<0)null else speedGrade))
    value(cell(top,"频段"),when{frequency>=5925->"6GHz";frequency>=4900->"5GHz";frequency>0->"2.4GHz";else->"未知"},null)
    val bottom=row(false)
    value(cell(bottom,"互联网"),if(reachable)"可达" else "不可达",null){if(reachable)appearance.success else appearance.danger}
    // The snapshot carries no next-heartbeat time, so this cell shows the interval and the current result only.
    if(config.optBoolean("heartbeatEnabled",true))
        value(cell(bottom,"心跳检测 · 每 ${config.optInt("heartbeatIntervalSeconds",30)} 秒",2f),if(reachable)"正常" else "异常",null){if(reachable)appearance.success else appearance.danger}
    else value(cell(bottom,"心跳检测",2f),"已关闭",null){appearance.secondary}
}
/** 网络详情: key/value rows split by hairlines, values right-aligned, addresses in monospace. */
internal fun MainActivity.details(body:LinearLayout,network:JSONObject,account:JSONObject?){
    val box=section(body,"网络详情")
    header(box).addView(ImageButton(this).apply{contentDescription="刷新 WiFi 信息";scaleType=ImageView.ScaleType.CENTER;setOnClickListener{call("snapshot"){status=it as JSONObject;updateStatus()}}
        themed{setImageDrawable(appearance.icon("refresh",appearance.secondary,16));background=appearance.pressable(appearance.rounded(8f,Color.TRANSPARENT),8f)}},LinearLayout.LayoutParams(dp(32),dp(32)))
    val frequency=if(network.isNull("frequency"))0 else network.optInt("frequency")
    val dns=network.optJSONArray("dns").strings().joinToString(", ")
    val rows=listOf("WiFi 名称" to network.str("ssid"),"IPv4 地址" to network.str("ipv4"),"IPv6 地址" to network.str("ipv6"),"网关" to network.str("gateway"),"DNS" to dns,"BSSID" to network.str("bssid"),
        "WiFi 信道" to if(frequency>0)WifiFacts.channel(frequency).takeIf{it>0}?.toString().orEmpty() else "","安全类型" to network.str("security"),
        "认证账号" to account?.str("username").orEmpty(),"服务器" to account?.str("serverUrl").orEmpty()).filter{it.second.isNotBlank()}
    val mono=setOf("IPv4 地址","IPv6 地址","网关","DNS","BSSID","WiFi 信道")
    for((label,value)in rows){
        val row=box.box(false).apply{minimumHeight=dp(42);setPadding(0,dp(8),0,dp(8));themed{background=appearance.bottomLine()}}
        row.secondary(label,14f).apply{layoutParams=LinearLayout.LayoutParams(-2,-2).apply{marginEnd=dp(16)}}
        row.text(value,14f,500).apply{gravity=Gravity.END;layoutParams=LinearLayout.LayoutParams(0,-2,1f);setTextIsSelectable(true);fontFeatureSettings="tnum";if(label in mono){typeface=Typeface.create(Typeface.MONOSPACE,500,false);textSize=13f}}
    }
}
/** 切换 WiFi: configured rules by priority; the two-digit rank is gold on the current network, the action on the right. */
internal fun MainActivity.wifiList(body:LinearLayout,current:JSONObject?){
    val box=section(body,"切换 WiFi")
    header(box).secondary("按优先级排序",12f).apply{layoutParams=LinearLayout.LayoutParams(-2,-2)}
    val rules=items("wifiRules").sortedBy{it.optInt("priority",10)}
    if(rules.isEmpty())box.sectionNote("暂无 WiFi 配置，可在配置设置中添加")
    val connected=status.optBoolean("wifiConnected")
    for(wifi in rules){
        val id=wifi.str("id");val ssid=wifi.str("ssid");val auth=wifi.optBoolean("requiresAuth");val priority=wifi.optInt("priority",10)
        val active=connected&&current!=null&&current.str("id")==id
        val row=box.box(false).apply{setPadding(0,dp(10),0,dp(10));minimumHeight=dp(60);themed{background=appearance.bottomLine()}}
        rank(row,priority){if(active)appearance.gold else appearance.faint}
        val texts=row.box(params=LinearLayout.LayoutParams(0,-2,1f).apply{marginEnd=dp(10)})
        texts.text(ssid,14f,600).apply{maxLines=1;ellipsize=android.text.TextUtils.TruncateAt.END}
        texts.secondary(listOf("优先级 $priority",wifi.str("security"),wifi.str("bssid")).filter{it.isNotBlank()}.joinToString(" · "),12f).apply{maxLines=1;ellipsize=android.text.TextUtils.TruncateAt.END}
        val tags=texts.box(false,margins(top=5))
        badge(tags,if(auth)"校园网认证" else "普通热点",auth).apply{(layoutParams as LinearLayout.LayoutParams).marginStart=0}
        if(active)row.text("当前",13f,600){appearance.success}.apply{
            gravity=Gravity.CENTER;compoundDrawablePadding=dp(4);layoutParams=LinearLayout.LayoutParams(dp(64),-2);contentDescription="当前 WiFi $ssid"
            themed{setCompoundDrawablesRelativeWithIntrinsicBounds(appearance.icon("check",appearance.success,14),null,null,null)}
        } else row.button("切换",Tone.Plain,LinearLayout.LayoutParams(dp(64),dp(28))){call("connect",JSONObject().put("id",id)){feedback.text="正在连接 $ssid"}}.apply{contentDescription="切换到 WiFi $ssid";minimumHeight=dp(28);setPadding(0,0,0,0)}
    }
}
/** Two-digit priority rank (.wifi-rank / .rule-rank): monospace 21sp/700 in a 44dp column. */
internal fun MainActivity.rank(row:LinearLayout,priority:Int,color:()->Int)=row.text(String.format(java.util.Locale.ROOT,"%02d",priority),21f,700,color).apply{
    typeface=Typeface.create(Typeface.MONOSPACE,700,false);fontFeatureSettings="tnum";maxLines=1;contentDescription="优先级 $priority";layoutParams=LinearLayout.LayoutParams(dp(44),-2)
}
// ---- 配置设置 (SettingsScreen.tsx and components/settings) ----
/** Queues config edits and applies them to the newest revision; one save_config runs at a time. */
