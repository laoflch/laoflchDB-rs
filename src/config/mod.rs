use serde::Deserialize;
use std::path::Path;

#[derive(Debug, Deserialize, Clone, PartialEq, Eq)]
pub enum PermissionAction {
    #[serde(rename = "get")]
    Get,
    #[serde(rename = "put")]
    Put,
    #[serde(rename = "delete")]
    Delete,
    #[serde(rename = "create_table")]
    CreateTable,
    #[serde(rename = "drop_table")]
    DropTable,
    #[serde(rename = "list_tables")]
    ListTables,
    #[serde(rename = "list_table_cols")]
    ListTableCols,
    #[serde(rename = "add_row")]
    AddRow,
    #[serde(rename = "get_row")]
    GetRow,
    #[serde(rename = "update_row")]
    UpdateRow,
    #[serde(rename = "delete_row")]
    DeleteRow,
    #[serde(rename = "get_all_meta")]
    GetAllMeta,
    #[serde(rename = "get_schema_info")]
    GetSchemaInfo,
    #[serde(rename = "get_table_meta")]
    GetTableMeta,
    #[serde(rename = "query")]
    Query,
    #[serde(rename = "*")]
    All,
}

impl std::fmt::Display for PermissionAction {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            PermissionAction::Get => write!(f, "get"),
            PermissionAction::Put => write!(f, "put"),
            PermissionAction::Delete => write!(f, "delete"),
            PermissionAction::CreateTable => write!(f, "create_table"),
            PermissionAction::DropTable => write!(f, "drop_table"),
            PermissionAction::ListTables => write!(f, "list_tables"),
            PermissionAction::ListTableCols => write!(f, "list_table_cols"),
            PermissionAction::AddRow => write!(f, "add_row"),
            PermissionAction::GetRow => write!(f, "get_row"),
            PermissionAction::UpdateRow => write!(f, "update_row"),
            PermissionAction::DeleteRow => write!(f, "delete_row"),
            PermissionAction::GetAllMeta => write!(f, "get_all_meta"),
            PermissionAction::GetSchemaInfo => write!(f, "get_schema_info"),
            PermissionAction::GetTableMeta => write!(f, "get_table_meta"),
            PermissionAction::Query => write!(f, "query"),
            PermissionAction::All => write!(f, "*"),
        }
    }
}

#[derive(Debug, Deserialize, Clone, Default)]
pub struct TablePermissions {
    #[serde(default)]
    pub allowed_tables: Vec<String>,
    #[serde(default)]
    pub denied_tables: Vec<String>,
    #[serde(default)]
    pub allowed_schemas: Vec<String>,
    #[serde(default)]
    pub denied_schemas: Vec<String>,
}

#[derive(Debug, Deserialize, Clone)]
pub struct ServicePermission {
    pub service_id: String,
    #[serde(default = "default_default_policy")]
    pub default_policy: String,
    #[serde(default)]
    pub allowed_actions: Vec<PermissionAction>,
    #[serde(default)]
    pub denied_actions: Vec<PermissionAction>,
    #[serde(default)]
    pub table_permissions: Option<TablePermissions>,
}

fn default_default_policy() -> String {
    "allow".to_string()
}

#[derive(Debug, Deserialize, Clone)]
pub struct AccessProtocolConfig {
    pub protocol: String,
    pub enabled: bool,
    #[serde(default)]
    pub addr: Option<String>,
    #[serde(default)]
    pub service_id: Option<String>,
    #[serde(default)]
    pub permissions: Option<ServicePermission>,
}

#[derive(Debug, Deserialize, Clone)]
pub enum RuntimeMode {
    #[serde(rename = "multi_thread")]
    MultiThread,
    #[serde(rename = "single_thread")]
    SingleThread,
}

impl Default for RuntimeMode {
    fn default() -> Self {
        RuntimeMode::MultiThread
    }
}

/// 向量化服务配置
#[derive(Debug, Deserialize, Clone)]
pub struct VectorServiceConfig {
    /// 是否启用向量化服务
    #[serde(default)]
    pub enabled: bool,
    /// 是否在启动时自动扫描加载模型
    #[serde(default = "default_vector_auto_load")]
    pub auto_load: bool,
    /// 指定启动时加载的模型名称列表（空列表表示加载所有有效模型）
    #[serde(default)]
    pub load_models: Vec<String>,
    /// 是否使用 CUDA GPU 加速（false=CPU，避免多屏卡顿）
    #[serde(default = "default_vector_use_cuda")]
    pub use_cuda: bool,
    /// 是否加载双塔模型的文本编码器（如 jina-clip-v2 的文本塔，用于文搜图）
    #[serde(default = "default_text_encoder_enabled")]
    pub text_encoder_enabled: bool,
    /// 文本编码器加载设备: "gpu"(跟随 use_cuda) / "cpu" / "cuda"（空则跟随 use_cuda）
    #[serde(default)]
    pub text_encoder_device: String,
}

fn default_text_encoder_enabled() -> bool {
    true
}

fn default_vector_use_cuda() -> bool {
    true
}

fn default_vector_auto_load() -> bool {
    true
}

/// 单个 HNSW 索引定义
#[derive(Debug, Deserialize, Clone)]
pub struct IndexDef {
    /// 索引名称（如 default, image, face, memory）
    pub name: String,
    /// 向量维度
    #[serde(default = "default_hnsw_dim")]
    pub dim: usize,
    /// HNSW max connections (M)
    #[serde(default = "default_hnsw_m")]
    pub m: u32,
    /// HNSW ef construction
    #[serde(default = "default_hnsw_ef_construction")]
    pub ef_construction: u32,
    /// HNSW ef search
    #[serde(default = "default_hnsw_ef_search")]
    pub ef_search: u32,
    /// 最大元素数
    #[serde(default = "default_hnsw_max_elements")]
    pub max_elements: usize,
    /// 距离度量
    #[serde(default = "default_hnsw_distance_metric")]
    pub distance_metric: String,
    /// 存储格式: "raw"（旧格式，直接 f32 字节）或 "protobuf"（protobuf StoredEmbedding）
    #[serde(default = "default_storage_format")]
    pub storage_format: String,
}

fn default_storage_format() -> String {
    "raw".to_string()
}

fn default_hnsw_distance_metric() -> String {
    "Cosine".to_string()
}

fn default_hnsw_max_filter_multiplier() -> f32 { 20.0 }
fn default_hnsw_max_filter_iterations() -> usize { 10 }
fn default_hnsw_max_search_distance() -> f32 { f32::INFINITY }

/// 嵌入向量索引服务配置
#[derive(Debug, Deserialize, Clone)]
pub struct EmbeddingIndexConfig {
    /// 是否启用
    #[serde(default)]
    pub enabled: bool,
    /// 启动模式: "snapshot"（快照恢复，默认）或 "rebuild"（从 RocksDB 重建）
    #[serde(default = "default_startup_mode")]
    pub startup_mode: String,
    /// 索引定义列表（至少定义一个）
    #[serde(default = "default_hnsw_indices")]
    pub indices: Vec<IndexDef>,
    /// KV RocksDB 数据路径
    #[serde(default = "default_hnsw_kv_db_path")]
    pub kv_db_path: String,
    /// 图拓扑快照保存路径
    #[serde(default = "default_hnsw_snapshot_path")]
    pub snapshot_path: String,
    /// 搜索过滤的最大候选倍数上限
    #[serde(default = "default_hnsw_max_filter_multiplier")]
    pub max_filter_multiplier: f32,
    /// 搜索过滤的最大迭代次数上限
    #[serde(default = "default_hnsw_max_filter_iterations")]
    pub max_filter_iterations: usize,
    /// 搜索结果的最大距离上限
    #[serde(default = "default_hnsw_max_search_distance")]
    pub max_search_distance: f32,
}

fn default_startup_mode() -> String {
    "snapshot".to_string()
}

fn default_hnsw_indices() -> Vec<IndexDef> {
    vec![
        IndexDef {
            name: "default".to_string(),
            dim: 512,
            m: 32,
            ef_construction: 200,
            ef_search: 50,
            max_elements: 1_000_000,
            distance_metric: "Cosine".to_string(),
            storage_format: "raw".to_string(),
        },
        IndexDef {
            name: "image".to_string(),
            dim: 512,
            m: 32,
            ef_construction: 200,
            ef_search: 50,
            max_elements: 1_000_000,
            distance_metric: "Cosine".to_string(),
            storage_format: "raw".to_string(),
        },
        IndexDef {
            name: "face".to_string(),
            dim: 512,
            m: 32,
            ef_construction: 200,
            ef_search: 50,
            max_elements: 1_000_000,
            distance_metric: "Cosine".to_string(),
            storage_format: "raw".to_string(),
        },
        IndexDef {
            name: "memory".to_string(),
            dim: 512,
            m: 32,
            ef_construction: 200,
            ef_search: 50,
            max_elements: 1_000_000,
            distance_metric: "Cosine".to_string(),
            storage_format: "raw".to_string(),
        },
    ]
}

fn default_hnsw_dim() -> usize { 512 }
fn default_hnsw_m() -> u32 { 32 }
fn default_hnsw_ef_construction() -> u32 { 200 }
fn default_hnsw_ef_search() -> u32 { 50 }
fn default_hnsw_max_elements() -> usize { 1_000_000 }
fn default_hnsw_kv_db_path() -> String { "./laoflch_hnsw_data".to_string() }
fn default_hnsw_snapshot_path() -> String { "./laoflch_hnsw_snapshots".to_string() }

impl Default for EmbeddingIndexConfig {
    fn default() -> Self {
        Self {
            enabled: false,
            startup_mode: default_startup_mode(),
            indices: default_hnsw_indices(),
            kv_db_path: default_hnsw_kv_db_path(),
            snapshot_path: default_hnsw_snapshot_path(),
            max_filter_multiplier: default_hnsw_max_filter_multiplier(),
            max_filter_iterations: default_hnsw_max_filter_iterations(),
            max_search_distance: default_hnsw_max_search_distance(),
        }
    }
}

#[derive(Debug, Deserialize, Clone)]
pub struct DatabaseConfig {
    pub db_path: String,
    pub index_path: String,
    #[serde(default = "default_model_path")]
    pub model_path: String,
    #[serde(default = "default_addr")]
    pub addr: String,
    #[serde(default = "default_log_level")]
    pub log_level: String,
    #[serde(default)]
    pub access_protocols: Vec<AccessProtocolConfig>,
    #[serde(default)]
    pub permissions: Option<Vec<ServicePermission>>,
    #[serde(default = "default_global_default_policy")]
    pub default_policy: String,
    #[serde(default)]
    pub runtime_mode: RuntimeMode,
    #[serde(default)]
    pub vector_service: Option<VectorServiceConfig>,
    #[serde(default)]
    pub embedding_index: Option<EmbeddingIndexConfig>,
    #[serde(default)]
    pub object_store: Option<ObjectStoreConfig>,
    #[serde(default)]
    pub image_service: Option<ImageServiceConfig>,
    #[serde(default)]
    pub face_service: Option<FaceServiceConfig>,
    #[serde(default)]
    pub text_summarize: Option<TextSummarizeServiceConfig>,
    #[serde(default)]
    pub reranker: Option<RerankerServiceConfig>,
    #[serde(default)]
    pub raft_service: Option<laoflchdb_raft_service::RaftServiceConfig>,
    #[serde(default)]
    pub graph_service: Option<GraphServiceConfig>,
    /// raw_store 数据面节点配置（chunk 直写文件系统）
    #[serde(default)]
    pub raw_store: Option<laoflchdb_raw_store_service::RawStoreConfig>,
    /// 分布式对象存储网关配置（自带 S3 协议层）
    #[serde(default)]
    pub distributed_object_store:
        Option<laoflchdb_distributed_object_store::config::DistributedObjectStoreConfig>,
}

/// 对象存储服务配置（S3 兼容）
#[derive(Debug, Deserialize, Clone)]
pub struct ObjectStoreConfig {
    /// 是否启用
    #[serde(default)]
    pub enabled: bool,
    /// 对象存储数据路径
    #[serde(default = "default_object_store_db_path")]
    pub db_path: String,
    /// BlobDB 配置（大对象存储）
    #[serde(default)]
    pub blob_db: laoflchdb_kv_rocksdb_engine::BlobDBConfig,
    /// S3 协议访问密钥（用于 S3 端口认证）
    #[serde(default = "default_s3_access_key")]
    pub s3_access_key: String,
    /// S3 协议秘密密钥
    #[serde(default = "default_s3_secret_key")]
    pub s3_secret_key: String,
    /// S3 协议默认 region
    #[serde(default = "default_s3_region")]
    pub s3_region: String,
}

fn default_s3_access_key() -> String { "admin".to_string() }
fn default_s3_secret_key() -> String { "laoflchdb".to_string() }
fn default_s3_region() -> String { "us-east-1".to_string() }

/// 图片服务配置
#[derive(Debug, Deserialize, Clone)]
pub struct ImageServiceConfig {
    /// 是否启用（必须同时启用 object_store）
    #[serde(default)]
    pub enabled: bool,
    /// 默认 bucket 名称
    #[serde(default = "default_image_bucket")]
    pub default_bucket: String,
    /// 图片重复检测距离阈值（Cosine 距离 < 此值视为重复，默认 0.0001）
    #[serde(default = "default_image_duplicate_distance")]
    pub image_duplicate_distance: f32,
    /// 图片上传并发上限（同时进入上传/推理流程的请求数；0 = 不限制，默认 2）
    #[serde(default = "default_image_upload_concurrency")]
    pub upload_concurrency: usize,
}

fn default_image_duplicate_distance() -> f32 { 0.0001 }
fn default_image_upload_concurrency() -> usize { 2 }
fn default_face_duplicate_distance() -> f32 { 0.01 }
fn default_same_person_threshold() -> f32 { 0.5 }

/// 人脸服务配置
#[derive(Debug, Deserialize, Clone)]
pub struct FaceServiceConfig {
    /// 是否启用（必须同时启用 image_service）
    #[serde(default)]
    pub enabled: bool,
    /// 模型根目录（SCRFD 和 ArcFace 的 ONNX 模型应位于此目录下）
    #[serde(default = "default_face_model_dir")]
    pub model_dir: String,
    /// SCRFD 模型文件名（相对 model_dir）
    #[serde(default = "default_scrfd_model_file")]
    pub scrfd_model_file: String,
    /// ArcFace 模型文件名（相对 model_dir）
    #[serde(default = "default_arcface_model_file")]
    pub arcface_model_file: String,
    /// 默认检测阈值（0~1）
    #[serde(default = "default_det_threshold")]
    pub det_threshold: f32,
    /// 默认最大检测人脸数（0=不限）
    #[serde(default)]
    pub max_faces: i32,
    /// 人脸重复检测距离阈值（Cosine 距离 < 此值视为重复人脸，默认 0.01）
    #[serde(default = "default_face_duplicate_distance")]
    pub face_duplicate_distance: f32,
    /// 人脸相似度判定阈值（点积 >= 此值视为同一人，默认 0.5）
    #[serde(default = "default_same_person_threshold")]
    pub same_person_threshold: f32,
    /// 是否使用 CUDA GPU 推理（需编译时启用 cuda feature 且 onnxruntime-gpu 可用，默认 false=CPU）
    #[serde(default)]
    pub use_gpu: bool,
}

fn default_face_model_dir() -> String {
    "./laoflch_db_model".to_string()
}

fn default_scrfd_model_file() -> String {
    "scrfd_10g.onnx".to_string()
}

fn default_arcface_model_file() -> String {
    "arcface_w600k_r50.onnx".to_string()
}

fn default_det_threshold() -> f32 {
    0.5
}

fn default_image_bucket() -> String {
    "images".to_string()
}

/// 文本摘要服务配置（基于 candle + T5/Flan-T5）
#[derive(Debug, Deserialize, Clone)]
pub struct TextSummarizeServiceConfig {
    /// 是否启用
    #[serde(default)]
    pub enabled: bool,
    /// 模型目录，需包含 config.json / tokenizer.json / model.safetensors
    #[serde(default = "default_ts_model_path")]
    pub model_path: String,
    /// 是否使用 GPU（需启用 cuda feature）
    #[serde(default)]
    pub use_cuda: bool,
    /// 输入最大 token 数
    #[serde(default = "default_ts_max_input_tokens")]
    pub max_input_tokens: usize,
    /// 摘要默认最大输出 token 数
    #[serde(default = "default_ts_max_length")]
    pub default_max_length: usize,
    /// 摘要默认最小输出 token 数
    #[serde(default = "default_ts_min_length")]
    pub default_min_length: usize,
    /// 中文任务前缀
    #[serde(default = "default_ts_prefix_zh")]
    pub prefix_zh: String,
    /// 英文任务前缀
    #[serde(default = "default_ts_prefix_en")]
    pub prefix_en: String,
    /// 权重精度: "f32" / "f16"
    #[serde(default = "default_dtype")]
    pub dtype: String,
    /// 重复惩罚系数（1.0 = 不惩罚，默认 1.2）
    #[serde(default = "default_ts_repetition_penalty")]
    pub repetition_penalty: f32,
    /// n-gram 去重大小（0 = 关闭，默认 2）
    #[serde(default = "default_ts_no_repeat_ngram")]
    pub no_repeat_ngram_size: usize,
}

fn default_dtype() -> String { "f32".to_string() }
fn default_ts_repetition_penalty() -> f32 { 1.2 }
fn default_ts_no_repeat_ngram() -> usize { 2 }

fn default_ts_model_path() -> String {
    "laoflch_db_model/flan-t5-small".to_string()
}
fn default_ts_max_input_tokens() -> usize { 1024 }
fn default_ts_max_length() -> usize { 150 }
fn default_ts_min_length() -> usize { 40 }
fn default_ts_prefix_zh() -> String { "请用中文总结以下内容：\n".to_string() }
fn default_ts_prefix_en() -> String { "summarize: ".to_string() }

/// 精排服务配置（基于 candle + bge-reranker-v2-m3）
#[derive(Debug, Deserialize, Clone)]
pub struct RerankerServiceConfig {
    /// 是否启用
    #[serde(default)]
    pub enabled: bool,
    /// 模型目录，需包含 config.json / tokenizer.json / model.safetensors
    #[serde(default = "default_rr_model_path")]
    pub model_path: String,
    /// 是否使用 GPU（需启用 cuda feature）
    #[serde(default)]
    pub use_cuda: bool,
    /// query + document 总长度上限
    #[serde(default = "default_rr_max_seq_len")]
    pub max_seq_len: usize,
    /// 默认返回的 top_n
    #[serde(default = "default_rr_top_n")]
    pub default_top_n: usize,
    /// 权重精度: "f32" / "f16"
    #[serde(default = "default_dtype")]
    pub dtype: String,
}

fn default_rr_model_path() -> String {
    "laoflch_db_model/bge-reranker-v2-m3".to_string()
}
fn default_rr_max_seq_len() -> usize { 1024 }
fn default_rr_top_n() -> usize { 10 }

/// 图服务配置（内置属性图 GraphQL schema，支持查询与增删改，数据存于 kv_rocksdb）
#[derive(Debug, Deserialize, Clone)]
pub struct GraphServiceConfig {
    /// 是否启用
    #[serde(default)]
    pub enabled: bool,
    /// kv_rocksdb 数据目录
    #[serde(default = "default_graph_db_path")]
    pub db_path: String,
    /// 引擎 schema 名称（仅用于引擎初始化）
    #[serde(default = "default_graph_schema_name")]
    pub schema_name: String,
    /// 图数据所在 table（RocksDB column family）
    #[serde(default = "default_graph_table_name")]
    pub table_name: String,
    /// 单次查询返回的最大条数（0 表示不限制）
    #[serde(default = "default_graph_max_page_size")]
    pub max_page_size: usize,
    /// 多图配置：图名 → 图存储（为空则只用上面的顶层配置作为 default 图）
    #[serde(default)]
    pub graphs: std::collections::HashMap<String, GraphEntryConfig>,
    /// 多图模式下的默认图名（为空则优先 default，其次第一个图）
    #[serde(default)]
    pub default_graph: Option<String>,
}

/// 多图配置中的单张图
#[derive(Debug, Deserialize, Clone)]
pub struct GraphEntryConfig {
    /// kv_rocksdb 数据目录
    #[serde(default = "default_graph_db_path")]
    pub db_path: String,
    /// 引擎 schema 名称
    #[serde(default = "default_graph_schema_name")]
    pub schema_name: String,
    /// 图数据所在 table（RocksDB column family）
    #[serde(default = "default_graph_table_name")]
    pub table_name: String,
    /// 单次查询返回的最大条数（0 表示不限制）
    #[serde(default = "default_graph_max_page_size")]
    pub max_page_size: usize,
}

impl GraphServiceConfig {
    /// 顶层单图配置转服务配置
    pub fn to_service_config(&self) -> laoflchdb_graph_service::GraphServiceConfig {
        laoflchdb_graph_service::GraphServiceConfig {
            db_path: self.db_path.clone(),
            schema_name: self.schema_name.clone(),
            table_name: self.table_name.clone(),
            max_page_size: self.max_page_size,
        }
    }
}

impl GraphEntryConfig {
    /// 转成服务层配置
    pub fn to_service_config(&self) -> laoflchdb_graph_service::GraphServiceConfig {
        laoflchdb_graph_service::GraphServiceConfig {
            db_path: self.db_path.clone(),
            schema_name: self.schema_name.clone(),
            table_name: self.table_name.clone(),
            max_page_size: self.max_page_size,
        }
    }
}

fn default_graph_db_path() -> String {
    "./laoflch_graph_data".to_string()
}
fn default_graph_schema_name() -> String {
    "graph".to_string()
}
fn default_graph_table_name() -> String {
    "graph".to_string()
}
fn default_graph_max_page_size() -> usize { 1000 }

fn default_object_store_db_path() -> String {
    "./laoflch_object_store_data".to_string()
}

fn default_addr() -> String {
    "127.0.0.1:50051".to_string()
}

fn default_log_level() -> String {
    "info".to_string()
}

fn default_global_default_policy() -> String {
    "allow".to_string()
}

fn default_model_path() -> String {
    "./laoflch_db_model".to_string()
}

impl DatabaseConfig {
    pub fn load_from_file<P: AsRef<Path>>(path: P) -> Result<Self, String> {
        let content = std::fs::read_to_string(path).map_err(|e| format!("读取配置文件失败: {}", e))?;
        serde_yaml::from_str(&content).map_err(|e| format!("解析配置文件失败: {}", e))
    }

    pub fn load_or_default() -> Self {
        let config_paths = [
            "./laoflchdb.yaml",
            "./config/laoflchdb.yaml",
            "/etc/laoflchdb.yaml",
        ];
        
        for path in config_paths {
            if Path::new(path).exists() {
                match Self::load_from_file(path) {
                    Ok(config) => {
                        log::info!("加载配置文件: {}", path);
                        return config;
                    }
                    Err(e) => {
                        log::warn!("配置文件解析失败 {}: {}", path, e);
                    }
                }
            }
        }
        
        Self::default()
    }

    pub fn default() -> Self {
        Self {
            db_path: "./laoflch_db_data".to_string(),
            index_path: "./laoflch_index_data".to_string(),
            model_path: "./laoflch_db_model".to_string(),
            addr: default_addr(),
            log_level: default_log_level(),
            access_protocols: vec![],
            permissions: None,
            default_policy: default_global_default_policy(),
            runtime_mode: RuntimeMode::default(),
            vector_service: None,
            embedding_index: None,
            object_store: None,
            image_service: None,
            face_service: None,
            text_summarize: None,
            reranker: None,
            raft_service: None,
            graph_service: None,
            raw_store: None,
            distributed_object_store: None,
        }
    }

    pub fn get_service_permission(&self, service_id: &str) -> Option<ServicePermission> {
        if let Some(perms) = &self.permissions {
            for perm in perms {
                if perm.service_id == service_id {
                    return Some(perm.clone());
                }
            }
        }
        
        for protocol in &self.access_protocols {
            if let Some(ref permissions) = protocol.permissions {
                if permissions.service_id == service_id {
                    return Some(permissions.clone());
                }
            }
        }
        
        None
    }

    pub fn get_global_default_policy(&self) -> bool {
        self.default_policy.to_lowercase() == "allow"
    }

    pub fn get_service_ids(&self) -> Vec<String> {
        self.access_protocols.iter()
            .filter_map(|p| p.service_id.clone())
            .collect()
    }

    pub fn get_permission_service_ids(&self) -> Vec<String> {
        if let Some(ref perms) = self.permissions {
            perms.iter().map(|p| p.service_id.clone()).collect()
        } else {
            vec![]
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;
    use tempfile::NamedTempFile;

    #[test]
    fn test_default_config() {
        let config = DatabaseConfig::default();
        assert_eq!(config.db_path, "./laoflch_db_data");
        assert_eq!(config.index_path, "./laoflch_index_data");
        assert_eq!(config.addr, "127.0.0.1:50051");
        assert_eq!(config.log_level, "info");
        assert_eq!(config.default_policy, "allow");
    }

    #[test]
    fn test_load_config_from_file() {
        let config_content = r#"
db_path: "./test_db"
addr: "127.0.0.1:12345"
log_level: "debug"
default_policy: "deny"
"#;
        
        let mut temp_file = NamedTempFile::new().unwrap();
        writeln!(temp_file, "{}", config_content).unwrap();
        
        let config = DatabaseConfig::load_from_file(temp_file.path()).unwrap();
        assert_eq!(config.db_path, "./test_db");
        assert_eq!(config.index_path, "./test_index");
        assert_eq!(config.addr, "127.0.0.1:12345");
        assert_eq!(config.log_level, "debug");
        assert_eq!(config.default_policy, "deny");
    }

    #[test]
    fn test_get_global_default_policy() {
        let config_allow = DatabaseConfig {
            default_policy: "allow".to_string(),
            ..DatabaseConfig::default()
        };
        assert!(config_allow.get_global_default_policy());
        
        let config_deny = DatabaseConfig {
            default_policy: "deny".to_string(),
            ..DatabaseConfig::default()
        };
        assert!(!config_deny.get_global_default_policy());
    }

    #[test]
    fn test_get_service_ids() {
        let config = DatabaseConfig {
            access_protocols: vec![
                AccessProtocolConfig {
                    protocol: "grpc".to_string(),
                    enabled: true,
                    addr: Some("127.0.0.1:1234".to_string()),
                    service_id: Some("service1".to_string()),
                    permissions: None,
                },
                AccessProtocolConfig {
                    protocol: "rest".to_string(),
                    enabled: true,
                    addr: Some("127.0.0.1:5678".to_string()),
                    service_id: Some("service2".to_string()),
                    permissions: None,
                }
            ],
            ..DatabaseConfig::default()
        };
        let ids = config.get_service_ids();
        assert_eq!(ids.len(), 2);
        assert!(ids.contains(&"service1".to_string()));
        assert!(ids.contains(&"service2".to_string()));
    }

    #[test]
    fn test_get_service_permission_from_permissions() {
        let config = DatabaseConfig {
            permissions: Some(vec![
                ServicePermission {
                    service_id: "test_service".to_string(),
                    default_policy: "allow".to_string(),
                    allowed_actions: vec![PermissionAction::Get],
                    denied_actions: vec![],
                    table_permissions: None,
                }
            ]),
            ..DatabaseConfig::default()
        };
        let perm = config.get_service_permission("test_service").unwrap();
        assert_eq!(perm.service_id, "test_service");
    }

    #[test]
    fn test_permission_action_display() {
        assert_eq!(PermissionAction::Get.to_string(), "get");
        assert_eq!(PermissionAction::Query.to_string(), "query");
        assert_eq!(PermissionAction::All.to_string(), "*");
    }
}
