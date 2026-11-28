#!/usr/bin/env python3
"""Build the native desktop targets on the current host.

The product version comes from `Cargo.toml`; there is no second version file
to keep in sync. Linux and Windows build the Rust agent and UI together.
macOS builds the Rust agent plus the Swift AppKit UI/menu host, then copies the
Swift executables next to the Rust agent so the packaged app has one flat
`Contents/MacOS` directory.

`--run` starts the agent (and therefore the UI) after a successful build.
"""
import argparse
from pathlib import Path
import platform
import subprocess

ROOT = Path(__file__).resolve().parents[2]

def main():
    parser=argparse.ArgumentParser()
    parser.add_argument('--release',action='store_true')
    parser.add_argument('--run',action='store_true')
    args=parser.parse_args()
    # The UI is built only on platforms where it is an in-repo Rust crate.
    # macOS uses Swift for the window and menu host instead.
    command=['cargo','build','--locked','-p','netmate-agent']
    target=None
    if platform.system()=='Windows':
        target=('aarch64'if platform.machine().lower()in('arm64','aarch64')else'x86_64')+'-pc-windows-msvc'
        command+=['--target',target]
    if platform.system()!='Darwin': command+=['-p','netmate-ui']
    if args.release: command+=['--release']
    subprocess.run(command,cwd=ROOT,check=True)
    if platform.system()=='Darwin':
        subprocess.run(['swift','build','-c','release' if args.release else 'debug'],cwd=ROOT/'apps/macos',check=True)
        import shutil
        # Package.swift emits products under .build/<config>; the Rust target
        # directory is the single staging area used by package.py and CI.
        for name in ('netmate-ui','netmate-host'):
            shutil.copy2(ROOT/'apps/macos/.build'/('release' if args.release else 'debug')/name,ROOT/'target'/('release' if args.release else 'debug')/name)
    if args.run:
        # Launch the agent without --background so it also opens the UI. The
        # agent remains the long-lived process after this command returns.
        subprocess.run([str(ROOT/'target'/(target or '')/('release' if args.release else 'debug')/('netmate-agent.exe' if platform.system()=='Windows' else 'netmate-agent'))],cwd=ROOT,check=True)
if __name__=='__main__': main()
