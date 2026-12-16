package com.netmate.app
import android.app.AlertDialog
import android.content.Intent
import android.view.Gravity
import android.view.View
import android.view.inputmethod.EditorInfo
import android.widget.*
import androidx.core.content.FileProvider
import androidx.recyclerview.widget.LinearLayoutManager
import androidx.recyclerview.widget.RecyclerView
import org.json.JSONObject
import java.io.File

internal val logLevels = listOf("all" to "全部", "info" to "信息", "success" to "成功", "warn" to "警告", "error" to "错误", "debug" to "调试")

/** MainActivity 运行日志页：级别与筛选、分页工具栏、导出与清空。 */
internal fun MainActivity.levelColor(level:String)=when(level){
    "success"->appearance.success
    "warn"->appearance.warning
    "error"->appearance.danger
    "info","debug"->appearance.secondary
    else->appearance.text
}
/** Logs toolbar button: 34dp, field fill, 1dp line border, radius 8, 13sp; active uses the gold border and text. */
internal fun MainActivity.scrollingRow(parent:LinearLayout,params:LinearLayout.LayoutParams):LinearLayout{
    val row=LinearLayout(this).apply{orientation=LinearLayout.HORIZONTAL;gravity=Gravity.CENTER_VERTICAL}
    parent.addView(HorizontalScrollView(this).apply{isHorizontalScrollBarEnabled=false;addView(row)},params);return row
}
// MARK: 日志页

internal fun MainActivity.logs(){
    val root=column(false)
    val heading=root.box(false,margins(bottom=12))
    heading.secondary("保留最近 7 天，点按记录查看详情",13f).apply{layoutParams=LinearLayout.LayoutParams(0,-2,1f).apply{marginEnd=dp(12)}}
    val workspace = root.box(params = LinearLayout.LayoutParams(-1, 0, 1f).apply { bottomMargin = dp(8) }).apply {
        setPadding(dp(10), dp(8), dp(10), dp(6))
        themed { background = appearance.rounded(12f, appearance.background, appearance.line) }
    }
    // Search and filter share one 34dp height and are centred vertically, as in the Linux toolbar.
    val toolbar=workspace.box(false).apply{gravity=Gravity.CENTER_VERTICAL;setPadding(0,dp(4),0,dp(10))}
    val keyword=EditText(this).apply{
        setText(logQuery.str("keyword"));hint="搜索消息或详情";contentDescription="搜索全部保留历史";textSize=13f;isSingleLine=true;setPadding(dp(12),0,dp(12),0);imeOptions=EditorInfo.IME_ACTION_SEARCH
        compoundDrawablePadding=dp(8)
        themed{setTextColor(appearance.text);setHintTextColor(appearance.secondary);background=appearance.input();setCompoundDrawablesRelativeWithIntrinsicBounds(appearance.icon("search",appearance.secondary,16),null,null,null)}
        setOnEditorActionListener{view,_,_->logQuery.put("keyword",view.text.toString());cursor=null;cursors.clear();loadLogs();true}
    }
    toolbar.addView(keyword,LinearLayout.LayoutParams(0,dp(34),1f).apply{marginEnd=dp(8)})
    toolbar.logButton("筛选",{logQuery.str("source").isNotBlank()||logQuery.has("startTime")},LinearLayout.LayoutParams(-2,dp(34))){logFilters(keyword.text.toString())}
    heading.logButton("刷新",params=LinearLayout.LayoutParams(-2,dp(34))) {
        logQuery.put("keyword",keyword.text.toString())
        cursor=null;cursors.clear();loadLogs()
    }.apply { contentDescription="搜索 / 刷新" }
    // .seg: the level filter as one segmented control; it scrolls sideways when the screen is narrow.
    val chips=scrollingRow(workspace,margins()).apply{themed{background=appearance.seg()}}
    (chips.parent as View).layoutParams=LinearLayout.LayoutParams(-2,-2)
    for((level,label)in logLevels)chips.segment(label,{logQuery.optString("level","all")==level}){logQuery.put("level",level).put("keyword",keyword.text.toString());cursor=null;cursors.clear();repaint(chips);loadLogs()}
    val frame = FrameLayout(this).apply { themed { background = appearance.inkTop() } }
    workspace.addView(frame, LinearLayout.LayoutParams(-1, 0, 1f).apply { topMargin = dp(8) })
    val list = RecyclerView(this).apply {
        layoutManager = LinearLayoutManager(this@logs)
        isVerticalScrollBarEnabled = false
        setItemViewCacheSize(2)
    }
    logAdapter = LogAdapter()
    list.adapter = logAdapter
    frame.addView(list, FrameLayout.LayoutParams(-1, -1))
    emptyLogs = TextView(this).apply {
        text = "正在读取日志…"
        textSize = 14f
        gravity = Gravity.CENTER
        setPadding(dp(16), dp(8), dp(16), dp(8))
        themed { setTextColor(appearance.secondary) }
        accessibilityLiveRegion = View.ACCESSIBILITY_LIVE_REGION_POLITE
    }.also { frame.addView(it, FrameLayout.LayoutParams(-1, -2, Gravity.CENTER)) }

    val pager = workspace.box(false).apply { setPadding(0, dp(8), 0, dp(4)) }
    logStatus = pager.text("正在读取日志…", 11f) { appearance.secondary }.apply {
        layoutParams = LinearLayout.LayoutParams(0, -2, 1f)
        isSingleLine = true
        ellipsize = android.text.TextUtils.TruncateAt.END
        accessibilityLiveRegion = View.ACCESSIBILITY_LIVE_REGION_POLITE
    }
    previousLogs = pager.logButton("上一页") {
        if (cursors.isNotEmpty()) {
            cursor = cursors.removeAt(cursors.lastIndex)
            loadLogs()
        }
    }
    nextLogs = pager.logButton("下一页", params = LinearLayout.LayoutParams(-2, dp(34))) {
        nextCursor?.let {
            cursors.add(cursor)
            cursor = it
            loadLogs()
        }
    }
    // Footer as on Linux: the scope and format dropdowns sit directly in the row with export and clear, all 36dp and
    // vertically centred. At the bottom of the screen the dropdown popup opens upwards.
    val panel=workspace.box(false).apply{gravity=Gravity.CENTER_VERTICAL;setPadding(0,dp(10),0,dp(4));themed{background=appearance.topLine()}}
    panel.addView(Dropdown(listOf("全部保留日志","当前筛选结果"),"导出范围").apply{setSelection(if(exportFiltered)1 else 0);onItemSelectedListener=selected{exportFiltered=it==1}},LinearLayout.LayoutParams(0,dp(34),1f).apply{marginEnd=dp(6)})
    panel.addView(Dropdown(listOf("可读文本 LOG","结构化 JSON"),"格式").apply{setSelection(if(exportJson)1 else 0);onItemSelectedListener=selected{exportJson=it==1}},LinearLayout.LayoutParams(0,dp(34),1f).apply{marginEnd=dp(6)})
    panel.logButton("导出",{true}){exportLogs()}.apply{contentDescription="导出日志"}
    panel.logButton("清空",params=LinearLayout.LayoutParams(-2,dp(34))){clearLogs()}.apply{contentDescription="清空日志";themed{setTextColor(appearance.danger)}}
    loadLogs()
}
internal fun MainActivity.logFilters(keyword: String){
    val options=dialogBox()
    // No caption labels, as on Linux; the hint and content description still name each field.
    val source=options.input(null,logQuery.str("source"),"全部来源",description="来源（可留空）")
    val hours=options.input(null,if(logQuery.has("startTime"))((System.currentTimeMillis()-logQuery.optLong("startTime")+1800000)/3600000).coerceIn(1L,168L).toString() else "0","0 = 全部保留历史",numeric=true,description="最近小时（0=全部保留历史）")
    editDialog("筛选全部历史",options,"筛选"){
        val h=hours.text.toString().toIntOrNull() ?: 0;require(h in 0..168){"请输入 0–168 小时"}
        logQuery.put("keyword", keyword).put("source",source.text.toString().trim());if(h>0)logQuery.put("startTime",System.currentTimeMillis()-h*3600000L)else logQuery.remove("startTime")
        cursor=null;cursors.clear()
        render()
    }
}
internal fun MainActivity.exportLogs(){
    val json=exportJson
    call("export_logs",JSONObject().put("format",if(json)"json"else"text").put("query",if(exportFiltered)logQuery else JSONObject())){result->
        val file=File((result as JSONObject).getString("path"));val uri=FileProvider.getUriForFile(this,"$packageName.files",file)
        feedback.text="导出文件已生成，请在系统分享面板中保存或分享"
        startActivity(Intent.createChooser(Intent(Intent.ACTION_SEND).setType(if(json)"application/json"else"text/plain").putExtra(Intent.EXTRA_STREAM,uri).addFlags(Intent.FLAG_GRANT_READ_URI_PERMISSION),"分享日志"))
    }
}
internal fun MainActivity.clearLogs(){AlertDialog.Builder(this).setMessage("清空全部保留日志？").setPositiveButton("清空"){_,_->logGeneration++;call("clear_logs"){cursor=null;cursors.clear();loadLogs()}}.setNegativeButton("取消",null).show().also(::track)}
internal fun MainActivity.loadLogs(){
    val token=++logGeneration
    previousLogs?.isEnabled = false
    nextLogs?.isEnabled = false
    call("logs",JSONObject(logQuery.toString()).put("cursor",cursor).put("limit",200),failed={
        if (page == "日志" && token == logGeneration) {
            emptyLogs?.apply { text = "日志读取失败"; visibility = View.VISIBLE }
            previousLogs?.isEnabled = cursors.isNotEmpty()
        }
    }){result->
        if(page!="日志"||token!=logGeneration)return@call
        val p=result as JSONObject;val a=p.getJSONArray("entries")
        logAdapter?.items=(0 until a.length()).map(a::getJSONObject);logAdapter?.notifyDataSetChanged()
        nextCursor=if(p.optBoolean("hasMore"))p.optString("nextCursor")else null
        val filtered=logQuery.str("keyword").isNotBlank()||logQuery.str("source").isNotBlank()||logQuery.has("startTime")||logQuery.optString("level","all")!="all"
        previousLogs?.isEnabled = cursors.isNotEmpty()
        nextLogs?.isEnabled = !nextCursor.isNullOrEmpty()
        emptyLogs?.visibility = if (a.length() == 0) View.VISIBLE else View.GONE
        emptyLogs?.text = if (filtered) "没有匹配的日志" else "暂无日志记录"
        logStatus?.text="共 ${maxOf(p.optLong("total"),a.length().toLong())} 条，已加载 ${a.length()} 条${if(cursors.isNotEmpty())" · 第 ${cursors.size+1} 页" else ""}"
    }
}
