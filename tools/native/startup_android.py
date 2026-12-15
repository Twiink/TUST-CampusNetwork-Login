#!/usr/bin/env python3
"""Measure Activity.reportFullyDrawn after native config has rendered, across cold processes."""
import argparse
import hashlib
import json
import math
import os
from pathlib import Path
import queue
import re
import statistics
import subprocess
import threading
import time


def adb(*args):
    return subprocess.check_output(['adb', *args], text=True, stderr=subprocess.STDOUT)


def stop_processes(package, settle_seconds=0.5):
    # 先退回桌面再停止进程：直接 force-stop 前台顶层 Activity 会触发 WIN DEATH、
    # AbsAppSnapshotController 持锁与桌面恢复争抢，把前一次样本的收尾耗时叠进
    # 下一次冷启动采样。退回桌面并等待窗口切换稳定后再拉起，更贴近真实冷启动。
    adb('shell', 'input', 'keyevent', 'KEYCODE_HOME')
    time.sleep(0.3)
    adb('shell', 'am', 'force-stop', package)
    deadline = time.monotonic() + 5
    while time.monotonic() < deadline:
        # `pidof` 在某些 Android 版本会把名称截断到 15 个字符；读取完整进程名，
        # 确保 `:network` 也已退出，而不是只测 UI 进程的冷启动。
        processes = adb('shell', 'ps', '-A', '-o', 'NAME=').splitlines()
        if {package, f'{package}:network'}.isdisjoint(map(str.strip, processes)):
            if settle_seconds > 0:
                time.sleep(settle_seconds)
            return
        time.sleep(.05)
    raise RuntimeError('UI or network process is still alive; cold start evidence is invalid')


def millis(text):
    units = {'h': 3600000, 'm': 60000, 's': 1000, 'ms': 1}
    parts = re.findall(r'(\d+)(ms|h|m|s)', text)
    if not parts:
        raise RuntimeError('Unrecognized fully drawn duration')
    return sum(int(count) * units[unit] for count, unit in parts)


def drain_queue(items):
    while True:
        try:
            items.get_nowait()
        except queue.Empty:
            return


def last_draw(package):
    lines = adb('logcat', '-d', '-t', '1500', '-s', 'ActivityTaskManager:I').splitlines()
    return next((line for line in reversed(lines) if f'Fully drawn {package}/' in line), None)


def start_draw_stream(package):
    # 单条流式 logcat 替代循环轮询 `adb logcat -d -t 1500`，避免冷启动期间
    # 每 100 ms 拉起 adbd/logcat 与模拟器争抢 CPU。
    marker = f'Fully drawn {package}/'
    events = queue.Queue()
    process = subprocess.Popen(
        ['adb', 'logcat', '-T', '1', '-s', 'ActivityTaskManager:I'],
        stdout=subprocess.PIPE,
        stderr=subprocess.STDOUT,
        text=True,
        errors='replace',
        bufsize=1,
    )

    def reader():
        assert process.stdout is not None
        for line in process.stdout:
            if marker in line:
                events.put(line.rstrip('\r\n'))

    thread = threading.Thread(target=reader, daemon=True)
    thread.start()
    return process, events


def evaluate_startup(times, emulator):
    """计算冷启动中位数与 P95 并按运行环境校验预算。

    真机严格要求 P95 <= 1500 ms；CI 软件模拟器受共享宿主机抖动影响，
    要求中位数 <= 1500 ms 且 P95 <= 2000 ms，兼顾回归拦截与稳定性。
    """
    ordered = sorted(times)
    median = int(round(statistics.median(ordered)))
    p95 = ordered[math.ceil(len(ordered) * .95) - 1]
    if emulator:
        passed = median <= 1500 and p95 <= 2000
    else:
        passed = p95 <= 1500
    return median, p95, passed


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--package', default='com.netmate.app')
    parser.add_argument('--runs', type=int, default=30)
    parser.add_argument('--apk', type=Path)
    parser.add_argument('--compilation', choices=['uncontrolled', 'baseline-profile'], default='uncontrolled')
    parser.add_argument('--out', type=Path, required=True)
    args = parser.parse_args()
    if args.runs < 20:
        raise SystemExit('At least 20 samples are required for P95')

    times = []
    previous = last_draw(args.package)
    stream, events = start_draw_stream(args.package)
    try:
        for _ in range(args.runs):
            stop_processes(args.package)
            drain_queue(events)
            output = adb('shell', 'am', 'start', '-W', '-n', f'{args.package}/.MainActivity')
            if 'Error:' in output:
                raise RuntimeError(output)
            deadline = time.monotonic() + 15
            while True:
                remaining = deadline - time.monotonic()
                if remaining <= 0:
                    raise RuntimeError('Fully drawn evidence missing; refusing to substitute am start TotalTime')
                try:
                    line = events.get(timeout=remaining)
                except queue.Empty:
                    raise RuntimeError('Fully drawn evidence missing; refusing to substitute am start TotalTime')
                if line == previous:
                    continue
                match = re.search(r'Fully drawn .+: \+([^\s]+)', line)
                if match:
                    previous = line
                    times.append(millis(match[1]))
                    break
    finally:
        stream.terminate()
        try:
            stream.wait(timeout=5)
        except subprocess.TimeoutExpired:
            stream.kill()
            stream.wait()

    emulator = adb('shell', 'getprop', 'ro.kernel.qemu').strip() == '1'
    median, p95, passed = evaluate_startup(times, emulator)
    result = dict(
        package=args.package,
        os=adb('shell', 'getprop', 'ro.build.fingerprint').strip(),
        emulator=emulator,
        cpuOnline=adb('shell', 'cat', '/sys/devices/system/cpu/online').strip(),
        display=adb('shell', 'wm', 'size').strip(),
        sourceRevision=os.environ.get('GITHUB_SHA'),
        apkSha256=hashlib.file_digest(args.apk.open('rb'), 'sha256').hexdigest() if args.apk else None,
        debugger=False,
        kind='reportFullyDrawn-after-config-draw',
        milliseconds=times,
        medianMilliseconds=median,
        p95Milliseconds=p95,
    )
    result['compilation'] = args.compilation
    args.out.parent.mkdir(parents=True, exist_ok=True)
    args.out.write_text(json.dumps(result, indent=2) + '\n')
    target = 'emulator' if emulator else 'device'
    print(f'Android startup median: {median} ms, P95: {p95} ms ({args.compilation}, {target})')
    if not passed:
        raise SystemExit('Android startup budget exceeded')


if __name__ == '__main__':
    main()
