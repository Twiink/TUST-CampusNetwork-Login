#!/usr/bin/env python3
"""校验 Android Release APK 的大小预算、纯净度与 Baseline Profile，并输出体积分布。"""
import argparse
from pathlib import Path
import zipfile


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('apk', type=Path)
    args = parser.parse_args()
    total = args.apk.stat().st_size
    if total > 5 * 1048576:
        raise SystemExit(f'APK exceeds 5 MiB: {total} bytes')
    buckets = {'dex': 0, 'res': 0, 'assets': 0, 'other': 0}
    with zipfile.ZipFile(args.apk) as archive:
        infos = archive.infolist()
        names = [info.filename for info in infos]
        if any(name.endswith('.so') or name.endswith('index.android.bundle') for name in names):
            raise SystemExit('Unexpected native/JavaScript runtime in APK')
        if 'assets/dexopt/baseline.prof' not in names:
            raise SystemExit('Baseline Profile missing')
        for info in infos:
            name = info.filename
            size = info.compress_size
            if name.endswith('.dex'):
                buckets['dex'] += size
            elif name.startswith('res/') or name == 'resources.arsc':
                buckets['res'] += size
            elif name.startswith('assets/'):
                buckets['assets'] += size
            else:
                buckets['other'] += size
    breakdown = ', '.join(f'{k}={v / 1024:.1f}KiB' for k, v in buckets.items())
    print(f'APK budget passed: {total} bytes ({total / 1048576:.2f} MiB); {breakdown}; no embedded native or JS runtime')


if __name__ == '__main__':
    main()
