#!/usr/bin/env python3
"""Fail when a measured budget is exceeded or required evidence is absent."""
import argparse
import json
from pathlib import Path
import statistics


def check_report(report, android=False):
    mode = report.get('mode')
    if android:
        limit = 100 if mode == 'foreground' else 60
    else:
        limit = 150 if mode == 'foreground' else 50

    peak = report.get('peakMemoryBytes', report.get('peakPssBytes'))
    if peak is None or peak <= 0 or peak > limit * 1048576:
        raise SystemExit(f'Memory budget failed: {peak} bytes / {limit} MiB')

    if not android:
        cpu = report['cpuSingleCorePercent']
        if cpu < 0 or (mode == 'background' and cpu > 0.2):
            raise SystemExit(f'CPU budget failed: {cpu}% of one core')

    if report.get('peakSwapPssBytes', 0) > 0:
        raise SystemExit(
            'Live pages were swapped; repeat the memory acceptance without host memory pressure'
        )

    samples = report['samples']
    key = 'totalPssBytes' if android else ('memoryBytes' if 'peakMemoryBytes' in report else 'pssBytes')
    if len(samples) >= 120:
        growth = statistics.median(s[key] for s in samples[-20:]) - statistics.median(
            s[key] for s in samples[:20]
        )
        if growth > 5 * 1048576:
            raise SystemExit(f'Stable memory growth exceeded 5 MiB: {growth}')


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('report', type=Path)
    parser.add_argument('--android', action='store_true')
    args = parser.parse_args()
    check_report(json.loads(args.report.read_text()), android=args.android)
    print('Measured memory/CPU budgets passed')


if __name__ == '__main__':
    main()
