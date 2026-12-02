# 出站代理代码说明与回归验证

## 适用范围

本文说明路由服务的供应商出站代理、全局出站代理、链式代理和连通性检测。原生客户端直连模式的请求由原生客户端自己发出，本字段不会替客户端修改系统网络配置。

## 选路契约

| 全局代理 | 供应商 `meta.outboundProxyUrl` | 链式开关 | 实际链路 |
| --- | --- | --- | --- |
| 未设置 | 未设置 | 任意 | 保留原有直连/系统代理行为 |
| 已设置 | 未设置 | 任意 | 应用 → 全局代理 → API |
| 未设置 | 已设置 | 任意 | 应用 → 供应商代理 → API |
| 已设置 | 已设置 | 关闭 | 应用 → 供应商代理 → API |
| 已设置 | 已设置 | 开启 | 应用 → 全局代理 → 供应商代理 → API |

全局代理沿用本机地址绕过规则。显式配置的供应商代理优先于全局代理；配置错误、认证失败、超时、连接中断均直接报错，不得缩短链路或回退直连。

## 代码链路

1. `BasicFormFields.tsx` 提供代理 URL 输入和测试按钮；各供应商表单负责从 metadata 初始化、保存和清空该字段。
2. `proxy/http_client.rs::outbound_proxies()` 是共享选路契约，转发器与供应商卡片连通性检测使用同一规则。
3. `proxy/forwarder/send.rs::send_upstream()` 选定终端代理和全局前置后，按 `send_request(..., proxy_url, front_proxy_url)` 参数顺序调用传输层。
4. `proxy/hyper_client.rs::send_request()`：只要有显式代理，就走原始 HTTP/1.1 传输，即便请求没有原始 header casing 信息也不能进入无代理 fallback。缺失 `Host` 时按 URI 补全。
5. `proxy/outbound.rs`：先验证全部 hop，再仅对第一跳建立 TCP；每跳按自身 URL 协议握手，HTTPS 代理在该跳单独套 TLS，之后发 HTTP CONNECT 或 SOCKS5 握手。
6. 目标为 HTTPS 时，最后再做目标 TLS。`ProxyStream` 支持嵌套 TLS，并保留最底层 socket 写入计数，继续防止已经发送的 POST 被不安全重放。
7. `upstream_pool` 继续复用连接。池键包含目标和完整有序代理链（多跳使用 JSON 序列化），不同前置、凭据或链路不能串池。

### 协议与认证

- HTTP：CONNECT；HTTPS：先与该代理做 TLS，再 CONNECT。
- SOCKS5：RFC 1928 CONNECT，支持无认证和 RFC 1929 用户名/密码认证。
- 有凭据时仅声明 username/password 一种认证方式，避免部分认证端点拒绝多方法 greeting。
- userinfo 百分号解码；用户名/密码超出 SOCKS5 单字节长度限制时提前报错。
- `socks5://` 本地解析目标；`socks5h://` 将目标域名交给代理解析。IPv4/IPv6 使用对应 ATYP。
- CONNECT 响应头受总字节数和行数限制，读取不能吞掉隧道后续的 SOCKS/TLS 数据或服务端 banner。
- 错误和日志不包含代理用户名/密码。真实节点只由测试环境变量注入，禁止写入源码或提交。

## 检测语义

- 全局设置和供应商表单“测试连接”：`test_proxy_url` / `test_outbound_proxy` → `test_proxy_chain` → 与真实转发同一个 `send_request`。
- 探测 `https://www.gstatic.com/generate_204`，完整执行 TCP、代理认证、每跳 TLS、目标 TLS、HTTP 请求和响应；只有成功/重定向才通过。不是仅凭 CONNECT 200 判定可用。
- 探测整体限时 10 秒，包含建连、握手和响应，不是只给最后一次读取设超时。
- 供应商卡片连通检测：`services/stream_check.rs` 使用相同代理选路，但保持“目标返回任意 HTTP 状态即证明可达”的既有语义；不带供应商 API key、不调用付费模型、不跟随重定向。
- 模型列表、额度等辅助调用仍由 `http_client` 的全局客户端管理；无供应商字段的调用不宣称支持表单级独立链路。

## 本轮修复的回归

- 上游合并遗漏 SOCKS5 分支，给 SOCKS5 服务发送了 ASCII `CONNECT`（首字节 `0x43`，而非 SOCKS5 的 `0x05`），导致对端断开。
- 转发器传参把全局前置与终端代理反转。
- 没有原始请求头 casing 时，传输 fallback 绕过显式代理直连。
- HTTPS 后续代理跳未做该跳 TLS，CONNECT 读缓冲还可能丢隧道字节。
- Grok 表单代理默认值被错误合并到选预设的代码标签中；Copilot、CodeBuddy、WorkBuddy 的表单未将代理字段写回 metadata。
- 供应商卡片连通检测未采用供应商独立代理，导致测试与实际转发链路不一致。

## 验证入口

本地假代理只监听动态 loopback 端口，不读取用户数据库和 key：

```bash
cd src-tauri
cargo test --lib proxy::hyper_client::transport_tests -- --test-threads=1
cargo test --lib proxy::outbound::tests -- --test-threads=1
cargo test --lib outbound_proxy_selection -- --test-threads=1
cargo test --all-targets -- --test-threads=1
cargo clippy --all-targets -- -D warnings
```

覆盖：认证/无认证 SOCKS5、HTTP Basic 百分号凭据、SOCKS5 DNS/IPv6、HTTP→SOCKS、SOCKS→HTTP、SOCKS→SOCKS、HTTPS→HTTPS→HTTPS、原始请求头保留、无 casing 时不直连、失败不旁路、连接池隔离/复用、认证异常/截断响应、CONNECT 后续字节保全和握手超时。

真实节点验证是默认忽略的显式 opt-in 测试，代理由环境变量 `CC_SWITCH_TEST_PROXY` 注入：

```bash
cargo test --lib live_outbound_proxy_checks_commands_clients_and_forwarder -- --ignored --nocapture
```

它分别调用两个测试命令、全局/供应商转发（两种 header 路径）、全局辅助客户端、卡片可达性检测以及 HTTP 前置→真实 SOCKS5 的链路。所有外部请求均经过给定代理；无 API key，无模型费用。测试凭据不写入文档。

前端验证：

```bash
pnpm run typecheck
pnpm run format:check
pnpm exec vitest run --no-file-parallelism
pnpm run build:renderer
```

上游同步过滤清单增加 `outbound-transport-customizations`。该清单仅保护冲突内容，不代替上面的行为验证；遇到传输层拆文件或连接池重构必须重新跑回归。
