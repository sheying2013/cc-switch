//! 全局出站代理相关命令
//!
//! 提供获取、设置和测试全局代理的 Tauri 命令。

use super::run_db_task;
use crate::proxy::http_client;
use crate::store::AppState;
use serde::Serialize;
use std::net::{Ipv4Addr, SocketAddrV4, TcpStream};
use std::sync::Mutex;
use std::time::Duration;

/// Inspect the selected outbound route without persisting or changing it.
#[tauri::command]
pub async fn diagnose_ip(url: String) -> Result<crate::services::ip_diagnostics::IpReport, String> {
    crate::services::ip_diagnostics::diagnose(&url).await
}

/// 获取全局代理 URL
///
/// 返回当前配置的代理 URL，null 表示直连。
#[tauri::command]
pub async fn get_global_proxy_url(
    state: tauri::State<'_, AppState>,
) -> Result<Option<String>, String> {
    let result = run_db_task(&state, |state| state.db.get_global_proxy_url()).await?;
    log::debug!(
        "[GlobalProxy] [GP-010] Read from database: {}",
        result
            .as_ref()
            .map(|u| http_client::mask_url(u))
            .unwrap_or_else(|| "None".to_string())
    );
    Ok(result)
}

/// 设置全局代理 URL
///
/// - 传入非空字符串：启用代理
/// - 传入空字符串：清除代理（直连）
///
/// 执行顺序：先验证 → 写 DB → 再应用
/// 这样确保 DB 写失败时不会出现运行态与持久化不一致的问题
#[tauri::command]
pub async fn set_global_proxy_url(
    state: tauri::State<'_, AppState>,
    url: String,
) -> Result<(), String> {
    // 调试：显示接收到的 URL 信息（不包含敏感内容）
    let has_auth = url.contains('@') && (url.starts_with("http://") || url.starts_with("socks"));
    log::debug!(
        "[GlobalProxy] [GP-011] Received URL: length={}, has_auth={}",
        url.len(),
        has_auth
    );

    let url_opt = if url.trim().is_empty() {
        None
    } else {
        Some(url.as_str())
    };

    // 1. 先验证代理配置是否有效（不应用）
    http_client::validate_proxy(url_opt)?;

    // 保存和应用必须按相同顺序完成，避免运行态与数据库记录不一致。
    static PROXY_UPDATE: Mutex<()> = Mutex::new(());
    let stored = url_opt.map(str::to_owned);
    run_db_task(&state, move |state| {
        let _update = PROXY_UPDATE
            .lock()
            .map_err(|_| "Failed to lock global proxy update".to_string())?;
        state
            .db
            .set_global_proxy_url(stored.as_deref())
            .map_err(|e| e.to_string())?;
        http_client::apply_proxy(stored.as_deref())
    })
    .await?;

    log::info!(
        "[GlobalProxy] [GP-009] Configuration updated: {}",
        url_opt
            .map(http_client::mask_url)
            .unwrap_or_else(|| "direct connection".to_string())
    );

    Ok(())
}

/// 按数据库里存的值重新应用进程级出站代理。
///
/// 导入配置、批量写库这类绕过 `set_global_proxy_url` 的路径改完代理后调用，
/// 让运行态与数据库记录保持一致。
pub(crate) fn reload_global_proxy_from_db(
    db: &crate::database::Database,
) -> Result<(), String> {
    let stored = db.get_global_proxy_url().map_err(|e| e.to_string())?;
    if let Err(error) = http_client::apply_proxy(stored.as_deref()) {
        // 应用失败时回到直连，避免进程停在半配置状态。
        let _ = http_client::apply_proxy(None);
        return Err(error);
    }
    Ok(())
}

/// 获取全局代理是否启用链式代理
#[tauri::command]
pub fn get_global_proxy_chaining(state: tauri::State<'_, AppState>) -> Result<bool, String> {
    state
        .db
        .get_global_proxy_chaining()
        .map_err(|e| e.to_string())
}

/// 设置全局代理是否启用链式代理（全局出站代理作为供应商单独代理的前置）
#[tauri::command]
pub fn set_global_proxy_chaining(
    state: tauri::State<'_, AppState>,
    enabled: bool,
) -> Result<(), String> {
    state
        .db
        .set_global_proxy_chaining(enabled)
        .map_err(|e| e.to_string())?;
    http_client::set_proxy_chaining(enabled);
    Ok(())
}

/// 代理测试结果
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct ProxyTestResult {
    /// 是否连接成功
    pub success: bool,
    /// 延迟（毫秒）
    pub latency_ms: u64,
    /// 错误信息
    pub error: Option<String>,
}

/// 测试代理连接
///
/// 通过指定的代理 URL 发送测试请求，返回连接结果和延迟。
/// 使用多个测试目标，任一成功即认为代理可用。
/// 测试出站代理连接（支持单代理或前置链式代理）
#[tauri::command]
pub async fn test_outbound_proxy(
    front_proxy: Option<String>,
    proxy_url: String,
) -> Result<ProxyTestResult, String> {
    if proxy_url.trim().is_empty() {
        return Err("Proxy URL is empty".to_string());
    }

    let front_ref = front_proxy.as_deref().filter(|s| !s.trim().is_empty());
    match crate::proxy::hyper_client::test_proxy_chain(front_ref, proxy_url.trim()).await {
        Ok(latency_ms) => Ok(ProxyTestResult {
            success: true,
            latency_ms,
            error: None,
        }),
        Err(e) => Ok(ProxyTestResult {
            success: false,
            latency_ms: 0,
            error: Some(e.to_string()),
        }),
    }
}

/// 测试代理连接（兼容已有调用）
#[tauri::command]
pub async fn test_proxy_url(url: String) -> Result<ProxyTestResult, String> {
    test_outbound_proxy(None, url).await
}

/// 出站代理状态信息
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct UpstreamProxyStatus {
    /// 是否启用代理
    pub enabled: bool,
    /// 代理 URL
    pub proxy_url: Option<String>,
}

/// 检测到的代理信息
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectedProxy {
    /// 代理 URL
    pub url: String,
    /// 代理类型 (http/socks5)
    pub proxy_type: String,
    /// 端口
    pub port: u16,
}

/// 常见代理端口配置
/// 格式：(端口, 主要类型, 是否同时支持 http 和 socks5)
/// 对于 mixed 端口，会同时返回两种协议供用户选择
const PROXY_PORTS: &[(u16, &str, bool)] = &[
    (7890, "http", true),     // Clash (mixed mode)
    (7891, "socks5", false),  // Clash SOCKS only
    (1080, "socks5", false),  // 通用 SOCKS5
    (8080, "http", false),    // 通用 HTTP
    (8888, "http", false),    // Charles/Fiddler
    (3128, "http", false),    // Squid
    (10808, "socks5", false), // V2Ray SOCKS
    (10809, "http", false),   // V2Ray HTTP
];

/// 扫描本地代理
///
/// 检测常见端口是否有代理服务在运行。
/// 使用异步任务避免阻塞 UI 线程。
#[tauri::command]
pub async fn scan_local_proxies() -> Vec<DetectedProxy> {
    // 使用 spawn_blocking 避免阻塞主线程
    tokio::task::spawn_blocking(|| {
        let mut found = Vec::new();

        for &(port, primary_type, is_mixed) in PROXY_PORTS {
            let addr = SocketAddrV4::new(Ipv4Addr::LOCALHOST, port);
            if TcpStream::connect_timeout(&addr.into(), Duration::from_millis(100)).is_ok() {
                // 添加主要类型
                found.push(DetectedProxy {
                    url: format!("{primary_type}://127.0.0.1:{port}"),
                    proxy_type: primary_type.to_string(),
                    port,
                });
                // 对于 mixed 端口，同时添加另一种协议
                if is_mixed {
                    let alt_type = if primary_type == "http" {
                        "socks5"
                    } else {
                        "http"
                    };
                    found.push(DetectedProxy {
                        url: format!("{alt_type}://127.0.0.1:{port}"),
                        proxy_type: alt_type.to_string(),
                        port,
                    });
                }
            }
        }

        found
    })
    .await
    .unwrap_or_default()
}
