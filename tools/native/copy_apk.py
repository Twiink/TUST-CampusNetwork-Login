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
import sys
import tomllib

ROOT = Path(__file__).resolve().parents[2]


def main():
    version = tomllib.loads((ROOT / 'Cargo.toml').read_text())['workspace']['package']['version']
    release_dir = ROOT / 'apps/android/app/build/outputs/apk/release'
    apks = list(release_dir.glob('*.apk'))
    if len(apks) != 1:
        raise SystemExit(f'Expected one native release APK, found {len(apks)}')

    subprocess.run([sys.executable, str(ROOT / 'tools/native/check_apk.py'), str(apks[0])], check=True)
    if os.environ.get('ANDROID_KEYSTORE_FILE') and 'unsigned' in apks[0].name:
        raise SystemExit('Distribution APK was not signed')

    output = ROOT / 'dist-native'
    output.mkdir(exist_ok=True)
    shutil.copy2(apks[0], output / f'NetMate-{version}-android.apk')
    benchmark_apk = ROOT / 'apps/android/app/build/outputs/apk/benchmark/app-benchmark.apk'
    if benchmark_apk.exists():
        shutil.copy2(benchmark_apk, output / f'NetMate-{version}-android-benchmark.apk')


if __name__ == '__main__':
    main()
