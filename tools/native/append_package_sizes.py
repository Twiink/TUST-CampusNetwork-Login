#!/usr/bin/env python3
"""把打包产物尺寸摘要追加到 GitHub Actions Job Summary。"""
import argparse
import json
import os
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]


def render_summary(label, sizes):
    lines = [f'### {label} Package Sizes']
    lines.extend(
        f'- `{name}`: {size / 1048576:.2f} MiB ({size} bytes)'
        for name, size in sizes.items()
    )
    return '\n'.join(lines) + '\n'


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--label', required=True)
    parser.add_argument('--sizes', type=Path, default=ROOT / 'dist-native/package-sizes.json')
    parser.add_argument('--summary', type=Path)
    args = parser.parse_args()

    summary_path = args.summary
    if summary_path is None:
        raw = os.environ.get('GITHUB_STEP_SUMMARY')
        if not raw:
            raise SystemExit('GITHUB_STEP_SUMMARY is not set; pass --summary')
        summary_path = Path(raw)

    sizes = json.loads(args.sizes.read_text(encoding='utf-8'))
    with summary_path.open('a', encoding='utf-8') as file:
        file.write(render_summary(args.label, sizes))


if __name__ == '__main__':
    main()
