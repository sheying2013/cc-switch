# 上游同步（全自动，保留本仓库的删减与定制）

本仓库基于 [farion1231/cc-switch](https://github.com/farion1231/cc-switch)，但移除了
MCP / Skills / Prompt 全部功能、设置-认证、赞助与推广信息，并改名 `cc switch live`。

直接从 GitHub 点 **Sync fork** 会把这些东西全部带回来。本仓库自带一条全自动同步流水线，
**上游一有更新就会自动合并、自动剥离回流代码、自动推送**，不需要人工介入。

```
上游更新
  └─> fetch
      └─> merge
          └─> 按清单保留本仓库的删除/定制
              └─> 循环自动剥离回流代码（最多 5 轮）
                  ├─ 扫描无残留 -> 先跑 CI，成功后才推 main
                  └─ 仍有残留   -> 开 PR（main 不受影响）
```

## 调度

`.github/workflows/upstream-sync.yml`

- **每 3 小时自动检查一次上游**（`cron: "0 */3 * * *"`；GitHub 对 fork 的定时任务
  常有几分钟到几十分钟的延迟，不要指望整点）
- 也可以在 Actions 页面手动触发，三个开关：
  `base_ref` 换比较基线、`dry_run` 只出报告不动分支、
  `force_build` 即使没有新提交也重新出一次包

## 自动出包

不需要另外点「build」：只要同步是干净的，整条链路自己走完。

```
合并上游 + 剥离回流代码
  └─> 版本号对齐上游最新 tag（scripts/upstream_sync_version.py）
      └─> commit: chore(release): bump to v<版本>
          └─> 推 upstream-sync 分支
              └─> dispatch ci.yml 校验（等结果，不等就算失败）
                  └─> CI 绿了 fast-forward main
                      └─> dispatch build-macos-x64.yml
                          └─> Release: cc-switch-live-<版本>-x64
```

版本号只在**真的变了**的时候才提交；`force_build` 用来重发同一个版本。
云编译走 `.github/workflows/build-macos-x64.yml`，ad-hoc 签名，产物挂到上面那个 tag。

## 自动判定

| 脚本退出码 | 含义                       | 流水线动作                                      |
| ---------- | -------------------------- | ----------------------------------------------- |
| `0`        | 自动剥离后无残留           | 推送同步分支，显式运行 CI；CI 成功后再推 main   |
| `2`        | 存在无法安全自动剥离的残留 | 推送 `upstream-sync` 分支并开 PR，main 不受影响 |
| `1`        | 用法/环境错误              | 工作流失败                                      |

`0` 这条路径就是「无人值守」：上游合并进来、被删功能被剥离掉、结果直接进 main。

## 自动剥离做什么

`scripts/upstream_sync_cleanup.py` 会循环执行，直到扫描不再发现回流：

1. **删除上游新增的已删功能文件**（含清单 `del` 规则与「新增且含回流 token」的文件）
2. **删除死模块声明** `mod new_mcp_thing;`（指向已不存在文件的声明）
3. **删除命令注册行** `commands::get_mcp_status,`
4. **删除已删功能的顶层函数/结构体** `pub fn get_mcp_status(...) { ... }`
5. **删除引用了已删模块的 import 行** `use crate::mcp::...;`
6. **删除前端引用了已删组件的 import 与已删类型定义**

### 明确的保护名单

下面的代码是**故意保留**的，自动化绝不会删（有专门的白名单与回归验证）：

| 保留内容                                                                           | 原因                                      |
| ---------------------------------------------------------------------------------- | ----------------------------------------- |
| `claude_mcp.rs` 的 onboarding 函数                                                 | 「跳过 Claude Code 初次安装确认」仍在用   |
| `AuthSettingsPanel` / `AuthCenterPanel` / `CodexAuthSettings`                      | 供应商弹窗里的 OAuth 登录，不是设置页认证 |
| `grok_config.rs` / `hermes_config.rs` / `opencode_config.rs` 里的 MCP 配置读写函数 | 供应商配置适配，不是被删的 MCP 管理功能   |
| `tests/golden/main.rs` 的 `mod support;`                                           | 用 `#[path]` 指定路径，不是死引用         |

## 本地手动同步

```bash
scripts/upstream-sync.sh --dry-run              # 只看计划
scripts/upstream-sync.sh                        # 同步到 upstream-sync 分支
scripts/upstream-sync.sh --base refs/remotes/upstream/main
```

退出码同上：`0` 干净，`2` 需人工复核，`1` 错误。

## 报告

每次同步都会写 `.upstream-sync/report.md`（被 gitignore）：

| 区块               | 含义                                         |
| ------------------ | -------------------------------------------- |
| 本次同步的上游提交 | 带进来的上游提交                             |
| 自动处理结果       | 删了哪些、哪些文件保留了本仓库版本、剩余冲突 |
| 待人工处理的冲突   | 清单没覆盖的冲突                             |
| 待人工复核的集成点 | 自动剥离后仍残留的回流代码                   |

`.upstream-sync/cleanup.log` 记录每一步自动剥离了哪一行的什么内容。

## 维护过滤清单

`.github/upstream-sync.conf`，纯文本：

```ini
[section]
name=deleted-feature-modules
action=del          # del | keep-deleted | redact | brand | follow
reason=删除原因（只用于报告）
path=src-tauri/src/mcp/**     # 一行一个路径或 glob
```

- 又删了别的功能：新增一个 `action=del` 的 section。
- 某个文件想回归上游实现：放进 `action=follow`。
- `path` 支持 `*`、`?`、`[]`、`**`。

改完先跑 `scripts/upstream-sync.sh --dry-run` 看解析结果。

## 出站代理定制的行为验收

传输层、连接池或供应商表单发生上游改动时，还必须按
[出站代理代码说明与回归验证](outbound-proxy-code-overview-zh.md) 执行协议与选路测试。
`outbound-transport-customizations` 保护冲突内容；仅编译通过或看到 CONNECT 200 均不算代理可用。

## 测试隔离（FORK_QUARANTINED_SUITES）

本仓库删掉了设置-认证（Auth Center）入口与 MCP/Skills/Prompt 页面，部分表单仍保留 4.0.45 的实现；上游对应测试断言的是认证中心绑定流程与重构后的表单结构。这些套件无法通过，也不代表产品缺陷，因此统一列在 `vitest.workspace.ts` 的 `FORK_QUARANTINED_SUITES` 里，由 jsdom 项目 exclude，测试文件本身保留在仓库中。

- 触发条件：某测试断言的功能在本仓库已被删减，或断言的 UI 结构与本仓库保留的表单实现不一致。
- 处理方式：把文件加进 `FORK_QUARANTINED_SUITES`，并在 `.github/upstream-sync.conf` 的 `fork-ui-test-suites`（action=redact）里登记，保证下次同步不会被上游版本覆盖。
- 恢复条件：该功能回到本仓库，或表单实现与上游对齐后，从两处清单里删掉即可。
- 当前隔离 14 个套件：Auth Center 绑定类（Codebuddy / WorkBuddy / Copilot / KimiAddProviderDialog / ProviderForm.codexManagedAccount）、表单重构类（CodexFormFields 两个、ProviderForm.addDraftProjection、ProviderForm.codexCatalog、ProviderForm.presetRows.golden、UniversalProviderFormModal）、配额与深链 UI（SubscriptionQuotaFooter、DeepLinkImportDialog）、设置与集成（useSettings、integration/App）。

## 本机自动同步（GitHub Actions 被禁用时的兜底）

2026-12 起，GitHub 在本 fork（`sheying2013/cc-switch`）上把 Actions 关掉了：
`gh workflow run` 返回 `HTTP 422: Actions has been disabled for this repository`，
push 也不再触发工作流；同账号的其他非 fork 仓库 Actions 正常。仓库设置里
`GET /actions/permissions` 仍报 `enabled: true`，`PUT` 改回 true、逐个
`PUT /actions/workflows/{id}/enable` 都不生效，属平台侧限制。

因此同步与出包改为在本机完成，三个脚本对应原来两条工作流：

| 脚本 | 对应工作流 | 作用 |
| --- | --- | --- |
| `scripts/autosync-local.sh` | `upstream-sync.yml` | fetch upstream → 合并并保留删减/品牌 → 版本对齐 → 推 `upstream-sync` → 门禁 → 快进 `main` → 出包 |
| `scripts/publish-macos-x64.sh` | `build-macos-x64.yml` | 本机 `pnpm tauri build --target x86_64-apple-darwin`，收集 dmg/zip/ARCH/CODESIGN，`gh release` 上传 |
| `scripts/install-local-autosync.sh` | `schedule: cron` | 装 launchd `com.ccswitch.autosync`，每天 04:15 跑一次；`--uninstall` 卸载 |

- 门禁与 CI 等价：`pnpm typecheck`、`pnpm test:unit`、`pnpm knip`、`cargo check`；
  `--skip-tests` 可只跑 typecheck + cargo check。
- 全流程日志：`.upstream-sync/local-autosync.log`；launchd 层日志 `/tmp/ccswitch-autosync.log`。
- 退出码沿用同步脚本：0 完成/已是最新，2 需要人工复核（分支已保留、不会进 main），1 失败。
- 出包要求本机是 x86_64 macOS 且已装 Rust/Node/pnpm；产物 tag 为
  `cc-switch-live-<version>-x64`，与既有 Release 命名一致。
- Actions 恢复后想回云端：`scripts/install-local-autosync.sh --uninstall`，再
  `gh workflow run upstream-sync.yml` 即可，两边逻辑互不冲突。

## 已知边界

- **编译由云编译把关，不在同步脚本里做。** 脚本只保证「代码结构与本仓库的删减一致」；
  合并结果先推分支、dispatch `.github/workflows/ci.yml` 校验，**CI 红了不会进 main**，
  也就不会出包。上游改动的语义问题只能在 CI 日志里定位，需要人工介入。
- **合并冲突时以本仓库为准，且不报错。** `redact` / `brand` 节里的文件（`src/types.ts`、
  `src-tauri/src/app_config.rs`、`src-tauri/src/lib.rs`、`src/i18n/locales/*.json` 等）
  一旦上游新增字段或依赖，本仓库的旧版本会让上层代码编译不过。最近一次（v4.0.54）
  就是这种形态：前端 `types.ts` 缺上游新字段导致 193 个 TS 错误。**处理原则是让这些
  文件向上游靠拢、只把本仓库的定制字段补回去**，而不是继续把上游新功能往外剥。
- **上游改进同名文件会被放弃。** `lib.rs`、`app_config.rs` 这类文件是「冲突时保留本仓库版本」，
  上游对它们的改动会被丢弃并记在报告里。这是刻意的取舍。
- **扫描基于符号名。** 上游若用全新名字重新实现同类功能，扫描抓不到，需要靠 CI 或人工复审。
- **历史文档不参与判定。** `CHANGELOG.md`、`docs/release-notes/**` 中的上游地址与赞助记录按约定保留。
