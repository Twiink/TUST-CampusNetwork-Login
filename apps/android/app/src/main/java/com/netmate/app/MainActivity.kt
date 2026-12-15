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

/**
 * 平台原生界面，只负责展示和编辑草稿。
 *
 * 配置、认证和网络状态全部由 `:network` 进程持有；Activity 通过 AIDL 的
 * `INetwork` 请求命令并订阅 `IEvents`。这样界面被系统回收时不会中断认证，
 * 也避免两个进程同时写 SharedPreferences。
 *
 * 页面采用「保留骨架、局部更新」策略：首页信号/速率等高频变化的 TextView
 * 由 [patchMetrics] 原地更新；切换页面或配置结构变化时才 [render] 重建。
 * 设置页的修改先写入 [config] 草稿，600 ms 防抖后调用 `save_config`。
 */
internal enum class Tone { Primary, Danger, Pill, Muted, Tinted, Delete, Plain, Link, Outline, OutlineDanger }
internal class WifiForm(val card:View,val ssid:EditText,val security:EditText,val bssid:EditText)

class MainActivity : Activity() {
    internal var darkMode=true
    internal val appearance by lazy { NetMateAppearance(darkMode,resources.displayMetrics.density) }
    override fun attachBaseContext(base:Context){
        darkMode=base.getSharedPreferences("netmate_native_ui_v1",Context.MODE_PRIVATE).getString("theme","dark")!="light"
        val configuration=Configuration(base.resources.configuration)
        configuration.uiMode=(configuration.uiMode and Configuration.UI_MODE_NIGHT_MASK.inv()) or if(darkMode)Configuration.UI_MODE_NIGHT_YES else Configuration.UI_MODE_NIGHT_NO
        super.attachBaseContext(base.createConfigurationContext(configuration))
    }
    internal var remote: INetwork? = null
    internal var bound=false
    internal var visible=false
    internal var fullyDrawn=false
    /** 首帧之前只做绑定；前台服务在首帧绘制之后才启动，避免拖慢冷启动。 */
    internal var foregroundStarted=false
    internal var updateChecked=false
    internal var generation=0
    internal val handler=Handler(Looper.getMainLooper())
    /** 异步主线程 Handler：冷启动阶段绕过首帧 Traversal Sync Barrier，让配置返回和首帧渲染落在同一帧内。 */
    internal val asyncHandler=Handler.createAsync(Looper.getMainLooper())
    internal val bindExecutor=java.util.concurrent.Executor{asyncHandler.post(it)}
    internal var awaitingInitialConfig=false
    internal var initialPreDraw:ViewTreeObserver.OnPreDrawListener?=null
    internal val initialPreDrawTimeout=Runnable{if(awaitingInitialConfig){releaseInitialPreDraw();content.invalidate()}}
    internal lateinit var content: FrameLayout
    internal lateinit var feedback: TextView
    internal var activeDialog: Dialog? = null
    internal val dialogs=mutableSetOf<Dialog>()
    internal fun track(dialog:Dialog){dialogs.add(dialog);dialog.setOnDismissListener{dialogs.remove(dialog)}}
    internal var page="运行状态"
    internal var config=JSONObject()
    internal var status=JSONObject()
    // Home
    internal var homeBody:LinearLayout?=null
    internal var homeSignature=""
    /** Value and grade labels of the signal and speed cells, patched in place as they fluctuate. */
    internal var liveMetrics:List<Pair<TextView,TextView?>> = emptyList()
    internal var countdown:TextView?=null
    internal var countdownAt=0L
    // Settings
    internal var scroller:ScrollView?=null
    internal var restoreScroll=0
    internal var saving=false
    /** The config sent by the running save_config, so later edits can build on it. */
    internal var inFlight:JSONObject?=null
    internal var pendingRefresh=false
    internal val pending=mutableListOf<(JSONObject)->Unit>()
    internal val debounces=mutableMapOf<String,Runnable>()
    internal var nearbyCard:LinearLayout?=null
    internal var nearby:List<JSONObject>?=null
    internal var scanning=false
    internal var scanError=""
    internal var wifiForm:WifiForm?=null
    internal var updateCard:LinearLayout?=null
    internal var updateState=JSONObject()
    internal var updateMessage=""
    internal var updateBusy=false
    internal var release:JSONObject?=null
    // Logs
    internal var emptyLogs:TextView?=null
    internal var logStatus:TextView?=null
    internal var logChips:LinearLayout?=null
    internal var exportPanel:LinearLayout?=null
    internal var exportFiltered=false
    internal var exportJson=false
    internal var logAdapter:LogAdapter?=null
    internal var cursor:String?=null
    internal var nextCursor:String?=null
    internal val cursors=mutableListOf<String?>()
    internal var logQuery=JSONObject()
    internal var logGeneration=0
    internal val events=object:IEvents.Stub(){
        override fun changed(snapshot:String){
            runOnUiThread{
                if(visible){
                    val next=JSONObject(snapshot)
                    val refresh=page=="日志" && cursor==null && next.optLong("logRevision")!=status.optLong("logRevision")
                    status=next;updateStatus()
                    if(refresh){handler.removeCallbacks(refreshLogs);handler.postDelayed(refreshLogs,150)}
                }
            }
        }
    }
    internal val refreshLogs=Runnable{if(visible && page=="日志" && cursor==null)loadLogs()}
    internal val tick=object:Runnable{override fun run(){val label=countdown ?: return;val left=countdownAt-System.currentTimeMillis();label.text="剩余 ${maxOf(0L,(left+999)/1000)} 秒后重试";if(left>0)handler.postDelayed(this,1000)}}
    internal val pollUpdate=object:Runnable{override fun run(){
        if(!visible||page!="设置")return
        call("update_state",silent=true){updateState=it as JSONObject;renderUpdate();if(updateState.str("state")=="downloading"){handler.removeCallbacks(this);handler.postDelayed(this,1000)}}
    }}
    /** 配置请求迟迟不回来时，不能让前台服务一直不启动。 */
    internal val foregroundFallback=Runnable{if(visible)afterFirstFrame()}
    internal val connection=object:ServiceConnection{
        override fun onServiceConnected(name:ComponentName,binder:IBinder){
            remote=INetwork.Stub.asInterface(binder)
            if(visible){
                // 配置请求迟迟不回来时没有首帧可等，用超时兜底恢复前台服务，
                // 否则一次临时的 Binder 失败会让自动认证在界面打开后仍然停止。
                handler.postDelayed(foregroundFallback,5000)
                call("config",urgent=!fullyDrawn,failed={releaseInitialPreDraw()}){
                    config=it as JSONObject
                    render()
                    releaseInitialPreDraw()
                    if(!fullyDrawn){fullyDrawn=true;markFullyDrawn()}
                    else afterFirstFrame()
                }
            }
        }
        override fun onServiceDisconnected(name:ComponentName){releaseInitialPreDraw();remote=null;feedback.text="后台连接已断开，请重新打开应用"}
    }
    override fun onCreate(state:Bundle?){
        setTheme(if(darkMode)R.style.NetMateDark else R.style.NetMateLight);super.onCreate(state);page=state?.getString("page") ?: "运行状态";setContentView(R.layout.activity_main)
        content=findViewById(R.id.content);feedback=findViewById(R.id.feedback)
        feedback.visibility=View.GONE
        feedback.doAfterTextChanged{feedback.visibility=if(it.isNullOrEmpty())View.GONE else View.VISIBLE}
        val root=findViewById<View>(R.id.root)
        val toggle=findViewById<DayNightToggle>(R.id.appearance_toggle)
        toggle.setOnClickListener{
            darkMode=!darkMode;appearance.dark=darkMode
            getSharedPreferences("netmate_native_ui_v1",MODE_PRIVATE).edit().putString("theme",if(darkMode)"dark"else"light").apply()
            theme.applyStyle(if(darkMode)R.style.NetMateDark else R.style.NetMateLight,true)
            applyAppearance(animate=true)
        }
        applyAppearance()
        root.setOnApplyWindowInsetsListener{view,insets->val bars=insets.getInsets(WindowInsets.Type.systemBars());val keyboard=insets.getInsets(WindowInsets.Type.ime());view.setPadding(0,0,0,maxOf(0,keyboard.bottom-bars.bottom))
            // The graphite top bar runs under the status bar, as the rail does on the desktop.
            findViewById<View>(R.id.top_bar).setPadding(dp(18),bars.top+dp(14),dp(14),dp(10))
            findViewById<LinearLayout>(R.id.navigation).setPadding(dp(8),dp(6),dp(8),bars.bottom+dp(14));insets}
        navigation()
    }
    override fun onSaveInstanceState(state:Bundle){state.putString("page",page);super.onSaveInstanceState(state)}
    override fun onRequestPermissionsResult(requestCode:Int,permissions:Array<out String>,grantResults:IntArray){super.onRequestPermissionsResult(requestCode,permissions,grantResults);if(visible&&page=="设置")rerender()}
    /** Bottom rail: graphite bar with a white hairline on top; the selected tab is a rail-2 block with a gold icon. */
    /** The page the bottom bar was last built for; theme switches repaint it through its painters. */
    internal var navigationPage:String?=null
    internal fun navigation(){
        val nav=findViewById<LinearLayout>(R.id.navigation)
        if(navigationPage==page&&nav.childCount>0)return
        navigationPage=page;nav.removeAllViews();nav.setTag(R.id.painter,null);nav.themed{background=appearance.tabBar()}
        for((key,title)in listOf("运行状态" to "运行状态","设置" to "配置设置","日志" to "运行日志")){
            val active=page==key
            nav.addView(Button(this).apply{
                text=title;textSize=12f;isAllCaps=false;stateListAnimator=null;minWidth=0;minimumWidth=0;minHeight=0;minimumHeight=dp(56);gravity=Gravity.CENTER
                setPadding(0,dp(6),0,dp(6));compoundDrawablePadding=dp(4);isSelected=active;contentDescription=title
                themed{background=appearance.tab(active);setTextColor(if(active)Color.WHITE else appearance.railText2);typeface=appearance.weight(if(active)600 else 500);setCompoundDrawablesWithIntrinsicBounds(null,appearance.tabIcon(title,active),null,null)}
                setOnClickListener{page=key;render()}
            },LinearLayout.LayoutParams(0,-2,1f).apply{marginStart=dp(4);marginEnd=dp(4)})
        }
    }
    /**
     * 冷启动首帧尚未绘制时，短暂延后首次软件光栅化，等待 `:network` 返回首屏配置。
     * 配合 `bindExecutor` 与 `asyncHandler` 绕过 Traversal Sync Barrier，可把配置渲染合并进
     * 首帧（1 次完整绘制），避免先画空内容再等动画帧和重绘。超时后自动放行，绝不阻塞界面。
     */
    internal fun installInitialPreDraw(){
        if(fullyDrawn||initialPreDraw!=null)return
        awaitingInitialConfig=true
        var deadline=0L
        val listener=object:ViewTreeObserver.OnPreDrawListener{
            override fun onPreDraw():Boolean{
                val now=SystemClock.uptimeMillis()
                if(deadline==0L)deadline=now+1500L
                if(!awaitingInitialConfig||!visible||now>=deadline){
                    releaseInitialPreDraw()
                    return true
                }
                return false
            }
        }
        initialPreDraw=listener
        content.viewTreeObserver.addOnPreDrawListener(listener)
        asyncHandler.postDelayed(initialPreDrawTimeout,1500L)
    }
    internal fun releaseInitialPreDraw(){
        awaitingInitialConfig=false
        asyncHandler.removeCallbacks(initialPreDrawTimeout)
        val listener=initialPreDraw ?: return
        initialPreDraw=null
        val observer=content.viewTreeObserver
        if(observer.isAlive)observer.removeOnPreDrawListener(listener)
    }
    internal fun markFullyDrawn(){
        val listener=object:ViewTreeObserver.OnDrawListener{
            var sent=false
            override fun onDraw(){
                if(sent)return
                sent=true
                // 等这一帧真正绘制完再上报 reportFullyDrawn；通过 asyncHandler 投递，
                // 避免紧随其后的动画帧 sync barrier 把上报延迟到下一帧。
                // 快照订阅和前台服务留在普通 handler 之后执行，不挡住首帧收尾。
                asyncHandler.post{
                    val observer=content.viewTreeObserver
                    if(observer.isAlive)observer.removeOnDrawListener(this)
                    if(visible){reportFullyDrawn();handler.post{if(visible)afterFirstFrame()}}
                }
            }
        }
        content.viewTreeObserver.addOnDrawListener(listener);content.invalidate()
    }
    // `startForegroundService()` 是同步 Binder 调用，系统在应用 attach 期间会持有
    // ActivityManager 锁；在首帧之前调用会被阻塞一秒以上。这里只绑定配置服务，
    // 前台服务改由 afterFirstFrame() 在首帧之后启动。
    override fun onStart(){
        super.onStart();visible=true;generation++;foregroundStarted=false;updateChecked=false
        if(!fullyDrawn)installInitialPreDraw()
        bound=bindService(Intent(this,NetworkService::class.java),Context.BIND_AUTO_CREATE,bindExecutor,connection)
        if(!bound)releaseInitialPreDraw()
    }
    /**
     * 首帧之后才执行这些工作：
     * - 订阅状态快照：收集快照需要多次系统服务 Binder 调用；
     * - 检查应用更新：避免冷启动首帧前发起网络请求与额外线程竞争；
     * - 启动前台服务：保证认证、网络监听和心跳在界面退到后台后继续运行。
     *
     * 首帧完成或配置超时都会调用，foregroundStarted 保证每次进入前台只启动一次；
     * 后台服务自身也会在已运行时忽略重复的 START 请求。
     */
    internal fun checkAutoUpdate(){
        if(updateChecked||!visible)return
        if(config.optBoolean("autoUpdate",true)&&BuildConfig.UPDATE_ENDPOINT.isNotEmpty()){
            updateChecked=true
            call("update_check",silent=true){val latest=it as JSONObject;if(latest.has("version")){release=latest;updateMessage="新版本 ${latest.str("version")} 可用";renderUpdate()}}
        }
    }
    internal fun afterFirstFrame(){
        if(!visible)return
        handler.removeCallbacks(foregroundFallback)
        if(fullyDrawn)checkAutoUpdate()
        if(foregroundStarted)return
        foregroundStarted=true
        remote?.subscribe(events)
        try{startForegroundService(Intent(this,BackgroundService::class.java).setAction(BackgroundService.ACTION_START))}
        catch(e:Exception){foregroundStarted=false;feedback.text="后台服务未启动：${e.message}"}
    }
    override fun onStop(){
        // The toggle only animates during a switch; a switch still running ends at its final frame.
        findViewById<DayNightToggle>(R.id.appearance_toggle).stop()
        dialogs.toList().forEach{it.dismiss()};dialogs.clear();activeDialog?.dismiss();activeDialog=null
        // Debounced number edits and edits queued behind a running save are sent before the
        // connection goes away; the service applies them even though no reply is shown.
        debounces.values.toList().forEach{handler.removeCallbacks(it);it.run()};debounces.clear()
        flushOnLeave()
        releaseInitialPreDraw()
        visible=false;generation++;foregroundStarted=false;handler.removeCallbacksAndMessages(null);asyncHandler.removeCallbacksAndMessages(null)
        runCatching{remote?.unsubscribe(events)};if(bound)unbindService(connection);bound=false;remote=null
        clearPage();saving=false;inFlight=null;pending.clear();pendingRefresh=false;debounces.clear();scanning=false;updateBusy=false
        logAdapter?.items=emptyList();logAdapter=null;config=JSONObject();status=JSONObject();content.removeAllViews();super.onStop()
    }
    internal fun call(op:String,args:JSONObject=JSONObject(),silent:Boolean=false,urgent:Boolean=false,failed:(String)->Unit={},done:(Any)->Unit={}){
        val service=remote ?: return
        val token=generation
        val dispatch:(Runnable)->Unit=if(urgent) asyncHandler::post else ::runOnUiThread
        service.request(JSONObject().put("version",1).put("op",op).put("args",args).toString(),object:IResult.Stub(){
            override fun complete(response:String){
                dispatch(Runnable{
                    if(!visible||token!=generation)return@Runnable
                    val reply=JSONObject(response)
                    if(reply.has("error")){
                        val message=reply.optString("error")
                        if(!silent)feedback.text=message
                        failed(message)
                    }else{
                        if(!silent)feedback.text=""
                        done(reply.opt("result") ?: JSONObject.NULL)
                        if(op=="login"||op=="logout")call("config",silent=true){config=it as JSONObject;updateStatus()}
                    }
                })
            }
        })
    }
    // ---- Shared view helpers (GlassView, text styles, buttons and inputs of the RN pages) ----
    internal fun dp(value:Int)=appearance.dp(value)
    internal fun JSONObject.str(key:String):String=if(isNull(key))"" else optString(key)
    internal fun JSONArray?.strings():List<String> = if(this==null) emptyList() else (0 until length()).map{getString(it)}
    /** Stores a painter on the view and runs it; a theme switch re-runs every painter in place. */
    internal fun <T:View> T.themed(paint:T.()->Unit):T{val previous=getTag(R.id.painter) as? Runnable;setTag(R.id.painter,Runnable{previous?.run();paint()});paint();return this}
    internal fun repaint(view:View){(view.getTag(R.id.painter) as? Runnable)?.run();if(view is ViewGroup)for(i in 0 until view.childCount)repaint(view.getChildAt(i))}
    internal fun applyAppearance(animate:Boolean=false){
        // The window draws the page ground; a root background of the same colour would make the
        // software renderer fill the whole screen twice per frame.
        val root=findViewById<View>(R.id.root);root.background=null;window.setBackgroundDrawable(appearance.background())
        // Both bars are graphite rails in either theme, so the status and navigation bar icons stay light.
        val flags=WindowInsetsController.APPEARANCE_LIGHT_STATUS_BARS or WindowInsetsController.APPEARANCE_LIGHT_NAVIGATION_BARS
        window.insetsController?.setSystemBarsAppearance(0,flags)
        findViewById<View>(R.id.top_bar).background=appearance.topBar()
        // .brand: the small gold-chip card, the name and 天津科技大学校园网 under it.
        findViewById<TextView>(R.id.brand).apply{
            val name="NetMate";val sub="天津科技大学校园网"
            text=android.text.SpannableStringBuilder("$name\n$sub").apply{
                val flags=android.text.Spanned.SPAN_EXCLUSIVE_EXCLUSIVE
                setSpan(android.text.style.RelativeSizeSpan(11.5f/18f),name.length+1,length,flags)
                setSpan(android.text.style.ForegroundColorSpan(appearance.railText2),name.length+1,length,flags)
                setSpan(android.text.style.TypefaceSpan(appearance.weight(400)),name.length+1,length,flags)
            }
            setTextColor(appearance.railText);typeface=appearance.weight(700);setLineSpacing(0f,1.05f)
            setCompoundDrawablesRelativeWithIntrinsicBounds(appearance.brand(),null,null,null)
        }
        val toggle=findViewById<DayNightToggle>(R.id.appearance_toggle)
        toggle.setNight(darkMode,animate);toggle.contentDescription=if(darkMode)"切换至白天模式"else"切换至黑夜模式"
        findViewById<TextView>(R.id.page_title).setTextColor(appearance.text);feedback.setTextColor(appearance.secondary)
        repaint(root);logAdapter?.notifyDataSetChanged()
    }
    internal fun LinearLayout.box(vertical:Boolean=true,params:LinearLayout.LayoutParams=LinearLayout.LayoutParams(-1,-2)):LinearLayout{val child=LinearLayout(this@MainActivity).apply{orientation=if(vertical)LinearLayout.VERTICAL else LinearLayout.HORIZONTAL;if(!vertical)gravity=Gravity.CENTER_VERTICAL};addView(child,params);return child}
    internal fun LinearLayout.text(value:CharSequence,size:Float=15f,weight:Int=400,color:()->Int={appearance.text}):TextView{
        val view=TextView(this@MainActivity).apply{text=value;textSize=size;typeface=appearance.weight(weight);themed{setTextColor(color())}}
        addView(view,LinearLayout.LayoutParams(if(orientation==LinearLayout.HORIZONTAL)-2 else -1,-2));return view
    }
    internal fun LinearLayout.secondary(value:CharSequence,size:Float=12f)=text(value,size){appearance.secondary}
    internal fun margins(top:Int=0,bottom:Int=0,start:Int=0,end:Int=0,width:Int=-1)=LinearLayout.LayoutParams(width,-2).apply{topMargin=dp(top);bottomMargin=dp(bottom);marginStart=dp(start);marginEnd=dp(end)}
    /**
     * A section (.sec): the title (13sp/600, 0.06em) over a 1.5dp ink rule, with an optional trailing view in [header];
     * rows below it are split by hairlines instead of sitting in a card.
     */
    internal fun section(parent:LinearLayout,title:String?):LinearLayout{
        val box=parent.box(params=margins(bottom=24))
        if(title!=null)sectionHead(box,title)
        return box
    }
    internal fun sectionHead(box:LinearLayout,title:String):LinearLayout{
        val head=box.box(false).apply{minimumHeight=dp(34);setPadding(0,0,0,dp(6));gravity=Gravity.BOTTOM;themed{background=appearance.rule()}}
        head.text(title,13f,600).apply{letterSpacing=.06f;layoutParams=LinearLayout.LayoutParams(0,-2,1f)}
        return head
    }
    /** The section header row of [box], for adding trailing views. */
    internal fun header(box:LinearLayout)=box.getChildAt(0) as LinearLayout
    /** Section body copy (.sec-note): secondary text over a hairline. */
    internal fun LinearLayout.sectionNote(value:String)=secondary(value,12.5f).apply{setPadding(0,dp(10),0,dp(10));themed{background=appearance.bottomLine()}}
    internal fun LinearLayout.subHeader(value:String)=text(value,13f,600).apply{letterSpacing=.06f;layoutParams=margins(top=16,bottom=10)}
    internal class Look(val radius:Float,val fill:Int,val stroke:Int?,val color:Int)
    /** button variants: 34dp, radius 8, field fill with a line border; primary is ink (night: gold), danger has bad text. */
    internal fun look(tone:Tone)=when(tone){
        Tone.Primary,Tone.Pill->Look(8f,appearance.primary,null,appearance.onPrimary)
        Tone.Danger,Tone.Delete,Tone.OutlineDanger->Look(8f,appearance.fieldFill,appearance.line,appearance.danger)
        Tone.Muted->Look(8f,Color.TRANSPARENT,null,appearance.secondary)
        Tone.Tinted->Look(8f,appearance.fieldFill,appearance.gold,appearance.goldText)
        Tone.Plain,Tone.Outline->Look(8f,appearance.fieldFill,appearance.line,appearance.text)
        Tone.Link->Look(8f,Color.TRANSPARENT,null,appearance.goldText)
    }
    internal fun paintButton(button:TextView,tone:Tone){
        val look=look(tone);button.alpha=if(button.isEnabled||tone==Tone.Muted)1f else .55f
        button.background=appearance.pressable(appearance.rounded(look.radius,look.fill,look.stroke),look.radius);button.setTextColor(look.color)
    }
    internal fun LinearLayout.button(label:String,tone:Tone=Tone.Primary,params:LinearLayout.LayoutParams?=null,action:()->Unit):Button{
        val view=Button(this@MainActivity).apply{
            val large=tone in listOf(Tone.Primary,Tone.Danger)
            text=label;isAllCaps=false;stateListAnimator=null;minWidth=0;minimumWidth=0;minHeight=0;minimumHeight=dp(if(large)40 else 34)
            textSize=13.5f;typeface=appearance.weight(500)
            setPadding(dp(15),dp(6),dp(15),dp(6))
            themed{paintButton(this,tone)};setOnClickListener{action()}
        }
        addView(view,params ?: if(orientation==LinearLayout.HORIZONTAL)LinearLayout.LayoutParams(-2,-2).apply{marginStart=dp(8)} else margins(top=10))
        return view
    }
    internal fun Button.enable(value:Boolean,tone:Tone){isEnabled=value;paintButton(this,tone)}
    internal fun LinearLayout.label(value:String)=text(value,12.5f,500){appearance.secondary}.apply{layoutParams=margins(bottom=6)}
    /** entry: field fill, 1dp line border, radius 8; focus turns the border gold. contentDescription keeps it addressable. */
    internal fun LinearLayout.input(label:String?,value:String="",hint:String=label.orEmpty(),password:Boolean=false,numeric:Boolean=false,description:String=label ?: hint,radius:Float=8f,params:LinearLayout.LayoutParams?=null):EditText{
        if(label!=null)this.label(label)
        val field=EditText(this@MainActivity).apply{
            setText(value);this.hint=hint;contentDescription=description;textSize=14f;isSingleLine=true;setPadding(dp(12),dp(8),dp(12),dp(8));minHeight=dp(40)
            inputType=if(password)InputType.TYPE_CLASS_TEXT or InputType.TYPE_TEXT_VARIATION_PASSWORD else if(numeric)InputType.TYPE_CLASS_NUMBER else InputType.TYPE_CLASS_TEXT
            themed{setTextColor(appearance.text);setHintTextColor(appearance.secondary);background=appearance.input(radius)}
        }
        addView(field,params ?: margins(bottom=16));return field
    }
    /** switch: line track, ok-green when on; the thumb is white. */
    internal fun Switch.tint(){themed{
        thumbTintList=ColorStateList.valueOf(Color.WHITE)
        trackTintList=ColorStateList(arrayOf(intArrayOf(android.R.attr.state_checked),intArrayOf()),intArrayOf(appearance.success,appearance.line))
    }}
    /** .set row: label 14/500, optional 12.5sp description, switch on the right, hairline below. */
    internal fun LinearLayout.switchRow(label:String,description:String?,value:Boolean,last:Boolean=false,changed:(Boolean)->Unit):Switch{
        val row=box(false).apply{setPadding(0,dp(10),0,dp(10));minimumHeight=dp(52);themed{background=appearance.bottomLine()}}
        val texts=row.box(params=LinearLayout.LayoutParams(0,-2,1f).apply{marginEnd=dp(16)})
        texts.text(label,14f,500);if(description!=null)texts.secondary(description,12.5f).apply{layoutParams=margins(top=2)}
        val toggle=Switch(this@MainActivity).apply{isChecked=value;contentDescription=label;tint();setOnCheckedChangeListener{_,on->changed(on)}}
        row.addView(toggle,LinearLayout.LayoutParams(-2,-2));return toggle
    }
    /** .badge: outline tag, 20dp high, radius 4, 11.5sp text-2; the campus-auth variant is gold. */
    internal fun badge(parent:LinearLayout,value:String,auth:Boolean):TextView=parent.text(value,11.5f,400){if(auth)appearance.goldText else appearance.secondary}.apply{
        setPadding(dp(7),0,dp(7),0);minHeight=dp(20);gravity=Gravity.CENTER;maxLines=1;layoutParams=LinearLayout.LayoutParams(-2,-2).apply{marginStart=dp(6)}
        themed{background=appearance.badge(auth)}
    }
    internal fun selected(action:(Int)->Unit)=object:AdapterView.OnItemSelectedListener{
        override fun onItemSelected(parent:AdapterView<*>?,view:View?,position:Int,id:Long){action(position)}
        override fun onNothingSelected(parent:AdapterView<*>?){}
    }
    /**
     * PORT-SPEC §6 dropdown: the face looks like an input with a chevron; while the popup is open the stroke turns accent
     * and the chevron points up. The popup is a surface with radius 11 and 34dp rows; the selected row is accent with a check.
     * The platform Spinner keeps keyboard navigation and flips the popup upwards when there is no room below.
     */
    internal inner class Dropdown(options:List<String>,description:String):Spinner(this@MainActivity,null,android.R.attr.spinnerStyle,Spinner.MODE_DROPDOWN){
        private var expanded=false
        init{
            contentDescription=description;minimumHeight=dp(34);dropDownVerticalOffset=dp(6)
            adapter=object:ArrayAdapter<String>(this@MainActivity,0,options){
                override fun getView(position:Int,convertView:View?,parent:ViewGroup):View=((convertView as? TextView) ?: TextView(this@MainActivity)).apply{
                    text=getItem(position);textSize=14f;typeface=appearance.weight(500);maxLines=1;ellipsize=android.text.TextUtils.TruncateAt.END
                    gravity=Gravity.CENTER_VERTICAL or Gravity.START;minHeight=dp(34);setPadding(dp(12),0,dp(34),0);setTextColor(appearance.text)
                }
                override fun getDropDownView(position:Int,convertView:View?,parent:ViewGroup):View=((convertView as? TextView) ?: TextView(this@MainActivity)).apply{
                    val chosen=position==selectedItemPosition
                    text=getItem(position);textSize=13.5f;maxLines=1;gravity=Gravity.CENTER_VERTICAL;minHeight=dp(34);setPadding(dp(10),0,dp(12),0);compoundDrawablePadding=dp(8)
                    typeface=appearance.weight(if(chosen)600 else 400);setTextColor(if(chosen)appearance.goldText else appearance.text)
                    setCompoundDrawablesRelativeWithIntrinsicBounds(appearance.icon("check",if(chosen)appearance.goldText else Color.TRANSPARENT,14),null,null,null)
                    background=appearance.pressable(appearance.rounded(6f,Color.TRANSPARENT),6f)
                }
            }
            themed{paintFace()}
        }
        private fun paintFace(){background=appearance.dropdown(expanded);setPopupBackgroundDrawable(appearance.popup());(adapter as? ArrayAdapter<*>)?.notifyDataSetChanged()}
        override fun performClick():Boolean{expanded=true;paintFace();return super.performClick()}
        /** The popup takes window focus while it is open; focus coming back means it closed. */
        override fun onWindowFocusChanged(hasWindowFocus:Boolean){super.onWindowFocusChanged(hasWindowFocus);if(hasWindowFocus&&expanded){expanded=false;paintFace()}}
    }
    internal fun clearPage(){
        homeBody=null;homeSignature="";liveMetrics=emptyList();countdown=null;scroller=null;nearbyCard=null;wifiForm=null;updateCard=null
        emptyLogs=null;logStatus=null;logChips=null;exportPanel=null;handler.removeCallbacks(tick);handler.removeCallbacks(pollUpdate)
    }
    internal fun column(scroll:Boolean=true):LinearLayout{
        content.removeAllViews();clearPage()
        val box=LinearLayout(this).apply{orientation=LinearLayout.VERTICAL;setPadding(0,0,0,dp(if(scroll)24 else 0))}
        if(scroll){val view=ScrollView(this).apply{isVerticalScrollBarEnabled=false;clipToPadding=false;addView(box)};scroller=view;content.addView(view)}else content.addView(box)
        return box
    }
    internal fun array(field:String)=config.optJSONArray(field) ?: JSONArray()
    internal fun items(field:String)=(0 until array(field).length()).map{array(field).getJSONObject(it)}
    /** 根据当前页面重建内容区；结构变化时保留滚动位置。 */
    internal fun render(){
        if(!visible)return
        if(page !in listOf("运行状态","设置","日志"))page="设置"
        navigation();findViewById<TextView>(R.id.page_title).text=when(page){"日志"->"运行日志";"设置"->"配置设置";else->page}
        when(page){"运行状态"->home();"日志"->logs();else->settings()}
    }
    /** Rebuilds the current page without losing the scroll position. */
    internal fun rerender(){restoreScroll=scroller?.scrollY ?: 0;render();val target=restoreScroll;scroller?.post{scroller?.scrollTo(0,target)}}
    internal fun LinearLayout.ispPicker(selected:String):Spinner{
        label("运营商")
        val picker=Dropdown(ispLabels,"运营商").apply{setSelection(ispValues.indexOf(selected).coerceAtLeast(0))}
        addView(picker,LinearLayout.LayoutParams(-1,dp(40)).apply{bottomMargin=dp(16)});return picker
    }
    /** AccountsCard.tsx: account rows with a mini card face (gold chip on the account in use), 使用 / 编辑 / 删除, then the add form. */
    internal fun LinearLayout.logButton(label:String,active:()->Boolean={false},params:LinearLayout.LayoutParams=LinearLayout.LayoutParams(-2,dp(34)).apply{marginEnd=dp(6)},action:()->Unit):Button{
        val view=Button(this@MainActivity).apply{
            text=label;isAllCaps=false;stateListAnimator=null;minWidth=0;minimumWidth=0;minHeight=0;minimumHeight=dp(34);textSize=13f;setPadding(dp(12),0,dp(12),0);contentDescription=label;gravity=Gravity.CENTER
            themed{val on=active();isSelected=on;typeface=appearance.weight(if(on)600 else 500);alpha=if(isEnabled)1f else .5f
                setTextColor(if(on)appearance.goldText else appearance.text)
                background=appearance.pressable(appearance.rounded(8f,appearance.fieldFill,if(on)appearance.gold else appearance.line),8f)}
            setOnClickListener{action()}
        }
        addView(view,params);return view
    }
    /** One .seg button (log-filter): 12.5sp text-2 on transparent; the checked level is the ground colour on ink. */
    internal fun LinearLayout.segment(label:String,active:()->Boolean,action:()->Unit):Button{
        val view=Button(this@MainActivity).apply{
            text=label;isAllCaps=false;stateListAnimator=null;minWidth=0;minimumWidth=0;minHeight=0;minimumHeight=dp(30);textSize=12.5f;setPadding(dp(11),0,dp(11),0);contentDescription=label;gravity=Gravity.CENTER
            themed{val on=active();isSelected=on;typeface=appearance.weight(if(on)600 else 400);setTextColor(if(on)appearance.background else appearance.secondary);background=appearance.segment(on)}
            setOnClickListener{action()}
        }
        addView(view,LinearLayout.LayoutParams(-2,dp(30)));return view
    }
    internal inner class LogAdapter:RecyclerView.Adapter<LogHolder>(){
        var items=emptyList<JSONObject>()
        private val dateFormat=java.text.DateFormat.getDateTimeInstance(java.text.DateFormat.SHORT,java.text.DateFormat.MEDIUM)
        override fun getItemCount()=items.size
        override fun onCreateViewHolder(parent:ViewGroup,kind:Int):LogHolder{
            // .log-row: mono time and source in text-2, the level word in its colour, the message below; hairline under each row.
            val row=LinearLayout(this@MainActivity).apply{orientation=LinearLayout.VERTICAL;minimumHeight=dp(64);setPadding(0,dp(8),0,dp(8));layoutParams=RecyclerView.LayoutParams(-1,-2)}
            val meta=row.box(false,margins(bottom=4))
            val time=meta.text("",12f).apply{typeface=Typeface.MONOSPACE;fontFeatureSettings="tnum";maxLines=1}
            val level=meta.text("",12f,700).apply{maxLines=1;layoutParams=LinearLayout.LayoutParams(-2,-2).apply{marginStart=dp(10);marginEnd=dp(10)}}
            val source=meta.text("",12f).apply{typeface=Typeface.MONOSPACE;layoutParams=LinearLayout.LayoutParams(0,-2,1f);maxLines=1;ellipsize=android.text.TextUtils.TruncateAt.END}
            val message=row.text("",13.5f).apply{setLineSpacing(dp(3).toFloat(),1f);maxLines=3;ellipsize=android.text.TextUtils.TruncateAt.END}
            return LogHolder(row,time,level,source,message).also{holder->row.setOnClickListener{holder.entry?.let(::showDetails)}}
        }
        private fun showDetails(entry:JSONObject){
            val details=entry.toString(2)
            AlertDialog.Builder(this@MainActivity).setTitle("日志详情").setMessage(details).setPositiveButton("复制"){_,_->
                getSystemService(ClipboardManager::class.java).setPrimaryClip(ClipData.newPlainText("NetMate 日志",details));feedback.text="已复制"
            }.setNegativeButton("关闭",null).show().also(::track)
        }
        override fun onBindViewHolder(holder:LogHolder,position:Int){
            val entry=items[position];val level=entry.optString("level");holder.entry=entry
            // The row ground depends on the theme only; a theme switch rebinds every row.
            if(holder.dark!=appearance.dark){holder.dark=appearance.dark;holder.row.background=appearance.pressable(appearance.bottomLine(),0f,appearance.alpha(appearance.text,0x14))}
            holder.time.setTextColor(appearance.secondary);holder.source.setTextColor(appearance.secondary);holder.message.setTextColor(appearance.text)
            holder.time.text=dateFormat.format(java.util.Date(entry.optLong("timestamp")))
            holder.level.text=logLevels.firstOrNull{it.first==level}?.second ?: level;holder.level.setTextColor(levelColor(level));holder.level.typeface=appearance.weight(if(level=="debug")400 else 700)
            holder.source.text=entry.str("source").ifBlank{"应用"};holder.message.text=entry.optString("message")
            holder.row.contentDescription="${holder.level.text}，${holder.source.text}，${holder.message.text}"
        }
    }
    internal class LogHolder(val row:LinearLayout,val time:TextView,val level:TextView,val source:TextView,val message:TextView):RecyclerView.ViewHolder(row){
        var entry:JSONObject?=null
        /** Theme the row ground was built for; null until the first bind. */
        var dark:Boolean?=null
    }
}
