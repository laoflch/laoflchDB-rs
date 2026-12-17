//! laoflchdb_raw_store_service
//!
//! raw_store 数据面节点的 gRPC 服务：把 chunk 直接落到本地文件系统。
//! 节点可通过现有 Raft KV 接口把自身地址注册到 `raw_registry` 组，供 S3 网关发现。

use laoflchdb_raw_storage_engine::{ChunkStorage, RawStorageConfig, RawStorageEngine};
use serde::Deserialize;
use std::sync::Arc;
use tonic::{Request, Response, Status};

pub mod client;
pub mod registry;

pub mod proto {
    tonic::include_proto!("laoflchdb.raw_store");
}

use proto::raw_store_service_server::{RawStoreService, RawStoreServiceServer};

/// gRPC 单条消息上限：默认 chunk 4MB + protobuf 开销，tonic 默认 4MB 会超限
const MAX_MESSAGE_SIZE: usize = 16 * 1024 * 1024;
use proto::{
    DeleteChunkRequest, DeleteChunkResponse, GetChunkRequest, GetChunkResponse, HealthRequest,
    HealthResponse, PutChunkRequest, PutChunkResponse, StatChunkRequest, StatChunkResponse,
};

/// raw_store 节点配置
#[derive(Debug, Clone, Deserialize)]
pub struct RawStoreConfig {
    #[serde(default)]
    pub enabled: bool,
    /// gRPC 监听地址
    #[serde(default = "default_address")]
    pub address: String,
    /// 节点编号（用于注册）
    #[serde(default)]
    pub node_id: u64,
    /// 对外可访问地址（注册到 Raft 的地址，形如 raw-store-1:29998）
    #[serde(default)]
    pub advertise_addr: String,
    /// chunk 文件根目录
    #[serde(default = "default_data_path")]
    pub data_path: String,
    #[serde(default = "default_true")]
    pub fsync: bool,
    #[serde(default = "default_shard_depth")]
    pub shard_depth: usize,
    /// 可选的 Raft 注册配置
    #[serde(default)]
    pub raft_registry: Option<RaftRegistryConfig>,
    /// 健康检测 HTTP 监听地址（默认 0.0.0.0:29980；留空或 off/disabled 可关闭）
    #[serde(default = "default_health_address")]
    pub health_address: String,
}

fn default_address() -> String {
    "0.0.0.0:29998".to_string()
}
fn default_health_address() -> String {
    "0.0.0.0:29980".to_string()
}
fn default_data_path() -> String {
    "./laoflch_raw_store".to_string()
}
fn default_true() -> bool {
    true
}
fn default_shard_depth() -> usize {
    2
}
fn default_register_interval() -> u64 {
    10
}

/// raw_store 向 Raft 注册自身的配置
#[derive(Debug, Clone, Deserialize)]
pub struct RaftRegistryConfig {
    /// Raft 节点 gRPC 地址列表
    pub endpoints: Vec<String>,
    /// 注册使用的 Raft 组
    #[serde(default = "default_registry_group")]
    pub group_id: String,
    #[serde(default = "default_register_interval")]
    pub register_interval_secs: u64,
}

fn default_registry_group() -> String {
    "node_registry".to_string()
}

/// raw_store gRPC 服务实现
pub struct RawStoreServiceImpl {
    engine: Arc<dyn ChunkStorage>,
    node_id: u64,
    address: String,
    advertise_addr: String,
    health_address: String,
}

impl RawStoreServiceImpl {
    pub fn from_config(
        config: &RawStoreConfig,
    ) -> Result<Arc<Self>, Box<dyn std::error::Error + Send + Sync>> {
        let engine = RawStorageEngine::new(&RawStorageConfig {
            root: config.data_path.clone(),
            fsync: config.fsync,
            shard_depth: config.shard_depth,
        })?;
        Ok(Arc::new(Self {
            engine: Arc::new(engine),
            node_id: config.node_id,
            address: config.address.clone(),
            advertise_addr: config.advertise_addr.clone(),
            health_address: config.health_address.clone(),
        }))
    }

    pub fn new(engine: Arc<dyn ChunkStorage>, node_id: u64, address: String, advertise_addr: String) -> Self {
        Self {
            engine,
            node_id,
            address,
            advertise_addr,
            health_address: default_health_address(),
        }
    }

    /// 健康检测 HTTP 监听地址；空串 / off / disabled / none 表示不启动
    pub fn health_address(&self) -> &str {
        &self.health_address
    }

    pub fn address(&self) -> &str {
        &self.address
    }

    pub fn advertise_addr(&self) -> &str {
        &self.advertise_addr
    }

    pub fn node_id(&self) -> u64 {
        self.node_id
    }
}

#[tonic::async_trait]
impl RawStoreService for RawStoreServiceImpl {
    async fn put_chunk(
        &self,
        request: Request<PutChunkRequest>,
    ) -> Result<Response<PutChunkResponse>, Status> {
        let req = request.into_inner();
        self.engine
            .put_chunk(&req.chunk_id, &req.data)
            .await
            .map_err(|e| Status::internal(format!("写入 chunk 失败: {e}")))?;
        Ok(Response::new(PutChunkResponse {
            success: true,
            message: String::new(),
        }))
    }

    async fn get_chunk(
        &self,
        request: Request<GetChunkRequest>,
    ) -> Result<Response<GetChunkResponse>, Status> {
        let req = request.into_inner();
        match self.engine.get_chunk(&req.chunk_id).await {
            Ok(Some(data)) => Ok(Response::new(GetChunkResponse {
                found: true,
                data,
                message: String::new(),
            })),
            Ok(None) => Ok(Response::new(GetChunkResponse {
                found: false,
                data: Vec::new(),
                message: "chunk 不存在".to_string(),
            })),
            Err(e) => Err(Status::internal(format!("读取 chunk 失败: {e}"))),
        }
    }

    async fn delete_chunk(
        &self,
        request: Request<DeleteChunkRequest>,
    ) -> Result<Response<DeleteChunkResponse>, Status> {
        let req = request.into_inner();
        self.engine
            .delete_chunk(&req.chunk_id)
            .await
            .map_err(|e| Status::internal(format!("删除 chunk 失败: {e}")))?;
        Ok(Response::new(DeleteChunkResponse {
            success: true,
            message: String::new(),
        }))
    }

    async fn stat_chunk(
        &self,
        request: Request<StatChunkRequest>,
    ) -> Result<Response<StatChunkResponse>, Status> {
        let req = request.into_inner();
        match self.engine.stat_chunk(&req.chunk_id).await {
            Ok(Some(stat)) => Ok(Response::new(StatChunkResponse {
                found: true,
                size: stat.size,
                sha256: stat.sha256.to_vec(),
            })),
            Ok(None) => Ok(Response::new(StatChunkResponse {
                found: false,
                size: 0,
                sha256: Vec::new(),
            })),
            Err(e) => Err(Status::internal(format!("查询 chunk 失败: {e}"))),
        }
    }

    async fn health(
        &self,
        _request: Request<HealthRequest>,
    ) -> Result<Response<HealthResponse>, Status> {
        self.engine
            .health()
            .await
            .map_err(|e| Status::internal(format!("raw_store 健康检查失败: {e}")))?;
        Ok(Response::new(HealthResponse {
            healthy: true,
            node_id: self.node_id,
            addr: self.advertise_addr.clone(),
        }))
    }
}

/// raw_store 健康检测 HTTP 地址是否被显式关闭
pub fn is_health_disabled(addr: &str) -> bool {
    let a = addr.trim().to_ascii_lowercase();
    a.is_empty() || matches!(a.as_str(), "off" | "disabled" | "none")
}

/// 启动 raw_store 独立健康检测 HTTP 端点（版本 / 启动时间 / 运行时长 / 服务与端口）
async fn start_health_http(addr: String) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let listener = tokio::net::TcpListener::bind(&addr).await?;
    log::info!("raw_store 健康检测端点启动: http://{}/health", addr);
    axum::serve(listener, laoflchdb_health::health_router()).await?;
    Ok(())
}

/// 启动 raw_store gRPC 服务
pub async fn start_raw_store_service(
    service: Arc<RawStoreServiceImpl>,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let addr: std::net::SocketAddr = service.address().parse()?;
    log::info!(
        "raw_store gRPC 服务启动: {} (node_id={}, advertise={})",
        addr,
        service.node_id(),
        service.advertise_addr()
    );

    // 健康检测 HTTP 端点：独立端口（默认 29980），与 gRPC 数据面并行
    if !is_health_disabled(service.health_address()) {
        let health_addr = service.health_address().to_string();
        tokio::spawn(async move {
            if let Err(e) = start_health_http(health_addr.clone()).await {
                log::error!("raw_store 健康检测端点错误 ({}): {}", health_addr, e);
            }
        });
    }

    tonic::transport::Server::builder()
        .max_frame_size(16 * 1024 * 1024 - 1)
        .add_service(
            RawStoreServiceServer::from_arc(service)
                // tonic 默认单条消息上限 4MB，而默认 chunk 为 4MB 加上 protobuf 开销会超限，
                // 这里放宽到 16MB，与客户端保持一致
                .max_decoding_message_size(MAX_MESSAGE_SIZE)
                .max_encoding_message_size(MAX_MESSAGE_SIZE),
        )
        .serve(addr)
        .await?;
    Ok(())
}
