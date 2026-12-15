#!/usr/bin/env python3
"""顺序执行本地隔离的 Linux 原生桌面性能与冷启动测量。"""
from pathlib import Path
import subprocess
import sys

ROOT = Path(__file__).resolve().parents[2]


def main():
    out = ROOT / 'dist-native'
    out.mkdir(exist_ok=True)
    binary = ROOT / 'target/release/netmate-agent'
    commands = [
        ['dbus-run-session', '--', sys.executable, 'tools/native/measure.py', str(binary), '--seconds', '600', '--out', str(out / 'linux-background.json')],
        ['dbus-run-session', '--', 'xvfb-run', '-a', sys.executable, 'tools/native/measure.py', str(binary), '--ui', '--seconds', '60', '--out', str(out / 'linux-foreground.json')],
        ['dbus-run-session', '--', 'xvfb-run', '-a', sys.executable, 'tools/native/startup.py', str(binary), '--runs', '30', '--out', str(out / 'linux-startup.json')],
    ]
    for command in commands:
        print('Running', command[command.index('--out') + 1], flush=True)
        subprocess.run(command, cwd=ROOT, check=True)
    for mode in ('foreground', 'background'):
        subprocess.run([sys.executable, 'tools/native/check_budget.py', str(out / f'linux-{mode}.json')], cwd=ROOT, check=True)


if __name__ == '__main__':
    main()
