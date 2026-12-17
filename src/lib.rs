pub mod db_engine;
pub mod service;
pub mod access;
pub mod server;
pub mod cli;
pub mod config;
pub mod init_data;

pub mod pb {
    pub mod rpc {
        tonic::include_proto!("laoflchdb.rpc");
    }
}

pub use db_engine::{
    StorageEngine, EngineOptions, MultiTableRocksDBEngine, MAX_TABLE_ID_LENGTH,
    SchemaMeta, TableMeta, ColumnMeta, ColumnType,
    META_SCHEMA_PREFIX, META_TABLE_PREFIX, META_COLUMN_PREFIX
};
pub use laoflchdb_engines::{SQLEngine, QueryResult};
pub use laoflchdb_sql_df_engine::{DataFusionSQLEngine, DataFusionStorageEngine};
pub use service::{DatabaseService, DatabaseServiceImpl, SchemaManager,IndexService, IndexServiceImpl};
pub use access::{AccessService, GrpcService, RestService};
pub use server::LaoflchDBServer;
pub use cli::{Cli, Commands};
pub use config::{DatabaseConfig, RuntimeMode};

/// 构建信息（编译期 feature 与构建变体说明）
pub mod build_info {
    /// 编译期启用的 Cargo feature 列表；未启用 cuda 时为空
    pub fn cargo_features() -> Vec<&'static str> {
        let mut features = Vec::new();
        if cfg!(feature = "cuda") {
            features.push("cuda");
        }
        features
    }

    /// 构建变体：cuda（链接 CUDA 运行时库，需要 GPU 驱动）/ cpu（纯 CPU，无 CUDA 依赖）
    pub fn build_variant() -> &'static str {
        if cfg!(feature = "cuda") {
            "cuda"
        } else {
            "cpu"
        }
    }

    /// 变体说明文本，便于运维判断该二进制能否在无 GPU 机器上直接运行
    pub fn feature_note() -> &'static str {
        if cfg!(feature = "cuda") {
            "CUDA 构建：动态链接 libcuda/libcudart/libcublas/libcurand，运行需 NVIDIA 驱动（容器需 nvidia runtime）"
        } else {
            "纯 CPU 构建：不链接任何 CUDA 库，无 GPU/驱动的机器可直接运行"
        }
    }

    /// 便捷聚合：一次性拿到变体、feature 列表与说明
    pub fn summary() -> (Vec<&'static str>, &'static str, &'static str) {
        (cargo_features(), build_variant(), feature_note())
    }
}


pub mod engine_factory {
    use std::sync::Arc;
    use super::DatabaseServiceImpl;

    pub async fn create_default_database_service(db_path: &str) -> Result<Arc<DatabaseServiceImpl>, Box<dyn std::error::Error + Send + Sync>> {
        let service = DatabaseServiceImpl::new(db_path).await;
        Ok(Arc::new(service))
    }
}
