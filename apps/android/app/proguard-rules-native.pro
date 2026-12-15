-keepattributes Signature,InnerClasses,EnclosingMethod
-keep class com.netmate.app.ipc.** { *; }
-repackageclasses 'o'
-assumenosideeffects class android.util.Log {
    public static int v(...);
    public static int d(...);
}
