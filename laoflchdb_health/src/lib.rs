//! laoflchdb 统一健康检测信息。
//!
//! 同一进程内维护一份全局健康状态：
//! - `main()` 入口调用 [`init`] 记录 laoflchdb 版本、构建变体与进程启动时间；
//! - 主程序启动流程通过 [`set_node`] / [`add_service`] / [`set_health_endpoints`]
//!   登记本节点角色、节点编号与已启动服务（类型、协议、监听地址与端口）；
//! - 任意节点的 HTTP 健康端点直接调用 [`envelope`] 或挂载 [`health_router`]，
//!   得到统一格式的响应：
//!
//! ```json
//! {
//!   "success": true,
//!   "message": "",
//!   "data": {
//!     "healthy": true,
//!     "status": "UP",
//!     "version": "0.1.16+717cb41",
//!     "build_variant": "cpu",
//!     "features": [],
//!     "feature_note": "纯 CPU 构建：...",
//!     "rust_version": "1.95.0",
//!     "node_role": "raft",
//!     "node_id": "1",
//!     "hostname": "raft-node-1",
//!     "pid": 1,
//!     "start_time": "2026-12-17T02:00:00Z",
//!     "start_time_unix": 1765936800,
//!     "current_time": "2026-12-17T07:30:00Z",
//!     "current_time_unix": 1765956600,
//!     "uptime_seconds": 19800.12,
//!     "uptime": "5h 30m 0s",
//!     "services": [
//!       { "service": "rest", "protocol": "http", "listen": "0.0.0.0:18080", "port": 18080, "role": "rest_admin" }
//!     ],
//!     "health_endpoints": ["http://0.0.0.0:18080/health"],
//!     "details": { ... }
//!   }
//! }
//! ```

use axum::{
    routing::get,
    Json, Router,
};
use serde::Serialize;
use serde_json::{json, Value};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use time::format_description::well_known::Rfc3339;
use time::OffsetDateTime;

/// 已启动服务（协议入口）的描述
#[derive(Clone, Debug, Serialize)]
pub struct ServiceEndpoint {
    /// 服务类型：raft / raw_store / s3_access / rest / grpc / s3 / object_store ...
    pub service: String,
    /// 协议：grpc / http / s3
    pub protocol: String,
    /// 监听地址，如 `0.0.0.0:18080`
    pub listen: String,
    /// 监听端口（由 listen 解析；解析失败为 0）
    pub port: u16,
    /// 角色/实例名（可选），如 `rest_admin`、`raft-grpc`
    #[serde(skip_serializing_if = "Option::is_none")]
    pub role: Option<String>,
    /// 补充信息（可选），如 raft 组列表、数据目录
    #[serde(skip_serializing_if = "Option::is_none")]
    pub detail: Option<Value>,
}

impl ServiceEndpoint {
    pub fn new(service: impl Into<String>, protocol: impl Into<String>, listen: impl Into<String>) -> Self {
        let listen = listen.into();
        let port = listen
            .rsplit(':')
            .next()
            .and_then(|p| p.trim().parse::<u16>().ok())
            .unwrap_or(0);
        Self {
            service: service.into(),
            protocol: protocol.into(),
            listen,
            port,
            role: None,
            detail: None,
        }
    }

    pub fn with_role(mut self, role: impl Into<String>) -> Self {
        let role = role.into();
        if !role.trim().is_empty() {
            self.role = Some(role);
        }
        self
    }

    pub fn with_detail(mut self, detail: Value) -> Self {
        self.detail = Some(detail);
        self
    }
}

/// 构建元信息（由主程序入口传入）
#[derive(Clone, Debug)]
pub struct BuildMeta {
    /// laoflchdb 版本（含 git commit 后缀，如 `0.1.16+717cb41`）
    pub version: String,
    /// 构建变体：cuda / cpu
    pub build_variant: String,
    /// 编译期启用的 Cargo feature 列表
    pub features: Vec<String>,
    /// 变体说明
    pub feature_note: String,
    /// Rust 编译器版本
    pub rust_version: String,
}

#[derive(Debug)]
struct State {
    version: String,
    build_variant: String,
    features: Vec<String>,
    feature_note: String,
    rust_version: String,
    start_time: SystemTime,
    node_role: String,
    node_id: Option<String>,
    details: Option<Value>,
    services: Vec<ServiceEndpoint>,
    health_endpoints: Vec<String>,
    initialized: bool,
}

impl State {
    fn empty() -> Self {
        let now = SystemTime::now();
        Self {
            version: "unknown".to_string(),
            build_variant: "unknown".to_string(),
            features: Vec::new(),
            feature_note: String::new(),
            rust_version: String::new(),
            start_time: now,
            node_role: "unknown".to_string(),
            node_id: None,
            details: None,
            services: Vec::new(),
            health_endpoints: Vec::new(),
            initialized: false,
        }
    }
}

fn state() -> &'static Mutex<State> {
    static STATE: OnceLock<Mutex<State>> = OnceLock::new();
    STATE.get_or_init(|| Mutex::new(State::empty()))
}

/// 非 Linux 平台或读取失败时退回到模块内记录的当前时间
fn process_start_time(fallback: SystemTime) -> SystemTime {
    fn read_proc_start_time() -> Option<SystemTime> {
        let stat = std::fs::read_to_string("/proc/self/stat").ok()?;
        // 第 2 个字段 comm 可能包含空格和 ')'，从最后一个 ')' 之后开始切分
        let rparen = stat.rfind(')')?;
        let rest = stat.get(rparen + 2..)?;
        let fields: Vec<&str> = rest.split_whitespace().collect();
        // rest 的第 0 项是 state（总第 3 字段），总第 22 字段 starttime 对应下标 19
        let starttime_ticks: u64 = fields.get(19)?.parse().ok()?;

        let sys_stat = std::fs::read_to_string("/proc/stat").ok()?;
        let btime: u64 = sys_stat
            .lines()
            .find(|l| l.starts_with("btime "))
            .and_then(|l| l.split_whitespace().nth(1))
            .and_then(|v| v.parse().ok())?;

        // Linux /proc 的 USER_HZ 固定为 100
        let start_secs = btime + starttime_ticks / 100;
        Some(UNIX_EPOCH + Duration::from_secs(start_secs))
    }
    read_proc_start_time().unwrap_or(fallback)
}

fn hostname() -> String {
    if let Ok(h) = std::env::var("HOSTNAME") {
        if !h.trim().is_empty() {
            return h;
        }
    }
    std::fs::read_to_string("/proc/sys/kernel/hostname")
        .map(|s| s.trim().to_string())
        .unwrap_or_else(|_| "unknown".to_string())
}

/// 由 `main()` 入口调用：记录版本、构建变体与启动时间（仅首次生效）
pub fn init(meta: BuildMeta) {
    let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
    if st.initialized {
        return;
    }
    let now = SystemTime::now();
    st.version = meta.version;
    st.build_variant = meta.build_variant;
    st.features = meta.features;
    st.feature_note = meta.feature_note;
    st.rust_version = meta.rust_version;
    st.start_time = process_start_time(now);
    st.initialized = true;
}

/// 设置本节点角色与基础信息
///
/// - `role`：节点角色，如 raft / raw_store / s3_access / standalone
/// - `node_id`：节点编号（可选）
/// - `details`：角色相关的补充信息（可选）
pub fn set_node(role: impl Into<String>, node_id: Option<String>, details: Option<Value>) {
    let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
    st.node_role = role.into();
    st.node_id = node_id.filter(|s| !s.trim().is_empty());
    st.details = details;
}

/// 登记一个已启动的服务入口（相同 service + listen 去重）
pub fn add_service(endpoint: ServiceEndpoint) {
    let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
    if st
        .services
        .iter()
        .any(|s| s.service == endpoint.service && s.listen == endpoint.listen && s.protocol == endpoint.protocol)
    {
        return;
    }
    st.services.push(endpoint);
}

/// 设置健康检测访问地址列表（如 `http://0.0.0.0:18080/health`）
pub fn set_health_endpoints(endpoints: Vec<String>) {
    let mut st = state().lock().unwrap_or_else(|e| e.into_inner());
    st.health_endpoints = endpoints;
}

fn format_rfc3339(t: SystemTime) -> String {
    OffsetDateTime::from(t)
        .format(&Rfc3339)
        .unwrap_or_else(|_| String::new())
}

fn unix_secs(t: SystemTime) -> u64 {
    t.duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

fn human_duration(secs: f64) -> String {
    let total = secs.max(0.0) as u64;
    let days = total / 86400;
    let hours = (total % 86400) / 3600;
    let minutes = (total % 3600) / 60;
    let seconds = total % 60;
    if days > 0 {
        format!("{days}d {hours}h {minutes}m {seconds}s")
    } else if hours > 0 {
        format!("{hours}h {minutes}m {seconds}s")
    } else if minutes > 0 {
        format!("{minutes}m {seconds}s")
    } else {
        format!("{seconds}s")
    }
}

/// 健康检测数据主体（`data` 字段）
#[derive(Clone, Debug, Serialize)]
pub struct HealthReport {
    /// 进程存活并可响应即视为健康
    pub healthy: bool,
    pub status: String,
    /// laoflchdb 版本（含 commit 后缀）
    pub version: String,
    pub build_variant: String,
    pub features: Vec<String>,
    pub feature_note: String,
    #[serde(skip_serializing_if = "String::is_empty")]
    pub rust_version: String,
    /// 节点角色：raft / raw_store / s3_access / standalone
    pub node_role: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub node_id: Option<String>,
    pub hostname: String,
    pub pid: u32,
    /// 进程启动时间（RFC3339，UTC）
    pub start_time: String,
    pub start_time_unix: u64,
    /// 当前服务时间（RFC3339，UTC）
    pub current_time: String,
    pub current_time_unix: u64,
    /// 服务运行时长（秒）
    pub uptime_seconds: f64,
    /// 服务运行时长（可读文本，如 `5h 30m 0s`）
    pub uptime: String,
    /// 已启动服务清单（类型、协议、监听地址与端口）
    pub services: Vec<ServiceEndpoint>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub health_endpoints: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub details: Option<Value>,
}

/// 采集当前健康状态快照
pub fn snapshot() -> HealthReport {
    let st = state().lock().unwrap_or_else(|e| e.into_inner());
    let now = SystemTime::now();
    let uptime = now.duration_since(st.start_time).unwrap_or_default().as_secs_f64();
    HealthReport {
        healthy: true,
        status: "UP".to_string(),
        version: st.version.clone(),
        build_variant: st.build_variant.clone(),
        features: st.features.clone(),
        feature_note: st.feature_note.clone(),
        rust_version: st.rust_version.clone(),
        node_role: st.node_role.clone(),
        node_id: st.node_id.clone(),
        hostname: hostname(),
        pid: std::process::id(),
        start_time: format_rfc3339(st.start_time),
        start_time_unix: unix_secs(st.start_time),
        current_time: format_rfc3339(now),
        current_time_unix: unix_secs(now),
        uptime_seconds: (uptime * 1000.0).round() / 1000.0,
        uptime: human_duration(uptime),
        services: st.services.clone(),
        health_endpoints: st.health_endpoints.clone(),
        details: st.details.clone(),
    }
}

/// 统一响应体（与 REST 接口的 ApiResponse 外壳一致）
pub fn envelope() -> Value {
    json!({
        "success": true,
        "message": "",
        "data": snapshot(),
    })
}

/// axum 处理器：返回统一健康检测 JSON
pub async fn health_handler() -> Json<Value> {
    Json(envelope())
}

/// 通用健康检测路由：`/health`、`/healthz`、`/_health`（GET / HEAD 均可）
///
/// S3 接入节点可直接 `merge` 到 S3 路由中；其中 `/_health` 不会与合法桶名冲突
/// （S3 桶名不允许以下划线开头）。
pub fn health_router() -> Router {
    Router::new()
        .route("/health", get(health_handler).head(health_handler))
        .route("/healthz", get(health_handler).head(health_handler))
        .route("/_health", get(health_handler).head(health_handler))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn service_endpoint_parses_port() {
        let ep = ServiceEndpoint::new("rest", "http", "0.0.0.0:18080").with_role("rest_admin");
        assert_eq!(ep.port, 18080);
        assert_eq!(ep.role.as_deref(), Some("rest_admin"));
    }

    #[test]
    fn snapshot_contains_meta_and_services() {
        init(BuildMeta {
            version: "9.9.9+test".into(),
            build_variant: "cpu".into(),
            features: vec![],
            feature_note: "test build".into(),
            rust_version: "1.95.0".into(),
        });
        set_node("raw_store", Some("7".into()), Some(json!({"data_path": "/app/raw_store"})));
        add_service(ServiceEndpoint::new("raw_store", "grpc", "0.0.0.0:29998"));
        add_service(ServiceEndpoint::new("raw_store", "grpc", "0.0.0.0:29998")); // 去重
        set_health_endpoints(vec!["http://0.0.0.0:29980/health".into()]);

        let report = snapshot();
        assert!(report.healthy);
        assert_eq!(report.version, "9.9.9+test");
        assert_eq!(report.node_role, "raw_store");
        assert_eq!(report.node_id.as_deref(), Some("7"));
        assert_eq!(report.services.len(), 1);
        assert_eq!(report.services[0].port, 29998);
        assert!(!report.start_time.is_empty());
        assert!(report.uptime_seconds >= 0.0);

        let env = envelope();
        assert_eq!(env["success"], true);
        assert_eq!(env["data"]["version"], "9.9.9+test");
        assert_eq!(env["data"]["services"][0]["port"], 29998);
    }
}