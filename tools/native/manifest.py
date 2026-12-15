#!/usr/bin/env python3
"""生成并校验原生客户端的签名更新索引。

输出 `native-updates.json` 是 `Release` 对象数组。每条记录的签名严格覆盖
version/platform/arch/url/length/sha256 六个字段，顺序和分隔方式必须与
`netmate_core::update::Release::signed_message` 完全一致，否则客户端验签失败。

私钥只从 `NETMATE_UPDATE_PRIVATE_KEY` 环境变量读取，绝不写入磁盘或打进安装包；
脚本还会把由私钥推导出的公钥与 `NETMATE_UPDATE_PUBLIC_KEY` 比较，确认它正是
编译进客户端的公钥。只要两者不一致、资产缺失、文件超限或 HTTPS 校验失败，
脚本就在发布前报错，避免生成一份所有客户端都无法验证的索引。
"""
import argparse
import base64
import hashlib
import json
import os
from pathlib import Path
import re
from urllib.parse import urlparse

from cryptography.hazmat.primitives import serialization
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey


def message(release):
    """构造与 Rust `Release::signed_message` 完全一致的规范字节串。"""
    fields = ('version', 'platform', 'arch', 'url', 'length', 'sha256')
    return '\n'.join(str(release[key]) for key in fields).encode()


def expected_asset_names(version):
    names = {
        f'NetMate-{version}-{system}-{arch}.{ext}'
        for system, arches, exts in [
            ('linux', ('x64', 'arm64'), ('deb', 'rpm')),
            ('windows', ('x64', 'arm64'), ('exe',)),
            ('macos', ('arm64',), ('zip', 'dmg')),
        ]
        for arch in arches
        for ext in exts
    }
    names.add(f'NetMate-{version}-android.apk')
    return names


def generate_manifest(assets_dir, version, base_url, private_key_b64, public_key_b64):
    if not re.fullmatch(r'\d+\.\d+\.\d+', version):
        raise SystemExit('Invalid version')
    if urlparse(base_url).scheme != 'https':
        raise SystemExit('HTTPS update source required')

    expected_assets = expected_asset_names(version)
    actual_assets = {
        file.name
        for file in assets_dir.iterdir()
        if file.is_file() and file.suffix in ('.deb', '.rpm', '.exe', '.zip', '.dmg', '.apk')
    }
    if actual_assets != expected_assets:
        missing = sorted(expected_assets - actual_assets)
        unexpected = sorted(actual_assets - expected_assets)
        raise SystemExit(
            f'Native installation assets mismatch; missing={missing}, unexpected={unexpected}'
        )

    for name in expected_assets:
        size = (assets_dir / name).stat().st_size
        limit = (5 if name.endswith('.apk') else 20) * 1048576
        if not 0 < size <= limit:
            raise SystemExit(f'Installation asset is empty or exceeds package budget: {name}')

    key = Ed25519PrivateKey.from_private_bytes(base64.b64decode(private_key_b64, validate=True))
    expected_pub = base64.b64decode(public_key_b64, validate=True)
    actual_pub = key.public_key().public_bytes(
        serialization.Encoding.Raw, serialization.PublicFormat.Raw
    )
    if actual_pub != expected_pub:
        raise SystemExit('Update signing key does not match compiled public key')

    releases = []
    pattern = rf'NetMate-{re.escape(version)}-(linux|windows|macos)-(x64|arm64)\.(deb|rpm|exe|zip)'
    allowed_kinds = {'linux': ('deb', 'rpm'), 'windows': ('exe',), 'macos': ('zip',)}
    arch_map = {'x64': 'x86_64', 'arm64': 'aarch64'}

    for file in sorted(assets_dir.iterdir()):
        match = re.fullmatch(pattern, file.name)
        if match:
            system, raw_arch, kind = match.groups()
            arch = arch_map[raw_arch]
            if kind not in allowed_kinds[system]:
                raise SystemExit('Unexpected platform asset')
        elif file.name == f'NetMate-{version}-android.apk':
            system, arch = 'android', 'universal'
        else:
            continue

        with file.open('rb') as stream:
            sha256_hex = hashlib.file_digest(stream, 'sha256').hexdigest()

        release = {
            'version': version,
            'platform': system,
            'arch': arch,
            'url': base_url.rstrip('/') + '/' + file.name,
            'length': file.stat().st_size,
            'sha256': sha256_hex,
        }
        signature = key.sign(message(release))
        key.public_key().verify(signature, message(release))
        release['signature'] = base64.b64encode(signature).decode()
        releases.append(release)

    required = {
        ('linux', 'x86_64'),
        ('linux', 'aarch64'),
        ('windows', 'x86_64'),
        ('windows', 'aarch64'),
        ('macos', 'aarch64'),
        ('android', 'universal'),
    }
    if len(releases) != 8 or not required <= {(r['platform'], r['arch']) for r in releases}:
        raise SystemExit('Native platform artifacts are incomplete')

    (assets_dir / 'native-updates.json').write_text(json.dumps(releases, indent=2) + '\n')
    with (assets_dir / 'SHA256SUMS').open('w') as output:
        for file in sorted(assets_dir.iterdir()):
            if file.name == 'SHA256SUMS' or not file.is_file():
                continue
            with file.open('rb') as stream:
                digest = hashlib.file_digest(stream, 'sha256').hexdigest()
            output.write(f'{digest}  {file.name}\n')
    return releases


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('assets', type=Path)
    parser.add_argument('--version', required=True)
    parser.add_argument('--base-url', required=True)
    args = parser.parse_args()
    releases = generate_manifest(
        args.assets,
        args.version,
        args.base_url,
        os.environ['NETMATE_UPDATE_PRIVATE_KEY'],
        os.environ['NETMATE_UPDATE_PUBLIC_KEY'],
    )
    print(f'Verified {len(releases)} signed native update entries')


if __name__ == '__main__':
    main()
