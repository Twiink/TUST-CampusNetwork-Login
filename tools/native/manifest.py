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
from cryptography.hazmat.primitives.asymmetric.ed25519 import Ed25519PrivateKey
from cryptography.hazmat.primitives import serialization


def message(release):
    # 字段顺序属于签名协议的一部分，必须与 Rust 的 Release::signed_message 一致；
    # 调整顺序会改变规范字节串，使历史版本和当前私钥生成的签名全部失配。
    return '\n'.join(str(release[key]) for key in ('version','platform','arch','url','length','sha256')).encode()

def main():
    parser=argparse.ArgumentParser()
    parser.add_argument('assets',type=Path)
    parser.add_argument('--version',required=True)
    parser.add_argument('--base-url',required=True)
    args=parser.parse_args()
    if not re.fullmatch(r'\d+\.\d+\.\d+',args.version):raise SystemExit('Invalid version')
    if urlparse(args.base_url).scheme!='https':raise SystemExit('HTTPS update source required')
    expected_assets = {f'NetMate-{args.version}-{system}-{arch}.{extension}'
                       for system, arches, extensions in [
                           ('linux', ('x64', 'arm64'), ('deb', 'rpm')),
                           ('windows', ('x64', 'arm64'), ('exe',)),
                           ('macos', ('arm64',), ('zip', 'dmg'))]
                       for arch in arches for extension in extensions}
    expected_assets.add(f'NetMate-{args.version}-android.apk')
    actual_assets = {file.name for file in args.assets.iterdir() if file.is_file()
                     and file.suffix in ('.deb', '.rpm', '.exe', '.zip', '.dmg', '.apk')}
    if actual_assets != expected_assets:
        raise SystemExit(f'Native installation assets mismatch; missing={sorted(expected_assets-actual_assets)}, unexpected={sorted(actual_assets-expected_assets)}')
    for name in expected_assets:
        size = (args.assets / name).stat().st_size
        limit = (5 if name.endswith('.apk') else 20) * 1048576
        if not 0 < size <= limit:
            raise SystemExit(f'Installation asset is empty or exceeds package budget: {name}')
    key=Ed25519PrivateKey.from_private_bytes(base64.b64decode(os.environ['NETMATE_UPDATE_PRIVATE_KEY'],validate=True))
    expected=base64.b64decode(os.environ['NETMATE_UPDATE_PUBLIC_KEY'],validate=True)
    if key.public_key().public_bytes(serialization.Encoding.Raw,serialization.PublicFormat.Raw)!=expected:raise SystemExit('Update signing key does not match compiled public key')
    releases=[]
    for file in sorted(args.assets.iterdir()):
        match=re.fullmatch(rf'NetMate-{re.escape(args.version)}-(linux|windows|macos)-(x64|arm64)\.(deb|rpm|exe|zip)',file.name)
        if match:
            system,arch,kind=match.groups()
            system={'macos':'macos','windows':'windows','linux':'linux'}[system]
            arch={'x64':'x86_64','arm64':'aarch64'}[arch]
            if kind not in {'linux':('deb','rpm'),'windows':('exe',),'macos':('zip',)}[system]:raise SystemExit('Unexpected platform asset')
        elif file.name==f'NetMate-{args.version}-android.apk':system,arch='android','universal'
        else:continue
        digest=hashlib.sha256()
        with file.open('rb') as stream:
            for block in iter(lambda:stream.read(65536),b''):digest.update(block)
        release=dict(version=args.version,platform=system,arch=arch,url=args.base_url.rstrip('/')+'/'+file.name,length=file.stat().st_size,sha256=digest.hexdigest())
        signature=key.sign(message(release));key.public_key().verify(signature,message(release))
        release['signature']=base64.b64encode(signature).decode();releases.append(release)
    required={('linux','x86_64'),('linux','aarch64'),('windows','x86_64'),('windows','aarch64'),('macos','aarch64'),('android','universal')}
    if len(releases)!=8 or not required <= {(r['platform'],r['arch']) for r in releases}:raise SystemExit('Native platform artifacts are incomplete')
    (args.assets/'native-updates.json').write_text(json.dumps(releases,indent=2)+'\n')
    with (args.assets/'SHA256SUMS').open('w') as output:
        for file in sorted(args.assets.iterdir()):
            if file.name=='SHA256SUMS' or not file.is_file():continue
            with file.open('rb') as stream:
                digest=hashlib.file_digest(stream,'sha256').hexdigest()
            output.write(f'{digest}  {file.name}\n')
    print(f'Verified {len(releases)} signed native update entries')
if __name__=='__main__':main()
