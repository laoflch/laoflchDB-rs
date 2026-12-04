//! laoflchdb_distributed_object_store
//!
//! 分布式对象存储网关：每个网关节点提供完整 S3 协议接入，
//! 对象按固定大小分块后通过一致性哈希放置到全部 raw_store 节点，
//! 元数据统一写入现有 Raft 集群。

pub mod backend;
pub mod chunk_io;
pub mod config;
pub mod error;
pub mod placement;
pub mod raft_meta;
pub mod registry;
pub mod s3_protocol;

use backend::DistributedObjectStore;
use config::DistributedObjectStoreConfig;
use laoflchdb_raw_store_service::client::RawStoreClientPool;
use raft_meta::RaftMetaClient;
use registry::RawStoreRegistry;
use s3_protocol::S3Config;
use std::sync::Arc;

/// 启动分布式 S3 网关
pub async fn start_distributed_object_store(
    config: DistributedObjectStoreConfig,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    if config.listen_addr.trim().is_empty() {
        return Err("distributed_object_store.listen_addr 不能为空".into());
    }

    let pool = Arc::new(RawStoreClientPool::new());
    let registry = Arc::new(RawStoreRegistry::new(&config, pool.clone()).await);
    let _refresh = registry
        .clone()
        .spawn_refresh(config.registry_refresh_secs);

    // 接入节点注册到 node_registry（键前缀 a\0），供运维侧发现全部网关实例
    if let Some(reg_cfg) = &config.raft_registry {
        if config.node_id > 0 && !config.advertise_addr.trim().is_empty() {
            let _access_reg = spawn_access_registration(
                reg_cfg.clone(),
                config.node_id,
                config.advertise_addr.clone(),
            );
        } else {
            log::warn!("access 节点未配置 node_id / advertise_addr，跳过 node_registry 注册");
        }
    }

    let meta = RaftMetaClient::new(
        config.raft_meta.endpoints.clone(),
        config.raft_meta.group_id.clone(),
    );

    let backend = Arc::new(DistributedObjectStore::new(
        meta,
        registry,
        pool,
        Arc::new(config.clone()),
    ));

    let s3_config = S3Config {
        access_key: config.s3_access_key.clone(),
        secret_key: config.s3_secret_key.clone(),
        region: config.s3_region.clone(),
    };
    let router = s3_protocol::create_s3_router(backend, s3_config);

    let listener = tokio::net::TcpListener::bind(&config.listen_addr).await?;
    log::info!("分布式 S3 网关启动: {}", config.listen_addr);
    axum::serve(listener, router).await?;
    Ok(())
}

/// 周期性把本 access 节点写入 node_registry（键前缀 a\0，与数据节点 d\0 区分）
fn spawn_access_registration(
    config: laoflchdb_raw_store_service::RaftRegistryConfig,
    node_id: u64,
    addr: String,
) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        if config.endpoints.is_empty() {
            log::warn!("access 未配置 raft_registry.endpoints，跳过 node_registry 注册");
            return;
        }
        let interval = config.register_interval_secs.max(1);
        loop {
            let entry = laoflchdb_raw_store_service::registry::RegistryEntry {
                node_id,
                addr: addr.clone(),
                updated_at: laoflchdb_raw_store_service::registry::now_secs(),
                kind: "access".to_string(),
                version: Some(env!("CARGO_PKG_VERSION").to_string()),
            };
            let key = laoflchdb_raw_store_service::registry::access_registry_key(node_id);
            match laoflchdb_raw_store_service::registry::put_registry_entry(&config, key, &entry)
                .await
            {
                Ok(()) => {
                    log::debug!("access 已注册到 node_registry: node_id={node_id}, addr={addr}")
                }
                Err(e) => log::warn!("access 注册失败: {e}"),
            }
            tokio::time::sleep(std::time::Duration::from_secs(interval)).await;
        }
    })
}

