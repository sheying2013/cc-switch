#!/usr/bin/env bash
# =============================================================================
# cc switch live -- 本机直接出 macOS x86_64 包并发 GitHub Release
#
# 与 .github/workflows/build-macos-x64.yml 等价，只是跑在操作者本机（GitHub
# Actions 在本 fork 上被平台禁用时用它兜底）。
#
# 用法：
#   scripts/publish-macos-x64.sh                # 构建 + 发布当前版本
#   scripts/publish-macos-x64.sh --build-only   # 只构建，产物留在 release-assets/
#   scripts/publish-macos-x64.sh --tag TAG      # 指定 tag（默认 cc-switch-live-<ver>-x64）
#
# 环境变量：
#   GH_REPO   发布目标仓库，默认 sheying2013/cc-switch
#   ADHOC     1=ad-hoc 签名（默认），0=不签名
# 退出码：0 成功，1 环境/构建/发布失败
# =============================================================================
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT"

GH_REPO="${GH_REPO:-sheying2013/cc-switch}"
ADHOC="${ADHOC:-1}"
BUILD_ONLY=0
TAG=""

while [ $# -gt 0 ]; do
  case "$1" in
    --build-only) BUILD_ONLY=1 ;;
    --tag) TAG="${2:?--tag 需要值}"; shift ;;
    -h|--help) sed -n '2,20p' "${BASH_SOURCE[0]}"; exit 0 ;;
    *) echo "未知参数: $1" >&2; exit 1 ;;
  esac
  shift
done

VER="$(node -p "require('./package.json').version")"
TAG="${TAG:-cc-switch-live-${VER}-x64}"
BUNDLE="src-tauri/target/x86_64-apple-darwin/release/bundle"
ASSETS="release-assets"

echo "==> 构建 cc switch live ${VER} (x86_64-apple-darwin)"
CONFIG_OVERRIDE='{"bundle":{"createUpdaterArtifacts":false}}'
build() { pnpm tauri build --target x86_64-apple-darwin --config "$CONFIG_OVERRIDE"; }

if [ "$ADHOC" = "1" ]; then
  if ! APPLE_SIGNING_IDENTITY=- build; then
    echo "!! ad-hoc 签名失败，回退到不签名构建"
    build
  fi
else
  build
fi

APP="$(find "$BUNDLE/macos" -maxdepth 1 -name '*.app' -type d | head -1)"
[ -n "$APP" ] || { echo "未产出 .app" >&2; exit 1; }
APPNAME="$(basename "$APP")"
BIN="$(find "$APP/Contents/MacOS" -maxdepth 1 -type f | head -1)"

rm -rf "$ASSETS"
mkdir -p "$ASSETS"
lipo -archs "$BIN" | tee "$ASSETS/ARCH.txt"
file "$BIN" | tee -a "$ASSETS/ARCH.txt"
codesign -dv --verbose=2 "$APP" 2>&1 | tee "$ASSETS/CODESIGN.txt" || true

ditto -c -k --sequesterRsrc --keepParent "$APP" "$ASSETS/${APPNAME%.app}-${VER}-x86_64.zip"
DMG="$(find "$BUNDLE/dmg" -maxdepth 1 -name '*.dmg' -type f 2>/dev/null | head -1 || true)"
[ -n "$DMG" ] && cp "$DMG" "$ASSETS/" || echo "!! 未产出 .dmg（只会上传 .app.zip）"

echo "==> 产物"
ls -la "$ASSETS"

if [ "$BUILD_ONLY" = "1" ]; then
  echo "==> --build-only，跳过发布"
  exit 0
fi

TITLE="cc switch live $TAG (macOS x64)"
NOTES="本机构建的 macOS x86_64 包（未使用 Apple Developer ID 签名/公证）。"
if GH_REPO="$GH_REPO" gh release view "$TAG" >/dev/null 2>&1; then
  GH_REPO="$GH_REPO" gh release upload "$TAG" "$ASSETS"/* --clobber
else
  GH_REPO="$GH_REPO" gh release create "$TAG" "$ASSETS"/* --title "$TITLE" --notes "$NOTES" --prerelease
fi
GH_REPO="$GH_REPO" gh release view "$TAG" --json url --jq '.url'
