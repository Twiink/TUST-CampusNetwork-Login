#!/usr/bin/env python3
"""在当前主机上构建原生桌面端目标。

产品版本只读取根目录 `Cargo.toml` 的 `workspace.package.version`，不再维护
第二份版本文件，避免安装包、更新索引和程序内版本号互相漂移。Linux 和
Windows 会同时构建 Rust 后台与 Rust 原生界面；macOS 的窗口和菜单栏由 Swift
实现，因此先构建 Rust 后台，再构建 Swift 的 `netmate-ui`/`netmate-host`，
最后把两个 Swift 可执行文件复制到 Rust 的 target 目录。打包脚本和 CI 都以
这个目录作为唯一暂存区，最终 App 才能得到扁平的 `Contents/MacOS` 结构。

传 `--run` 时，构建成功后会启动 `netmate-agent`；后台会按需拉起界面。任一
构建命令失败都会立即以非零状态退出，避免把上一次的旧产物误当成新构建。
"""
import argparse
from pathlib import Path
import platform
import shutil
import subprocess

ROOT = Path(__file__).resolve().parents[2]


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--release', action='store_true')
    parser.add_argument('--run', action='store_true')
    args = parser.parse_args()

    host = platform.system()
    # 只有 Linux/Windows 的界面是本仓库内的 Rust crate；macOS 改用 Swift
    # 编译 AppKit 窗口和菜单栏宿主，因此不能把 netmate-ui 加进这条 Cargo 命令。
    command = ['cargo', 'build', '--locked', '-p', 'netmate-agent', '-p', 'netmate-cli']
    target = None
    if host == 'Windows':
        arch = 'aarch64' if platform.machine().lower() in ('arm64', 'aarch64') else 'x86_64'
        target = f'{arch}-pc-windows-msvc'
        command += ['--target', target]
    if host != 'Darwin':
        command += ['-p', 'netmate-ui']
    if args.release:
        command += ['--release']
    subprocess.run(command, cwd=ROOT, check=True)

    profile = 'release' if args.release else 'debug'
    if host == 'Darwin':
        swift_cmd = ['swift', 'build', '-c', profile]
        if args.release:
            swift_cmd += ['-Xswiftc', '-Osize']
        subprocess.run(swift_cmd, cwd=ROOT / 'apps/macos', check=True)
        # SwiftPM 默认把产物放在 apps/macos/.build/<config>，而 package.py 和 CI
        # 只扫描 Cargo 的 target 目录；复制后两种语言的可执行文件位于同一层。
        for name in ('netmate-ui', 'netmate-host'):
            shutil.copy2(
                ROOT / 'apps/macos/.build' / profile / name,
                ROOT / 'target' / profile / name,
            )

    if args.run:
        # 这里故意不加 --background：开发时希望后台同时打开界面。
        binary_name = 'netmate-agent.exe' if host == 'Windows' else 'netmate-agent'
        agent_path = ROOT / 'target' / (target or '') / profile / binary_name
        subprocess.run([str(agent_path)], cwd=ROOT, check=True)


if __name__ == '__main__':
    main()
