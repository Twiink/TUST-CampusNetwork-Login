#!/usr/bin/env bash
set -euo pipefail
mkdir -p dist-native
trap 'adb logcat -d -t 5000 > dist-native/android-startup-logcat.txt 2>&1 || true' EXIT
apk=apps/android/app/build/outputs/apk/benchmark/app-benchmark.apk
adb install "$apk"
for permission in ACCESS_COARSE_LOCATION ACCESS_FINE_LOCATION NEARBY_WIFI_DEVICES POST_NOTIFICATIONS; do
  adb shell pm grant com.netmate.app "android.permission.$permission"
done
python3 tools/native/prepare_android_profile.py
sleep 3
if ! python3 tools/native/startup_android.py --compilation baseline-profile --apk "$apk" --out dist-native/android-startup.json; then
  python3 tools/native/trace_android_startup.py || true
  exit 1
fi
