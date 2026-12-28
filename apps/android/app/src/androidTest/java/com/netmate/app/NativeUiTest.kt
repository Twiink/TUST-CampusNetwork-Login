package com.netmate.app
import android.content.Intent
import androidx.test.ext.junit.runners.AndroidJUnit4
import androidx.test.platform.app.InstrumentationRegistry
import androidx.test.uiautomator.By
import androidx.test.uiautomator.UiDevice
import androidx.test.uiautomator.Until
import androidx.test.uiautomator.UiScrollable
import androidx.test.uiautomator.UiSelector
import androidx.test.runner.lifecycle.ActivityLifecycleMonitorRegistry
import androidx.test.runner.lifecycle.Stage
import org.junit.Assert.assertNotNull
import org.junit.Assert.assertEquals
import org.junit.Assert.assertSame
import org.junit.Assert.assertTrue
import org.junit.Test
import org.junit.runner.RunWith
import java.util.regex.Pattern
@RunWith(AndroidJUnit4::class)
class NativeUiTest {
    @Test fun nativeNavigationReopensAndSettingsAreAccessible() {
        val instrumentation = InstrumentationRegistry.getInstrumentation()
        val context = instrumentation.targetContext
        val device = UiDevice.getInstance(instrumentation)
        for (permission in listOf("android.permission.ACCESS_FINE_LOCATION", "android.permission.ACCESS_COARSE_LOCATION", "android.permission.NEARBY_WIFI_DEVICES", "android.permission.POST_NOTIFICATIONS")) device.executeShellCommand("pm grant ${context.packageName} $permission")
        context.startActivity(Intent(context, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
        // 等待首屏配置渲染完成且窗口可接收输入后再点击切换按钮，避免点击落在启动过渡/未绘制窗口被 InputDispatcher 吞掉。
        assertNotNull(device.wait(Until.findObject(By.desc("网络连接状态")), 10000))
        assertNotNull(device.wait(Until.findObject(By.desc("运行状态")), 10000))
        device.waitForIdle(5000)
        val screenshots=java.io.File(context.getExternalFilesDir(null),"native-visual").apply{mkdirs()}
        for((theme,switch,nextSwitch)in listOf(Triple("light","切换至白天模式","切换至黑夜模式"),Triple("dark","切换至黑夜模式","切换至白天模式"))){
            val toggle=device.wait(Until.findObject(By.desc(switch)),5000)
            assertNotNull(toggle)
            toggle.click()
            assertNotNull(device.wait(Until.findObject(By.desc(nextSwitch)),5000))
            // The home page shows one of the HomeScreen branches, depending on the emulator WiFi.
            for((page,ready)in listOf("运行状态" to Pattern.compile("网络状态|当前 WiFi|未连接 WiFi|正在获取网络状态"),"配置设置" to Pattern.compile("校园网账号"),"运行日志" to Pattern.compile("筛选"),"关于" to Pattern.compile("检查更新"))){
                device.findObject(By.desc(page)).click()
                assertNotNull(device.wait(Until.findObject(By.text(ready)),5000))
                if(page=="运行状态") {
                    // The panorama is intentionally at the bottom of the long home page.
                    // Bring it into the accessibility viewport before asserting it exists.
                    assertTrue(UiScrollable(UiSelector().scrollable(true)).scrollIntoView(UiSelector().description("校园湖畔水彩插画")))
                    assertNotNull(device.wait(Until.findObject(By.desc("校园湖畔水彩插画")),5000))
                }
                assertTrue(device.takeScreenshot(java.io.File(screenshots,"$theme-$page.png")))
            }
        }
        device.findObject(By.desc("配置设置")).click()
        val addAccount = device.wait(Until.findObject(By.text("添加账号")), 5000)
        assertNotNull(addAccount)
        addAccount.click()
        assertNotNull(device.wait(Until.findObject(By.clazz("android.widget.EditText").desc("学号 / 用户名")), 5000))
        device.pressBack()
        assertNotNull(device.wait(Until.findObject(By.text("校园网账号")), 5000))
        // A theme change must keep the Activity/Binder connection and the current page.
        var activity:android.app.Activity?=null
        instrumentation.runOnMainSync{activity=ActivityLifecycleMonitorRegistry.getInstance().getActivitiesInStage(Stage.RESUMED).single()}
        assertTrue(UiScrollable(UiSelector().scrollable(true)).scrollIntoView(UiSelector().description("心跳间隔（秒）")))
        val interval = device.findObject(By.desc("心跳间隔（秒）"))
        assertEquals("android.widget.EditText", interval.className)
        interval.text="47"
        device.findObject(By.desc("切换至白天模式")).click()
        assertNotNull(device.wait(Until.findObject(By.desc("切换至黑夜模式")),5000))
        assertEquals("47",device.findObject(By.desc("心跳间隔（秒）")).text)
        instrumentation.runOnMainSync{assertSame(activity,ActivityLifecycleMonitorRegistry.getInstance().getActivitiesInStage(Stage.RESUMED).single())}
        repeat(100){
            device.pressHome()
            context.startActivity(Intent(context, MainActivity::class.java).addFlags(Intent.FLAG_ACTIVITY_NEW_TASK))
            assertNotNull(device.wait(Until.findObject(By.desc("配置设置")), 10000))
            assertNotNull(device.wait(Until.findObject(By.scrollable(true)),5000))
            // A rapid Home/reopen can retain the scroll position without stopping
            // the Activity. The first configuration card can be outside the viewport.
            UiScrollable(UiSelector().scrollable(true)).scrollToBeginning(8)
            assertNotNull(device.wait(Until.findObject(By.text("校园网账号")), 5000))
            assertNotNull(device.findObject(By.desc("切换至黑夜模式")))
        }
    }
}
