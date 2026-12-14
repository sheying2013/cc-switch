#!/usr/bin/env bash
# =============================================================================
# cc switch live -- 安装/卸载本机每日自动同步（launchd，每天 04:15）
#
#   scripts/install-local-autosync.sh            # 安装并立即加载
#   scripts/install-local-autosync.sh --uninstall # 卸载
#
# 日志：/tmp/ccswitch-autosync.log（launchd 层）+ 仓库内 .upstream-sync/local-autosync.log
# =============================================================================
set -euo pipefail

REPO_ROOT="$(cd "$(dirname "${BASH_SOURCE[0]}")/.." && pwd)"
LABEL="com.ccswitch.autosync"
PLIST="$HOME/Library/LaunchAgents/$LABEL.plist"
ENTRY="$REPO_ROOT/scripts/autosync-local.sh"

if [ "${1:-}" = "--uninstall" ]; then
  launchctl bootout "gui/$(id -u)/$LABEL" 2>/dev/null || true
  [ -f "$PLIST" ] && mv "$PLIST" "$PLIST.removed.$(date +%Y%m%d%H%M%S)"
  echo "已卸载 $LABEL"
  exit 0
fi

[ -x "$ENTRY" ] || chmod +x "$ENTRY"
mkdir -p "$(dirname "$PLIST")"

cat > "$PLIST" <<PLIST_EOF
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>Label</key><string>$LABEL</string>
  <key>ProgramArguments</key>
  <array>
    <string>/bin/bash</string>
    <string>$ENTRY</string>
  </array>
  <key>WorkingDirectory</key><string>$REPO_ROOT</string>
  <key>EnvironmentVariables</key>
  <dict>
    <key>PATH</key>
    <string>/usr/local/bin:/opt/homebrew/bin:$HOME/.npm-global/bin:/usr/bin:/bin:/usr/sbin:/sbin</string>
    <key>HOME</key><string>$HOME</string>
    <key>GH_REPO</key><string>sheying2013/cc-switch</string>
  </dict>
  <key>StartCalendarInterval</key>
  <dict><key>Hour</key><integer>4</integer><key>Minute</key><integer>15</integer></dict>
  <key>StandardOutPath</key><string>/tmp/ccswitch-autosync.log</string>
  <key>StandardErrorPath</key><string>/tmp/ccswitch-autosync.log</string>
  <key>RunAtLoad</key><false/>
  <key>LowPriorityIO</key><true/>
</dict>
</plist>
PLIST_EOF

launchctl bootout "gui/$(id -u)/$LABEL" 2>/dev/null || true
launchctl bootstrap "gui/$(id -u)" "$PLIST"
launchctl print "gui/$(id -u)/$LABEL" | head -8
echo "已安装 $LABEL -> $PLIST"
