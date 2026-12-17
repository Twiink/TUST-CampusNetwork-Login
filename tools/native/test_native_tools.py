#!/usr/bin/env python3
"""Unit tests for native packaging, manifest signing, APK budget and measurement guards."""
import base64
import configparser
import importlib.util
import json
import os
from pathlib import Path
import struct
import subprocess
import sys
import tempfile
import unittest
import xml.etree.ElementTree as ET
import zipfile

TOOLS_DIR = Path(__file__).resolve().parent
if str(TOOLS_DIR) not in sys.path:
    sys.path.insert(0, str(TOOLS_DIR))

import check_budget  # noqa: E402
import check_windows_imports  # noqa: E402
import package  # noqa: E402
import startup  # noqa: E402
import startup_android  # noqa: E402

HAS_CRYPTO = importlib.util.find_spec('cryptography') is not None


class AppIconTests(unittest.TestCase):
    brand = package.ROOT / 'assets/branding'
    app_id = 'com.netmate.native.ui'

    def _png(self, path, size):
        data = path.read_bytes()
        self.assertEqual(data[:8], b'\x89PNG\r\n\x1a\n', path)
        # Transparent corners require RGBA (PNG colour type 6).
        self.assertEqual(struct.unpack_from('>IIBB', data, 16), (size, size, 8, 6), path)
        return data

    def _artwork(self, size):
        if size == 1024:
            return self._png(self.brand / 'netmate-app-icon.png', size)
        return self._png(self.brand / f'hicolor/{size}x{size}/apps/{self.app_id}.png', size)

    def test_linux_desktop_resolves_all_installed_icons(self):
        with tempfile.TemporaryDirectory() as tmp:
            package.install_linux_desktop(Path(tmp))
            share = Path(tmp) / 'usr/share'
            entry = configparser.ConfigParser()
            entry.read(share / f'applications/{self.app_id}.desktop')
            desktop = entry['Desktop Entry']
            self.assertEqual(desktop['StartupWMClass'], self.app_id)
            self.assertEqual(desktop['Icon'], self.app_id)
            for size in (16, 24, 32, 48, 64, 128, 256, 512):
                path = share / f'icons/hicolor/{size}x{size}/apps/{desktop["Icon"]}.png'
                self.assertEqual(self._png(path, size), self._artwork(size))

    def test_windows_ico_contains_the_same_png_frames(self):
        ico = (self.brand / 'netmate-app.ico').read_bytes()
        sizes = (16, 24, 32, 48, 64, 128, 256)
        self.assertEqual(struct.unpack_from('<HHH', ico), (0, 1, len(sizes)))
        for index, size in enumerate(sizes):
            width, height, length, offset = struct.unpack_from('<BB6xII', ico, 6 + 16 * index)
            self.assertEqual((width or 256, height or 256), (size, size))
            self.assertEqual(ico[offset:offset + length], self._artwork(size))

    def test_macos_iconutil_and_xcode_assets_match(self):
        catalog = package.ROOT / 'apps/macos/Sources/NetMate/Assets.xcassets/AppIcon.appiconset'
        images = json.loads((catalog / 'Contents.json').read_text())['images']
        slots = {(f'{n}x{n}', scale) for n in (16, 32, 128, 256, 512) for scale in ('1x', '2x')}
        self.assertEqual({(img['size'], img['scale']) for img in images}, slots)
        for img in images:
            size = int(img['size'].split('x')[0]) * int(img['scale'][0])
            expected = self._artwork(size)
            for folder in (catalog, self.brand / 'NetMate.iconset'):
                self.assertEqual(self._png(folder / img['filename'], size), expected)

    def test_android_launcher_masks_and_legacy_densities(self):
        main = package.ROOT / 'apps/android/app/src/main'
        res = main / 'res'
        ns = '{http://schemas.android.com/apk/res/android}'
        app = ET.parse(main / 'AndroidManifest.xml').find('application')
        self.assertEqual(app.get(ns + 'icon'), '@mipmap/ic_launcher')
        self.assertEqual(app.get(ns + 'roundIcon'), '@mipmap/ic_launcher_round')
        aliases = ET.parse(res / 'values-anydpi-v26/icons.xml')
        self.assertEqual(aliases.find("item[@name='ic_launcher_round']").text, '@mipmap/ic_launcher')
        icon = ET.parse(res / 'mipmap-anydpi-v26/ic_launcher.xml').getroot()
        self.assertEqual(icon.tag, 'adaptive-icon')
        self.assertEqual(icon.find('foreground/inset').get(ns + 'drawable'), '@drawable/netmate_pass')
        self.assertEqual(icon.find('monochrome/inset').get(ns + 'drawable'), '@drawable/ic_netmate')
        self.assertEqual(self._png(res / 'drawable-nodpi/netmate_pass.png', 256), self._artwork(256))
        for density, size in [('m', 48), ('h', 72), ('xh', 96), ('xxh', 144), ('xxxh', 192)]:
            for suffix in ('', '_round'):
                self._png(res / f'mipmap-{density}dpi/ic_launcher{suffix}.png', size)


class CheckApkTests(unittest.TestCase):
    def _write_apk(self, directory, entries):
        apk = Path(directory) / 'test.apk'
        with zipfile.ZipFile(apk, 'w', compression=zipfile.ZIP_DEFLATED) as zf:
            for name, content in entries.items():
                zf.writestr(name, content)
        return apk

    def _run_check(self, apk):
        return subprocess.run(
            [sys.executable, str(TOOLS_DIR / 'check_apk.py'), str(apk)],
            text=True,
            capture_output=True,
        )

    def test_valid_pure_kotlin_apk_passes_with_breakdown(self):
        with tempfile.TemporaryDirectory() as tmp:
            apk = self._write_apk(
                tmp,
                {
                    'classes.dex': b'dex\n039\0' + b'\x00' * 1024,
                    'resources.arsc': b'\x02\x00' + b'\x00' * 256,
                    'assets/dexopt/baseline.prof': b'prof',
                },
            )
            result = self._run_check(apk)
            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertIn('APK budget passed', result.stdout)
            self.assertIn('dex=', result.stdout)

    def test_rejects_embedded_native_so_and_js_bundle(self):
        with tempfile.TemporaryDirectory() as tmp:
            for bad in ('lib/arm64-v8a/libhermes.so', 'assets/index.android.bundle'):
                apk = self._write_apk(
                    tmp,
                    {
                        'classes.dex': b'dex',
                        'assets/dexopt/baseline.prof': b'prof',
                        bad: b'payload',
                    },
                )
                result = self._run_check(apk)
                self.assertNotEqual(result.returncode, 0)

    def test_rejects_missing_baseline_profile(self):
        with tempfile.TemporaryDirectory() as tmp:
            apk = self._write_apk(tmp, {'classes.dex': b'dex'})
            result = self._run_check(apk)
            self.assertNotEqual(result.returncode, 0)
            self.assertIn('Baseline Profile missing', result.stderr)


class CheckBudgetTests(unittest.TestCase):
    def test_valid_desktop_background_report_passes(self):
        samples = [{'memoryBytes': 20 * 1048576} for _ in range(130)]
        report = {
            'mode': 'background',
            'peakMemoryBytes': 22 * 1048576,
            'cpuSingleCorePercent': 0.05,
            'peakSwapPssBytes': 0,
            'samples': samples,
        }
        check_budget.check_report(report, android=False)

    def test_rejects_cpu_and_memory_growth_violations(self):
        with self.assertRaises(SystemExit):
            check_budget.check_report(
                {
                    'mode': 'background',
                    'peakMemoryBytes': 20 * 1048576,
                    'cpuSingleCorePercent': 0.5,
                    'samples': [],
                }
            )
        growing = [{'memoryBytes': (10 + i * 0.1) * 1048576} for i in range(130)]
        with self.assertRaises(SystemExit):
            check_budget.check_report(
                {
                    'mode': 'background',
                    'peakMemoryBytes': 30 * 1048576,
                    'cpuSingleCorePercent': 0.05,
                    'samples': growing,
                }
            )


class CheckWindowsImportsTests(unittest.TestCase):
    def test_rejects_invalid_headers(self):
        with tempfile.TemporaryDirectory() as tmp:
            bad = Path(tmp) / 'bad.exe'
            bad.write_bytes(b'NOT_PE')
            with self.assertRaises(ValueError):
                check_windows_imports.imports(bad)


class AppendPackageSizesTests(unittest.TestCase):
    def _run(self, *args, env=None):
        return subprocess.run(
            [sys.executable, str(TOOLS_DIR / 'append_package_sizes.py'), *args],
            text=True,
            capture_output=True,
            env=env,
        )

    def test_appends_markdown_sizes_to_summary(self):
        with tempfile.TemporaryDirectory() as tmp:
            sizes = Path(tmp) / 'package-sizes.json'
            sizes.write_text(json.dumps({'NetMate-2.0.0-linux-x64.deb': 2 * 1048576}))
            summary = Path(tmp) / 'summary.md'
            summary.write_text('existing\n')

            result = self._run(
                '--label', 'Linux (x64)', '--sizes', str(sizes), '--summary', str(summary)
            )

            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(
                summary.read_text(),
                'existing\n'
                '### Linux (x64) Package Sizes\n'
                '- `NetMate-2.0.0-linux-x64.deb`: 2.00 MiB (2097152 bytes)\n',
            )

    def test_uses_github_step_summary_when_present(self):
        with tempfile.TemporaryDirectory() as tmp:
            sizes = Path(tmp) / 'package-sizes.json'
            sizes.write_text(json.dumps({'NetMate-2.0.0-macos-arm64.dmg': 1048576}))
            summary = Path(tmp) / 'summary.md'
            env = {**os.environ, 'GITHUB_STEP_SUMMARY': str(summary)}

            result = self._run('--label', 'macOS (arm64)', '--sizes', str(sizes), env=env)

            self.assertEqual(result.returncode, 0, result.stderr)
            self.assertEqual(
                summary.read_text(),
                '### macOS (arm64) Package Sizes\n'
                '- `NetMate-2.0.0-macos-arm64.dmg`: 1.00 MiB (1048576 bytes)\n',
            )

    def test_requires_summary_destination(self):
        with tempfile.TemporaryDirectory() as tmp:
            sizes = Path(tmp) / 'package-sizes.json'
            sizes.write_text('{}')
            env = {key: value for key, value in os.environ.items() if key != 'GITHUB_STEP_SUMMARY'}

            result = self._run('--label', 'Linux (x64)', '--sizes', str(sizes), env=env)

            self.assertNotEqual(result.returncode, 0)
            self.assertIn('GITHUB_STEP_SUMMARY is not set', result.stderr)


@unittest.skipUnless(HAS_CRYPTO, 'cryptography is not installed')
class ManifestTests(unittest.TestCase):
    def test_signs_and_verifies_complete_release_assets(self):
        from cryptography.hazmat.primitives import serialization
        from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
        import manifest

        key = Ed25519PrivateKey.generate()
        priv_b64 = base64.b64encode(
            key.private_bytes(
                serialization.Encoding.Raw,
                serialization.PrivateFormat.Raw,
                serialization.NoEncryption(),
            )
        ).decode()
        pub_b64 = base64.b64encode(
            key.public_key().public_bytes(
                serialization.Encoding.Raw, serialization.PublicFormat.Raw
            )
        ).decode()

        with tempfile.TemporaryDirectory() as tmp:
            assets = Path(tmp)
            for name in manifest.expected_asset_names('2.0.0'):
                (assets / name).write_bytes(f'fixture-{name}'.encode())

            releases = manifest.generate_manifest(
                assets,
                '2.0.0',
                'https://github.com/Twiink/TUST-CampusNetwork-Login/releases/download/v2.0.0',
                priv_b64,
                pub_b64,
            )
            self.assertEqual(len(releases), 8)
            parsed = json.loads((assets / 'native-updates.json').read_text())
            self.assertEqual(len(parsed), 8)
            sums = (assets / 'SHA256SUMS').read_text()
            self.assertIn('native-updates.json', sums)
            self.assertIn('NetMate-2.0.0-android.apk', sums)

            # Reject HTTP base URL
            with self.assertRaises(SystemExit):
                manifest.generate_manifest(
                    assets, '2.0.0', 'http://example.com/releases', priv_b64, pub_b64
                )


class MacosDmgCommandTests(unittest.TestCase):
    def test_uses_diskutil_on_macos_26_and_newer(self):
        cmd = package.macos_dmg_command(Path('/tmp/stage'), Path('/tmp/out.dmg'), mac_version='27.0.1')
        self.assertEqual(
            cmd,
            [
                'diskutil',
                'image',
                'create',
                'from',
                '--volumeName',
                'NetMate',
                '--format',
                'UDZO',
                '/tmp/stage',
                '/tmp/out.dmg',
            ],
        )

    def test_falls_back_to_hdiutil_on_older_macos(self):
        cmd = package.macos_dmg_command(Path('/tmp/stage'), Path('/tmp/out.dmg'), mac_version='15.4')
        self.assertEqual(
            cmd,
            [
                'hdiutil',
                'create',
                '-volname',
                'NetMate',
                '-srcfolder',
                '/tmp/stage',
                '-ov',
                '-format',
                'ULMO',
                '/tmp/out.dmg',
            ],
        )

    def test_retries_transient_dmg_creation_error(self):
        with tempfile.TemporaryDirectory() as tmp:
            stage = Path(tmp) / 'stage'
            stage.mkdir()
            image = Path(tmp) / 'out.dmg'
            attempts = []
            original_run = package.run
            original_sleep = package.time.sleep

            def fake_run(*cmd, cwd=package.ROOT):
                attempts.append(cmd)
                if len(attempts) == 1:
                    image.write_bytes(b'partial')
                    raise subprocess.CalledProcessError(1, list(cmd))
                image.write_bytes(b'ok')

            package.run = fake_run
            package.time.sleep = lambda _seconds: None
            try:
                package.create_macos_dmg(stage, image, attempts=3, delay=0)
            finally:
                package.run = original_run
                package.time.sleep = original_sleep

            self.assertEqual(len(attempts), 2)
            self.assertEqual(image.read_bytes(), b'ok')


class AndroidStartupSamplingTests(unittest.TestCase):
    def test_returns_home_before_force_stop(self):
        calls = []
        original_adb = startup_android.adb
        original_sleep = startup_android.time.sleep

        def fake_adb(*args):
            calls.append(args)
            if args[:2] == ('shell', 'ps'):
                return 'init\nsystem_server\n'
            return ''

        startup_android.adb = fake_adb
        startup_android.time.sleep = lambda _seconds: None
        try:
            startup_android.stop_processes('com.netmate.app', settle_seconds=0)
        finally:
            startup_android.adb = original_adb
            startup_android.time.sleep = original_sleep

        self.assertEqual(
            calls,
            [
                ('shell', 'input', 'keyevent', 'KEYCODE_HOME'),
                ('shell', 'am', 'force-stop', 'com.netmate.app'),
                ('shell', 'ps', '-A', '-o', 'NAME='),
            ],
        )

    def test_emulator_and_device_startup_budgets(self):
        # 28 samples at 1200 ms and 2 tail samples at 1850 ms: median=1200, P95=1850
        samples = [1200] * 28 + [1850, 1900]
        median, p95, passed_emu = startup_android.evaluate_startup(samples, emulator=True)
        self.assertEqual((median, p95, passed_emu), (1200, 1850, True))
        _, _, passed_dev = startup_android.evaluate_startup(samples, emulator=False)
        self.assertFalse(passed_dev)

        # Emulator still fails if median > 1500 ms or P95 > 2000 ms
        self.assertFalse(startup_android.evaluate_startup([1550] * 30, emulator=True)[2])
        self.assertFalse(startup_android.evaluate_startup([1100] * 28 + [2050, 2100], emulator=True)[2])
        # Real device passes at P95 <= 1500 ms
        self.assertTrue(startup_android.evaluate_startup([1100] * 28 + [1500, 1520], emulator=False)[2])


@unittest.skipIf(os.name == 'nt', 'POSIX process group signaling test')
class DesktopStartupStopTests(unittest.TestCase):
    def test_stop_treats_macos_eperm_on_killpg_probe_as_exited(self):
        calls = []

        class FakeProcess:
            pid = 424242

            def wait(self, timeout=None):
                calls.append(('wait', timeout))
                return 0

        original_killpg = startup.os.killpg

        def fake_killpg(pgid, sig):
            calls.append(('killpg', pgid, sig))
            if sig == 0:
                raise PermissionError(1, 'Operation not permitted')

        startup.os.killpg = fake_killpg
        try:
            startup.stop(FakeProcess())
        finally:
            startup.os.killpg = original_killpg

        self.assertEqual(
            calls,
            [
                ('killpg', 424242, startup.signal.SIGTERM),
                ('wait', 5),
                ('killpg', 424242, 0),
            ],
        )


if __name__ == '__main__':
    unittest.main()
