#!/usr/bin/env bash
# =============================================================================
# cc switch live -- 本机版 upstream 自动同步（GitHub Actions 不可用时的替代）
#
# 对应 .github/workflows/upstream-sync.yml 的全部步骤：
#   fetch upstream -> 合并并保留本仓库删减/品牌 -> 版本对齐 -> 推送 upstream-sync
#   -> 本机跑门禁（typecheck / 单测 / cargo / knip）-> 快进 main -> 本机构建并发 Release
#
# 用法：
#   scripts/autosync-local.sh                # 全流程
#   scripts/autosync-local.sh --dry-run      # 只做同步计划，不改任何东西
#   scripts/autosync-local.sh --no-build     # 同步 + 门禁 + 快进 main，不出包
#   scripts/autosync-local.sh --no-push      # 只在本地跑，不推远端
#   scripts/autosync-local.sh --skip-tests   # 门禁只跑 typecheck + cargo check
#
# 退出码：0 = 已是最新或同步完成，1 = 环境/合并/门禁/发布失败，2 = 需要人工复核
# =============================================================================
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
cd "$REPO_ROOT"

GH_REPO="${GH_REPO:-sheying2013/cc-switch}"
OURS_REF="${OURS_REF:-main}"
SYNC_BRANCH="${SYNC_BRANCH:-upstream-sync}"
LOG_DIR=".upstream-sync"
LOG="$LOG_DIR/local-autosync.log"

DRY=0
DO_BUILD=1
DO_PUSH=1
SKIP_TESTS=0

while [ $# -gt 0 ]; do
  case "$1" in
    --dry-run) DRY=1 ;;
    --no-build) DO_BUILD=0 ;;
    --no-push) DO_PUSH=0 ;;
    --skip-tests) SKIP_TESTS=1 ;;
    -h|--help) sed -n '2,20p' "${BASH_SOURCE[0]}"; exit 0 ;;
    *) echo "未知参数: $1" >&2; exit 1 ;;
  esac
  shift
done

mkdir -p "$LOG_DIR"
log() { printf '[%s] %s\n' "$(date '+%F %T')" "$*" | tee -a "$LOG"; }
fail() { log "✗ $*"; exit 1; }

# ---- 0. 前置检查 -----------------------------------------------------------
[ -z "$(git status --porcelain)" ] || fail "工作树不干净，先提交或 stash"
git rev-parse --verify --quiet "$OURS_REF" >/dev/null || fail "找不到分支 $OURS_REF"

log "==> fetch upstream"
git fetch upstream --tags --prune >>"$LOG" 2>&1 || fail "git fetch upstream 失败"

# ---- 1. 同步（合并 + 自动过滤 + 自动剥离）----------------------------------
if [ "$DRY" = "1" ]; then
  log "==> 同步计划（dry-run）"
  scripts/upstream-sync.sh --base upstream/main --ours "$OURS_REF" --dry-run 2>&1 | tee -a "$LOG"
  exit 0
fi

log "==> 合并 upstream/main 到 $SYNC_BRANCH"
set +e
scripts/upstream-sync.sh --base upstream/main --ours "$OURS_REF" --branch "$SYNC_BRANCH" 2>&1 | tee -a "$LOG"
SYNC_CODE=${PIPESTATUS[0]}
set -e

if [ "$SYNC_CODE" -ne 0 ] && [ "$SYNC_CODE" -ne 2 ]; then
  fail "同步脚本退出码 $SYNC_CODE"
fi
if [ "$SYNC_CODE" -eq 2 ]; then
  log "⚠ 同步结果需要人工复核（见 $LOG_DIR/report.md），已保留分支 $SYNC_BRANCH"
  exit 2
fi
if ! git rev-parse --verify --quiet "$SYNC_BRANCH" >/dev/null; then
  log "✓ 上游没有新提交，无需同步"
  exit 0
fi

# ---- 2. 版本号对齐上游 tag -------------------------------------------------
CURRENT_VER="$(node -p "require('./package.json').version")"
python3 scripts/upstream_sync_version.py --from-git >>"$LOG" 2>&1 || fail "版本对齐失败"
TARGET_VER="$(node -p "require('./package.json').version")"
if [ "$TARGET_VER" != "$CURRENT_VER" ]; then
  git add package.json src-tauri/tauri.conf.json src-tauri/Cargo.toml src-tauri/Cargo.lock
  git commit -q -m "chore(release): bump to v$TARGET_VER"
  log "版本号 $CURRENT_VER -> $TARGET_VER"
else
  log "版本号保持 $TARGET_VER"
fi

# ---- 3. 推送同步分支 -------------------------------------------------------
if [ "$DO_PUSH" = "1" ]; then
  log "==> 推送 $SYNC_BRANCH"
  git push -u origin "$SYNC_BRANCH" --force-with-lease >>"$LOG" 2>&1 || fail "推送 $SYNC_BRANCH 失败"
fi

# ---- 4. 本机门禁 -----------------------------------------------------------
log "==> 门禁：typecheck"
pnpm typecheck >>"$LOG" 2>&1 || fail "typecheck 失败"

if [ "$SKIP_TESTS" = "0" ]; then
  log "==> 门禁：单测"
  pnpm test:unit >>"$LOG" 2>&1 || fail "单测失败"
fi

log "==> 门禁：knip"
pnpm knip >>"$LOG" 2>&1 || fail "knip 失败"

log "==> 门禁：cargo check"
( cd src-tauri && cargo check --message-format short ) >>"$LOG" 2>&1 || fail "cargo check 失败"

# ---- 5. 快进 main ----------------------------------------------------------
if [ "$DO_PUSH" = "1" ]; then
  log "==> 快进 $OURS_REF"
  git push origin "HEAD:refs/heads/$OURS_REF" >>"$LOG" 2>&1 || fail "快进 $OURS_REF 失败"
fi

# ---- 6. 出包并发 Release ---------------------------------------------------
if [ "$DO_BUILD" = "1" ]; then
  log "==> 本机构建并发 Release"
  scripts/publish-macos-x64.sh 2>&1 | tee -a "$LOG" || fail "构建/发布失败"
else
  log "==> --no-build，跳过出包"
fi

log "✓ 完成：$TARGET_VER（tag cc-switch-live-${TARGET_VER}-x64）"
