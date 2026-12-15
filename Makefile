.PHONY: help dev build dist dist-deb dist-rpm dist-win dist-mac dist-android dev-android test test-tools test-android lint fmt fmt-check hooks

help:
	@printf '%s\n' \
	  'NetMate 2.0 常用开发命令（无 Node/pnpm 依赖）：' \
	  '  make dev           编译并在当前平台运行桌面原生端' \
	  '  make build         编译当前平台桌面 Release 二进制' \
	  '  make dist          打包当前平台原生安装包（输出到 dist-native/）' \
	  '  make dist-deb      构建 Linux .deb 安装包' \
	  '  make dist-rpm      构建 Linux .rpm 安装包' \
	  '  make dist-win      构建 Windows NSIS .exe 安装包' \
	  '  make dist-mac      构建 macOS .zip 与 .dmg 安装包' \
	  '  make dev-android   构建并安装 Android Debug APK' \
	  '  make dist-android  构建并校验 Android Release APK' \
	  '  make test          运行 Rust workspace 与工具脚本单元测试' \
	  '  make test-tools    运行构建与 Git hooks Python 单元测试' \
	  '  make test-android  运行 Android JVM 单元测试' \
	  '  make lint          运行 Rust clippy 静态检查（警告视为错误）' \
	  '  make fmt           格式化全部 Rust 源码' \
	  '  make fmt-check     检查 Rust 源码格式' \
	  '  make hooks         安装仓库 Git hooks'

dev:
	python3 tools/native/build.py --run

build:
	python3 tools/native/build.py --release

dist:
	python3 tools/native/package.py

dist-deb:
	python3 tools/native/package.py --format deb

dist-rpm:
	python3 tools/native/package.py --format rpm

dist-win:
	python3 tools/native/package.py --format exe

dist-mac:
	python3 tools/native/package.py --format mac

dev-android:
	bash apps/android/gradlew -p apps/android :app:installDebug

dist-android:
	bash apps/android/gradlew -p apps/android :app:testDebugUnitTest :app:assembleRelease
	python3 tools/native/copy_apk.py

test: test-tools
	cargo test --locked --workspace

test-tools:
	python3 -m unittest discover -s shell/git-hooks -p 'test_*.py'
	python3 -m unittest discover -s tools/native -p 'test_*.py'

test-android:
	bash apps/android/gradlew -p apps/android :app:testDebugUnitTest

lint:
	cargo clippy --locked --workspace --all-targets -- -D warnings

fmt:
	cargo fmt --all

fmt-check:
	cargo fmt --all -- --check

hooks:
	sh shell/install-git-hooks.sh
