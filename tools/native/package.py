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
import json
import os
from pathlib import Path
import platform
import shutil
import subprocess
import tempfile
import time
import tomllib

ROOT = Path(__file__).resolve().parents[2]
VERSION = tomllib.loads((ROOT / 'Cargo.toml').read_text())['workspace']['package']['version']
LINUX_APP_ID = 'com.netmate.native.ui'
LINUX_ICON_SIZES = (16, 24, 32, 48, 64, 128, 256, 512)


def run(*command, cwd=ROOT):
    subprocess.run([str(x) for x in command], cwd=cwd, check=True)


def install_linux_desktop(stage: Path):
    """Stage every advertised size or fail the build before an incomplete package ships."""
    share = stage / 'usr/share'
    for size in LINUX_ICON_SIZES:
        relative = Path(f'{size}x{size}/apps/{LINUX_APP_ID}.png')
        destination = share / 'icons/hicolor' / relative
        destination.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(ROOT / 'assets/branding/hicolor' / relative, destination)
    applications = share / 'applications'
    applications.mkdir(parents=True, exist_ok=True)
    (applications / f'{LINUX_APP_ID}.desktop').write_text(
        '[Desktop Entry]\n'
        'Type=Application\n'
        'Name=NetMate\n'
        'Exec=/usr/lib/netmate-native/netmate-ui\n'
        f'Icon={LINUX_APP_ID}\n'
        'Categories=Network;\n'
        'StartupNotify=true\n'
        f'StartupWMClass={LINUX_APP_ID}\n'
    )


def macos_dmg_command(stage: Path, image: Path, mac_version: str | None = None) -> list[str]:
    """根据宿主 macOS 版本选择 DMG 创建命令。

    macOS 26/27 废弃了 `hdiutil create`，在 CI 的 macOS 27 环境中调用会报
    `No such file or directory`；改用原生 `diskutil image create from`（UDZO 格式，
    兼容最低部署目标 macOS 12.0）。旧版 macOS 本地打包仍回退到 `hdiutil create`。
    """
    version = platform.mac_ver()[0] if mac_version is None else mac_version
    try:
        major = int(version.split('.')[0])
    except (ValueError, IndexError):
        major = 0
    if major >= 26:
        return ['diskutil', 'image', 'create', 'from', '--volumeName', 'NetMate', '--format', 'UDZO', str(stage), str(image)]
    return ['hdiutil', 'create', '-volname', 'NetMate', '-srcfolder', str(stage), '-ov', '-format', 'ULMO', str(image)]


def create_macos_dmg(stage: Path, image: Path, attempts: int = 3, delay: float = 2.0):
    """创建 macOS DMG 并在出现偶发挂载/磁盘仲裁繁忙错误（如 error code 154）时重试。"""
    cmd = macos_dmg_command(stage, image)
    for attempt in range(1, attempts + 1):
        image.unlink(missing_ok=True)
        try:
            run(*cmd)
            return
        except subprocess.CalledProcessError:
            if attempt >= attempts:
                raise
            time.sleep(delay * attempt)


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
        packages = ['-p', 'netmate-agent', '-p', 'netmate-cli'] + ([] if host == 'Darwin' else ['-p', 'netmate-ui'])
        run('cargo', 'build', '--release', '--locked', *packages, *target)
        if host == 'Darwin':
            run('swift', 'build', '-c', 'release', '-Xswiftc', '-Osize', cwd=ROOT / 'apps/macos')
    kind = args.format or {'Linux': 'deb', 'Windows': 'exe', 'Darwin': 'mac'}[host]
    with tempfile.TemporaryDirectory(prefix='netmate-package-') as temporary:
        stage = Path(temporary)
        if kind in ('deb', 'rpm'):
            # deb 和 rpm 共用同一套 FHS 目录布局，区别只在元数据和最终打包工具。
            # 因此先组装一次 usr/ 树，再分别交给 dpkg-deb 或 rpmbuild，避免两份
            # 安装路径逐渐不一致。
            lib = stage / 'usr/lib/netmate-native'; lib.mkdir(parents=True)
            for name in ('netmate-agent', 'netmate-cli', 'netmate-ui'):
                shutil.copy2(binary / name, lib / name)
            launch = stage / 'usr/bin'; launch.mkdir(parents=True)
            (launch / 'netmate').symlink_to('../lib/netmate-native/netmate-ui')
            (launch / 'netmate-agent').symlink_to('../lib/netmate-native/netmate-agent')
            (launch / 'netmate-cli').symlink_to('../lib/netmate-native/netmate-cli')
            skill = stage / 'usr/share/doc/netmate-native/skills/netmate-cli'; skill.mkdir(parents=True)
            shutil.copy2(ROOT / 'skills/netmate-cli/SKILL.md', skill / 'SKILL.md')
            install_linux_desktop(stage)
            if kind == 'deb':
                control = stage / 'DEBIAN'; control.mkdir()
                (control / 'control').write_text(
                    f'Package: netmate-native\n'
                    f'Version: {VERSION}\n'
                    f'Architecture: {"arm64" if arch == "arm64" else "amd64"}\n'
                    f'Maintainer: Twiink <Twiink@users.noreply.github.com>\n'
                    f'Depends: libgtk-4-1 (>= 4.10), libdbus-1-3, network-manager, xdg-utils\n'
                    f'Recommends: gnome-keyring | org.freedesktop.secrets\n'
                    f'Section: net\n'
                    f'Priority: optional\n'
                    f'Description: NetMate native WiFi and campus authentication manager\n'
                )
                prerm = control / 'prerm'
                prerm.write_text('#!/bin/sh\nset -e\npkill -x netmate-ui 2>/dev/null || true\npkill -x netmate-agent 2>/dev/null || true\nexit 0\n')
                prerm.chmod(0o755)
                run('dpkg-deb', '--root-owner-group', '-Zxz', '-z9', '--build', stage, output / f'NetMate-{VERSION}-linux-{arch}.deb')
            else:
                top = stage / 'rpmbuild'
                for name in ('BUILD', 'BUILDROOT', 'RPMS', 'SOURCES', 'SPECS', 'SRPMS'):
                    (top / name).mkdir(parents=True)
                spec = top / 'SPECS/netmate.spec'
                spec.write_text(
                    f'%define debug_package %{{nil}}\n'
                    f'%define _binary_payload w9.xzdio\n'
                    f'Name: netmate-native\n'
                    f'Version: {VERSION}\n'
                    f'Release: 1\n'
                    f'Summary: Native WiFi and campus authentication manager\n'
                    f'License: ISC\n'
                    f'Requires: gtk4 >= 4.10, dbus-libs, NetworkManager, xdg-utils\n'
                    f'Recommends: gnome-keyring\n\n'
                    f'%description\nNetMate native desktop application.\n\n'
                    f'%install\nmkdir -p %{{buildroot}}/usr\ncp -a "{stage}/usr/." %{{buildroot}}/usr/\n\n'
                    f'%preun\npkill -x netmate-ui 2>/dev/null || true\npkill -x netmate-agent 2>/dev/null || true\n\n'
                    f'%files\n/usr/lib/netmate-native\n/usr/bin/netmate\n/usr/bin/netmate-agent\n/usr/bin/netmate-cli\n/usr/share/doc/netmate-native\n'
                    f'/usr/share/applications/{LINUX_APP_ID}.desktop\n/usr/share/icons/hicolor/*/apps/{LINUX_APP_ID}.png\n'
                )
                run('rpmbuild', '--define', f'_topdir {top}', '-bb', spec)
                for file in (top / 'RPMS').rglob('*.rpm'):
                    if not file.name.endswith('.src.rpm'):
                        shutil.copy2(file, output / f'NetMate-{VERSION}-linux-{arch}.rpm')
        elif kind == 'exe':
            # NSIS 安装器刻意采用当前用户级安装：不请求管理员权限，也不写
            # HKCU 以外的全局注册表。安装与卸载前均先停止运行中的进程，避免
            # 升级覆盖报文件占用或卸载残留后台；同时写入标准 HKCU ARP 卸载项。
            for name in ('netmate-agent.exe', 'netmate-cli.exe', 'netmate-ui.exe'):
                shutil.copy2(binary / name, stage / name)
            skill = stage / 'skills/netmate-cli'; skill.mkdir(parents=True)
            shutil.copy2(ROOT / 'skills/netmate-cli/SKILL.md', skill / 'SKILL.md')
            installer = stage / 'installer.nsi'
            uninstall_key = r'Software\Microsoft\Windows\CurrentVersion\Uninstall\NetMate'
            installer.write_text(f'''Unicode true
SetCompressor /SOLID lzma
SetCompressorDictSize 32
Name "NetMate"
OutFile "{output / f'NetMate-{VERSION}-windows-{arch}.exe'}"
InstallDir "$LOCALAPPDATA\\Programs\\NetMate"
RequestExecutionLevel user
Icon "{ROOT / 'assets/branding/netmate-app.ico'}"
UninstallIcon "{ROOT / 'assets/branding/netmate-app.ico'}"
Page directory
Page instfiles
Section
IfFileExists "$INSTDIR\\netmate-agent.exe" 0 +3
  nsExec::ExecToLog '"$INSTDIR\\netmate-agent.exe" --request {{"op":"quit"}}'
  Sleep 800
nsExec::ExecToLog 'taskkill /F /IM netmate-ui.exe'
nsExec::ExecToLog 'taskkill /F /IM netmate-agent.exe'
nsExec::ExecToLog 'taskkill /F /IM netmate-cli.exe'
Sleep 300
SetOutPath "$INSTDIR"
File "{stage / 'netmate-agent.exe'}"
File "{stage / 'netmate-cli.exe'}"
File "{stage / 'netmate-ui.exe'}"
File /oname=NetMate.ico "{ROOT / 'assets/branding/netmate-app.ico'}"
SetOutPath "$INSTDIR\\skills\\netmate-cli"
File "{stage / 'skills/netmate-cli/SKILL.md'}"
SetOutPath "$INSTDIR"
CreateShortcut "$SMPROGRAMS\\NetMate.lnk" "$INSTDIR\\netmate-ui.exe" "" "$INSTDIR\\NetMate.ico" 0
WriteUninstaller "$INSTDIR\\Uninstall.exe"
WriteRegStr HKCU "{uninstall_key}" "DisplayName" "NetMate"
WriteRegStr HKCU "{uninstall_key}" "DisplayIcon" "$INSTDIR\\NetMate.ico"
WriteRegStr HKCU "{uninstall_key}" "DisplayVersion" "{VERSION}"
WriteRegStr HKCU "{uninstall_key}" "Publisher" "NetMate"
WriteRegStr HKCU "{uninstall_key}" "InstallLocation" "$INSTDIR"
WriteRegStr HKCU "{uninstall_key}" "UninstallString" '"$INSTDIR\\Uninstall.exe"'
WriteRegDWORD HKCU "{uninstall_key}" "NoModify" 1
WriteRegDWORD HKCU "{uninstall_key}" "NoRepair" 1
SectionEnd
Section "Uninstall"
IfFileExists "$INSTDIR\\netmate-agent.exe" 0 +3
  nsExec::ExecToLog '"$INSTDIR\\netmate-agent.exe" --request {{"op":"quit"}}'
  Sleep 800
nsExec::ExecToLog 'taskkill /F /IM netmate-ui.exe'
nsExec::ExecToLog 'taskkill /F /IM netmate-agent.exe'
nsExec::ExecToLog 'taskkill /F /IM netmate-cli.exe'
Sleep 300
Delete "$SMPROGRAMS\\NetMate.lnk"
DeleteRegValue HKCU "Software\\Microsoft\\Windows\\CurrentVersion\\Run" "NetMateNative"
DeleteRegKey HKCU "{uninstall_key}"
Delete "$INSTDIR\\netmate-ui.exe"
Delete "$INSTDIR\\NetMate.ico"
Delete "$INSTDIR\\netmate-agent.exe"
Delete "$INSTDIR\\netmate-cli.exe"
Delete "$INSTDIR\\skills\\netmate-cli\\SKILL.md"
RMDir "$INSTDIR\\skills\\netmate-cli"
RMDir "$INSTDIR\\skills"
Delete "$INSTDIR\\Uninstall.exe"
RMDir "$INSTDIR"
SectionEnd
''')
            makensis = shutil.which('makensis') or str(Path(os.environ.get('ProgramFiles(x86)', 'C:/Program Files (x86)')) / 'NSIS/makensis.exe')
            run(makensis, installer)
        else:
            # App bundle 内包含 Rust 后台、CLI、AppKit 主窗口和菜单栏宿主。
            # 正式签名时内外层均保留 Hardened Runtime 与时间戳，
            # 先签内层 helper 再签整个 .app bundle，避免外层重签覆盖内层签名。
            import plistlib
            app = stage / 'NetMate.app'; executables = app / 'Contents/MacOS'; executables.mkdir(parents=True)
            shutil.copy2(binary / 'netmate-agent', executables / 'netmate-agent')
            shutil.copy2(binary / 'netmate-cli', executables / 'netmate-cli')
            skill = app / 'Contents/Resources/skills/netmate-cli'; skill.mkdir(parents=True)
            shutil.copy2(ROOT / 'skills/netmate-cli/SKILL.md', skill / 'SKILL.md')
            for name in ('netmate-ui', 'netmate-host'):
                dst = executables / name
                shutil.copy2(ROOT / 'apps/macos/.build/release' / name, dst)
                run('strip', '-x', dst)
            resources = app / 'Contents/Resources'
            run('iconutil', '-c', 'icns', '-o', resources / 'AppIcon.icns', ROOT / 'assets/branding/NetMate.iconset')
            with (app / 'Contents/Info.plist').open('wb') as file:
                plistlib.dump({'CFBundleName': 'NetMate', 'CFBundleDisplayName': 'NetMate', 'CFBundleIdentifier': 'com.netmate.native', 'CFBundlePackageType': 'APPL', 'NSPrincipalClass': 'NSApplication', 'CFBundleExecutable': 'netmate-ui', 'CFBundleIconFile': 'AppIcon', 'CFBundleVersion': VERSION, 'CFBundleShortVersionString': VERSION, 'LSMinimumSystemVersion': '12.0', 'NSLocationWhenInUseUsageDescription': '读取 WiFi 名称以应用对应的连接和认证规则', 'NSHighResolutionCapable': True}, file)
            entitlements = ROOT / 'apps/macos/NetMate.entitlements'
            identity = os.environ.get('APPLE_SIGNING_IDENTITY', '-')
            sign_flags = ['--options', 'runtime', '--timestamp'] if identity != '-' else ['--options', 'runtime']
            for name in ('netmate-agent', 'netmate-cli', 'netmate-host'):
                file = executables / name
                # WiFi 事件权限只属于已签名的 CoreWLAN 宿主。ad-hoc 签名无法
                # 承载受限 entitlement，附加后会破坏签名或导致启动被系统拒绝。
                extra = ['--entitlements', entitlements] if name == 'netmate-host' and identity != '-' else []
                run('codesign', '--force', *sign_flags, *extra, '--sign', identity, file)
            run('codesign', '--force', *sign_flags, '--sign', identity, app)
            run('ditto', '-c', '-k', '--keepParent', app, output / f'NetMate-{VERSION}-macos-{arch}.zip')
            # 把 Applications 链接和应用一起放在卷根目录，用户打开 dmg 后可以直接拖拽安装。
            (stage / 'Applications').symlink_to('/Applications')
            image = output / f'NetMate-{VERSION}-macos-{arch}.dmg'
            create_macos_dmg(stage, image)
    sizes = {}
    for file in sorted(output.glob('*')):
        if file.is_file() and file.suffix in ('.deb', '.rpm', '.exe', '.zip', '.dmg', '.apk'):
            size = file.stat().st_size
            sizes[file.name] = size
            print(f'{file.name}: {size / 1048576:.2f} MiB ({size} bytes)')
            if size > 20 * 1048576:
                # 更新清单会执行相同的 20 MiB 限制；在创建 release draft 前失败，
                # 可以指出具体文件名，而不是等到发布后才发现客户端拒绝更新。
                raise SystemExit(f'Package exceeds 20 MiB budget: {file.name}')
    if sizes:
        (output / 'package-sizes.json').write_text(json.dumps(sizes, indent=2, sort_keys=True) + '\n')

if __name__ == '__main__':
    main()
