#!/usr/bin/env python3
"""生成不依赖 JavaScript 运行时的原生发行包。

支持 Linux 的 deb/rpm、Windows 的 NSIS exe，以及 macOS 的 zip+dmg。脚本先在
临时目录中按目标平台组装文件，最终的 deb/rpm/exe/zip/dmg 会写入
`dist-native/`，随后统一检查存在的产物是否超过 20 MiB 包预算。若某个打包
命令中途失败，目录里可能留下部分产物，因此 CI 应使用干净工作区或先清理
`dist-native/`，不能把上次运行的文件当作本次结果。

Android APK 的签名由 Gradle 完成，本脚本不重复处理；macOS 使用
`APPLE_SIGNING_IDENTITY` 指定的身份签名。未配置身份时使用 ad-hoc 签名，
此时受限的 WiFi entitlement 不能附加，应用会退回周期检查。

`--skip-build` 用于打包 CI 已经构建好的产物；不加该参数时，脚本会先重新构建
Rust 后台/界面，在 macOS 上还会额外构建 Swift 窗口和菜单栏宿主。
"""
import argparse
import os
from pathlib import Path
import platform
import shutil
import subprocess
import tempfile
import tomllib
import zipfile

ROOT = Path(__file__).resolve().parents[2]
VERSION = tomllib.loads((ROOT / 'Cargo.toml').read_text())['workspace']['package']['version']


def run(*command, cwd=ROOT):
    subprocess.run([str(x) for x in command], cwd=cwd, check=True)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--target')
    parser.add_argument('--format', choices=['deb', 'rpm', 'exe', 'mac'])
    parser.add_argument('--skip-build', action='store_true')
    args = parser.parse_args()
    host = platform.system()
    if host == 'Windows' and not args.target:
        args.target = ('aarch64' if platform.machine().lower() in ('aarch64', 'arm64') else 'x86_64') + '-pc-windows-msvc'
    arch = 'arm64' if platform.machine().lower() in ('aarch64', 'arm64') else 'x64'
    target = ['--target', args.target] if args.target else []
    if args.target:
        arch = 'arm64' if args.target.startswith('aarch64') else 'x64'
    binary = ROOT / 'target' / (args.target or '') / 'release'
    output = ROOT / 'dist-native'
    output.mkdir(exist_ok=True)
    if not args.skip_build:
        packages = ['-p', 'netmate-agent'] + ([] if host == 'Darwin' else ['-p', 'netmate-ui'])
        run('cargo', 'build', '--release', '--locked', *packages, *target)
        if host == 'Darwin':
            run('swift', 'build', '-c', 'release', cwd=ROOT / 'apps/macos')
    kind = args.format or {'Linux': 'deb', 'Windows': 'exe', 'Darwin': 'mac'}[host]
    with tempfile.TemporaryDirectory(prefix='netmate-package-') as temporary:
        stage = Path(temporary)
        if kind in ('deb', 'rpm'):
            # deb 和 rpm 共用同一套 FHS 目录布局，区别只在元数据和最终打包工具。
            # 因此先组装一次 usr/ 树，再分别交给 dpkg-deb 或 rpmbuild，避免两份
            # 安装路径逐渐不一致。
            lib = stage / 'usr/lib/netmate-native'; lib.mkdir(parents=True)
            for name in ('netmate-agent', 'netmate-ui'):
                shutil.copy2(binary / name, lib / name)
            launch = stage / 'usr/bin'; launch.mkdir(parents=True)
            (launch / 'netmate').symlink_to('../lib/netmate-native/netmate-ui')
            applications = stage / 'usr/share/applications'; applications.mkdir(parents=True)
            (applications / 'netmate.desktop').write_text('[Desktop Entry]\nType=Application\nName=NetMate\nExec=/usr/lib/netmate-native/netmate-ui\nIcon=network-wireless\nCategories=Network;\nStartupNotify=true\n')
            if kind == 'deb':
                control = stage / 'DEBIAN'; control.mkdir()
                (control / 'control').write_text(f'Package: netmate-native\nVersion: {VERSION}\nArchitecture: {"arm64" if arch == "arm64" else "amd64"}\nMaintainer: Twiink <Twiink@users.noreply.github.com>\nDepends: libgtk-4-1 (>= 4.16), libdbus-1-3, network-manager, xdg-utils\nSection: net\nPriority: optional\nDescription: NetMate native WiFi and campus authentication manager\n')
                run('dpkg-deb', '--root-owner-group', '--build', stage, output / f'NetMate-{VERSION}-linux-{arch}.deb')
            else:
                top = stage / 'rpmbuild'
                for name in ('BUILD', 'BUILDROOT', 'RPMS', 'SOURCES', 'SPECS', 'SRPMS'):
                    (top / name).mkdir(parents=True)
                spec = top / 'SPECS/netmate.spec'
                spec.write_text(f'Name: netmate-native\nVersion: {VERSION}\nRelease: 1\nSummary: Native WiFi and campus authentication manager\nLicense: ISC\nRequires: gtk4 >= 4.16, NetworkManager, xdg-utils\n\n%description\nNetMate native desktop application.\n\n%install\nmkdir -p %{{buildroot}}/usr\ncp -a "{stage}/usr/." %{{buildroot}}/usr/\n\n%files\n/usr/lib/netmate-native\n/usr/bin/netmate\n/usr/share/applications/netmate.desktop\n')
                run('rpmbuild', '--define', f'_topdir {top}', '-bb', spec)
                for file in (top / 'RPMS').rglob('*.rpm'):
                    shutil.copy2(file, output / f'NetMate-{VERSION}-linux-{arch}.rpm')
        elif kind == 'exe':
            # NSIS 安装器刻意采用当前用户级安装：不请求管理员权限，也不写
            # HKCU 以外的全局注册表。这样普通用户可直接安装，卸载器只需清理
            # 自己的目录、开始菜单项和登录启动值。
            for name in ('netmate-agent.exe', 'netmate-ui.exe'):
                shutil.copy2(binary / name, stage / name)
            installer = stage / 'installer.nsi'
            installer.write_text(f'''Unicode true
Name "NetMate"
OutFile "{output / f'NetMate-{VERSION}-windows-{arch}.exe'}"
InstallDir "$LOCALAPPDATA\\Programs\\NetMate"
RequestExecutionLevel user
Page directory
Page instfiles
Section
SetOutPath "$INSTDIR"
File "{stage / 'netmate-agent.exe'}"
File "{stage / 'netmate-ui.exe'}"
CreateShortcut "$SMPROGRAMS\\NetMate.lnk" "$INSTDIR\\netmate-ui.exe"
WriteUninstaller "$INSTDIR\\Uninstall.exe"
SectionEnd
Section "Uninstall"
Delete "$SMPROGRAMS\\NetMate.lnk"
DeleteRegValue HKCU "Software\\Microsoft\\Windows\\CurrentVersion\\Run" "NetMateNative"
Delete "$INSTDIR\\netmate-ui.exe"
Delete "$INSTDIR\\netmate-agent.exe"
Delete "$INSTDIR\\Uninstall.exe"
RMDir "$INSTDIR"
SectionEnd
''')
            makensis = shutil.which('makensis') or str(Path(os.environ.get('ProgramFiles(x86)', 'C:/Program Files (x86)')) / 'NSIS/makensis.exe')
            run(makensis, installer)
        else:
            # App bundle 内包含三个可执行文件：Rust 后台、AppKit 主窗口和
            # 菜单栏宿主。后台负责认证，两个 Swift 进程分别负责窗口与系统事件；
            # 受限的 WiFi entitlement 只能授予真正需要 CoreWLAN 的 netmate-host，
            # 且必须使用正式签名身份，不能附加到 ad-hoc 签名上。
            import plistlib
            app = stage / 'NetMate.app'; executables = app / 'Contents/MacOS'; executables.mkdir(parents=True)
            shutil.copy2(binary / 'netmate-agent', executables / 'netmate-agent')
            for name in ('netmate-ui', 'netmate-host'):
                shutil.copy2(ROOT / 'apps/macos/.build/release' / name, executables / name)
            with (app / 'Contents/Info.plist').open('wb') as file:
                plistlib.dump({'CFBundleName': 'NetMate', 'CFBundleDisplayName': 'NetMate', 'CFBundleIdentifier': 'com.netmate.native', 'CFBundleExecutable': 'netmate-ui', 'CFBundleVersion': VERSION, 'CFBundleShortVersionString': VERSION, 'LSMinimumSystemVersion': '27.0', 'NSLocationWhenInUseUsageDescription': '读取 WiFi 名称以应用对应的连接和认证规则', 'NSHighResolutionCapable': True}, file)
            entitlements = ROOT / 'apps/macos/NetMate.entitlements'
            identity = os.environ.get('APPLE_SIGNING_IDENTITY', '-')
            for file in executables.iterdir():
                # WiFi 事件权限只属于已签名的 CoreWLAN 宿主。ad-hoc 签名无法
                # 承载受限 entitlement，附加后会破坏签名或导致启动被系统拒绝。
                flags = ['--entitlements', entitlements] if file.name == 'netmate-host' and identity != '-' else []
                run('codesign', '--force', '--options', 'runtime', *flags, '--sign', identity, file)
            run('codesign', '--force', '--sign', identity, app)
            run('ditto', '-c', '-k', '--keepParent', app, output / f'NetMate-{VERSION}-macos-arm64.zip')
            # macOS 27 的原生磁盘镜像命令接收“源文件夹 + 输出镜像”。把
            # Applications 链接和应用一起放在卷根目录，用户打开 dmg 后可以
            # 直接拖拽安装，不需要再进入二级目录寻找 .app。
            (stage / 'Applications').symlink_to('/Applications')
            image = output / f'NetMate-{VERSION}-macos-arm64.dmg'
            image.unlink(missing_ok=True)
            run('diskutil', 'image', 'create', 'from', '--volumeName', 'NetMate', '--format', 'UDZO', stage, image)
    for file in sorted(output.glob('*')):
        if file.is_file():
            size = file.stat().st_size
            print(f'{file.name}: {size / 1048576:.2f} MiB')
            if size > 20 * 1048576:
                # 更新清单会执行相同的 20 MiB 限制；在创建 release draft 前失败，
                # 可以指出具体文件名，而不是等到发布后才发现客户端拒绝更新。
                raise SystemExit(f'Package exceeds 20 MiB budget: {file.name}')

if __name__ == '__main__':
    main()
