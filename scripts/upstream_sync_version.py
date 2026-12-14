#!/usr/bin/env python3
# =============================================================================
# cc switch live -- 把版本号对齐到上游最新 release tag
#
# 用法：
#   python3 scripts/upstream_sync_version.py 4.0.54
#   python3 scripts/upstream_sync_version.py --from-git      # 用 upstream/main 最近 tag
#
# 只改数字版本号，不动品牌字段（name / identifier / productName）。
# 退出码：0 正常（无论是否发生改动），1 参数或文件错误。
# =============================================================================

import json
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
VERSION_RE = re.compile(r'^\d+\.\d+\.\d+$')


def latest_upstream_version() -> str:
    try:
        tag = subprocess.check_output(
            ['git', 'describe', '--tags', '--abbrev=0', 'refs/remotes/upstream/main'],
            cwd=ROOT, text=True,
        ).strip()
    except subprocess.CalledProcessError as exc:
        sys.exit(f'cannot resolve upstream tag: {exc}')
    version = tag[1:] if tag.startswith('v') else tag
    if not VERSION_RE.match(version):
        sys.exit(f'unexpected upstream tag: {tag}')
    return version


def replace_first(path: Path, pattern: str, version: str) -> bool:
    text = path.read_text(encoding='utf-8')
    new_text, count = re.subn(pattern, lambda m: f'{m.group(1)}{version}{m.group(2)}', text, count=1, flags=re.M)
    if count == 0:
        sys.exit(f'version field not found in {path}')
    if new_text == text:
        return False
    path.write_text(new_text, encoding='utf-8')
    return True


def update_cargo_lock(version: str) -> bool:
    path = ROOT / 'src-tauri' / 'Cargo.lock'
    text = path.read_text(encoding='utf-8')
    pattern = re.compile(
        r'(\[\[package\]\]\nname = "cc-switch"\nversion = ")[^"]+(")',
        re.M,
    )
    new_text, count = pattern.subn(lambda m: f'{m.group(1)}{version}{m.group(2)}', text, count=1)
    if count == 0:
        return False
    if new_text != text:
        path.write_text(new_text, encoding='utf-8')
    return new_text != text


def main() -> int:
    args = sys.argv[1:]
    if not args:
        print('usage: upstream_sync_version.py <x.y.z>|--from-git', file=sys.stderr)
        return 1
    if args[0] == '--from-git':
        version = latest_upstream_version()
    elif args[0] in ('-h', '--help'):
        print(__doc__ or 'align the numeric version with the upstream release tag')
        return 0
    else:
        version = args[0].lstrip('v')
    if not VERSION_RE.match(version):
        print(f'invalid version: {version}', file=sys.stderr)
        return 1

    changed = []
    if replace_first(ROOT / 'package.json', r'^(\s*"version":\s*")[^"]+(")', version):
        changed.append('package.json')
    if replace_first(ROOT / 'src-tauri' / 'tauri.conf.json', r'^(\s*"version":\s*")[^"]+(")', version):
        changed.append('src-tauri/tauri.conf.json')
    if replace_first(ROOT / 'src-tauri' / 'Cargo.toml', r'^(version = ")[^"]+(")', version):
        changed.append('src-tauri/Cargo.toml')
    if update_cargo_lock(version):
        changed.append('src-tauri/Cargo.lock')

    # 结构校验：坏掉的 JSON 会让前端构建直接失败，这里先拦一刀。
    for rel in ('package.json', 'src-tauri/tauri.conf.json'):
        json.loads((ROOT / rel).read_text(encoding='utf-8'))

    if changed:
        print(f'version -> {version} ({len(changed)} file(s))')
        for rel in changed:
            print(f'  {rel}')
    else:
        print(f'version already {version}')
    return 0


if __name__ == '__main__':
    raise SystemExit(main())
