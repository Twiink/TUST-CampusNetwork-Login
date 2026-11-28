#!/usr/bin/env python3
"""把唯一的 Release APK 和基准测试 APK 收集到 `dist-native/`。

release 输出目录必须恰好包含一个 APK。旧 ABI 分片、残留构建或未清理的产物
会让数量大于 1，此时直接失败，避免发布流程随手挑错文件。若配置了发行签名
环境变量却拿到 unsigned APK，也立即拒绝，不能把调试/未签名包当作正式包发布。

复制前会调用 `check_apk.py`：确认 5 MiB 大小预算、拒绝内嵌原生库或 JavaScript
bundle，并要求存在 Baseline Profile。最终 Release 文件名固定为
`NetMate-<version>-android.apk`，供更新索引稳定引用；benchmark APK 单独命名，
不会出现在 `native-updates.json` 中。
"""
import os
from pathlib import Path
import shutil
import subprocess
import tomllib
ROOT=Path(__file__).resolve().parents[2]
version=tomllib.loads((ROOT/'Cargo.toml').read_text())['workspace']['package']['version']
release=ROOT/'apps/mobile/android/app/build/outputs/apk/release'
apks=list(release.glob('*.apk'))
# 多于一个 APK 通常意味着上次 ABI 分片未清理或 clean 失败；这里主动失败，
# 防止发布工作流按 glob 顺序任意取包，把测试包或旧版本上传成正式版本。
if len(apks)!=1:raise SystemExit('Expected one native release APK')
subprocess.run(['python3',str(ROOT/'tools/native/check_apk.py'),str(apks[0])],check=True)
if os.environ.get('ANDROID_KEYSTORE_FILE') and 'unsigned' in apks[0].name:raise SystemExit('Distribution APK was not signed')
output=ROOT/'dist-native';output.mkdir(exist_ok=True)
# Release 文件名必须稳定，更新索引和下载校验才能按版本号定位；benchmark APK
# 是单独的性能产物，即使同目录也存在，也不会被写入 native-updates.json。
shutil.copy2(apks[0],output/f'NetMate-{version}-android.apk')
shutil.copy2(ROOT/'apps/mobile/android/app/build/outputs/apk/benchmark/app-benchmark.apk',output/f'NetMate-{version}-android-benchmark.apk')
