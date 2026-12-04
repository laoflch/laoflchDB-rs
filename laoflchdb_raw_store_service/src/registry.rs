//! 集群节点向 Raft KV 注册自身地址（数据节点与接入节点共用 node_registry 组）。
//!
//! 键格式（前缀用类型全名，避免后续新增类型与单字母前缀冲突）：
//!   - `data\0{node_id}`：raw_store 数据节点
//!   - `access\0{node_id}`：s3-access 接入节点
//! 值为 [`RegistryEntry`] 的 JSON。S3 网关只把 `data\0` 前缀的条目用于一致性哈希环。

use crate::RaftRegistryConfig;
use laoflchdb_raft_service::proto::raft_kv_service_client::RaftKvServiceClient;
use laoflchdb_raft_service::proto::PutRequest;
use serde::{Deserialize, Serialize};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// 数据节点（raw_store）注册键前缀
pub const DATA_PREFIX: &str = "data\0";
/// 接入节点（s3-access）注册键前缀
pub const ACCESS_PREFIX: &str = "access\0";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RegistryEntry {
    pub node_id: u64,
    pub addr: String,
    pub updated_at: u64,
    /// 节点类型："data" / "access"
    #[serde(default)]
    pub kind: String,
    /// 版本或镜像 tag（可选，便于运维核对）
    #[serde(default)]
    pub version: Option<String>,
}

pub fn registry_key(node_id: u64) -> Vec<u8> {
    format!("{}{}", DATA_PREFIX, node_id).into_bytes()
}

pub fn access_registry_key(node_id: u64) -> Vec<u8> {
    format!("{}{}", ACCESS_PREFIX, node_id).into_bytes()
}


pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_secs()
}

/// 启动周期性注册任务
pub fn spawn_registration(
    config: RaftRegistryConfig,
    node_id: u64,
    addr: String,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        if addr.trim().is_empty() {
            log::warn!("raw_store 未配置 advertise_addr，跳过 Raft 注册");
            return;
        }
        if config.endpoints.is_empty() {
            log::warn!("raw_store 未配置 raft_registry.endpoints，跳过 Raft 注册");
            return;
        }

        let interval = config.register_interval_secs.max(1);
        loop {
            match put_registry(&config, node_id, &addr).await {
                Ok(()) => log::debug!("raw_store 已注册到 Raft: node_id={node_id}, addr={addr}"),
                Err(e) => log::warn!("raw_store 注册失败: {e}"),
            }
            tokio::time::sleep(Duration::from_secs(interval)).await;
        }
    })
}

async fn put_registry(
    config: &RaftRegistryConfig,
    node_id: u64,
    addr: &str,
) -> Result<(), String> {
    let entry = RegistryEntry {
        node_id,
        addr: addr.to_string(),
        updated_at: now_secs(),
        kind: "data".to_string(),
        version: None,
    };
    let value = serde_json::to_vec(&entry).map_err(|e| format!("序列化注册信息失败: {e}"))?;
    let key = registry_key(node_id);
    put_kv(config, key, value).await
}

/// 向 node_registry 组写入一条任意注册项（键前缀由调用方决定：`d\0` / `a\0`）
pub async fn put_registry_entry(
    config: &RaftRegistryConfig,
    key: Vec<u8>,
    entry: &RegistryEntry,
) -> Result<(), String> {
    let value = serde_json::to_vec(entry).map_err(|e| format!("序列化注册信息失败: {e}"))?;
    put_kv(config, key, value).await
}

async fn put_kv(
    config: &RaftRegistryConfig,
    key: Vec<u8>,
    value: Vec<u8>,
) -> Result<(), String> {
    let mut last_error = String::from("没有可用的 Raft endpoint");
    for endpoint in &config.endpoints {
        let url = if endpoint.starts_with("http://") || endpoint.starts_with("https://") {
            endpoint.clone()
        } else {
            format!("http://{endpoint}")
        };

        let mut client = match RaftKvServiceClient::connect(url).await {
            Ok(client) => client,
            Err(e) => {
                last_error = format!("连接 Raft endpoint {endpoint} 失败: {e}");
                continue;
            }
        };

        let request = PutRequest {
            key: key.clone(),
            value: value.clone(),
            group_id: config.group_id.clone(),
        };

        match client.put(request).await {
            Ok(resp) => {
                let resp = resp.into_inner();
                if resp.success {
                    return Ok(());
                }
                last_error = format!("Raft 写入注册信息失败: {}", resp.message);
            }
            Err(e) => {
                last_error = format!("Raft Put RPC 失败: {e}");
            }
        }
    }

    Err(last_error)
}
