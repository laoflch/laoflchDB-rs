use crate::service::SchemaManager;
use crate::service::DatabaseService;
use crate::service::IndexService;
use crate::access::{AccessService, PermissionChecker};
use crate::config::DatabaseConfig;
use laoflchdb_engines::SQLEngine;
use laoflchdb_engines::ColumnType;
use std::sync::Arc;
use std::collections::HashMap;
use log::info;

pub struct LaoflchDBServer {
    schema_manager: Arc<SchemaManager>,
    sql_engine: Arc<tokio::sync::RwLock<dyn SQLEngine>>,
    service: Arc<dyn DatabaseService>,
    access_service: Arc<AccessService>,
    embedding_service: Option<Arc<laoflchdb_embedding_service::EmbeddingIndexServiceImpl>>,
    index_service: Option<Arc<dyn IndexService>>,
}

impl LaoflchDBServer {
    pub async fn new(
        schema_manager: Arc<SchemaManager>,
        sql_engine: Arc<tokio::sync::RwLock<dyn SQLEngine>>,
        service: Arc<dyn DatabaseService>,
        _access_service: Arc<AccessService>,
        index_service: Option<Arc<dyn IndexService>>,
        config: &DatabaseConfig,
    ) -> Self {
        let global_default = config.get_global_default_policy();
        let mut permission_checker = PermissionChecker::new(global_default);
        
        if let Some(ref permissions) = config.permissions {
            for perm in permissions {
                permission_checker.add_service_permission(perm.clone());
            }
        }
        
        let access_service = _access_service;
        
        Self {
            schema_manager,
            sql_engine,
            service,
            access_service,
            embedding_service: None,
            index_service,
        }
    }

    pub async fn init(&self) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        self.service.init_database().await?;
        
        info!("LaoflchDBServer 初始化完成");
        Ok(())
    }

    pub async fn start(&mut self, config: &DatabaseConfig) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        self.init().await?;

        // 健康检测：登记节点角色与已启动服务（版本信息在 main 入口已初始化）
        register_health_node(config);

        // 创建向量化服务实例（从配置的模型目录自动加载模型）
        let auto_load_models = config.vector_service.as_ref().map(|vc| {
            if vc.auto_load {
                if vc.load_models.is_empty() {
                    None // 加载 candle 下所有
                } else {
                    Some(vc.load_models.clone()) // 加载指定的
                }
            } else {
                Some(vec![]) // 不加载任何
            }
        }).flatten();

        // 创建嵌入向量索引服务（如果配置启用）
        let embedding_service = match &config.embedding_index {
            Some(embedding_cfg) if embedding_cfg.enabled => {
                let indices: Vec<laoflchdb_embedding_service::IndexConfig> = embedding_cfg.indices.iter().map(|idx| {
                    laoflchdb_embedding_service::IndexConfig {
                        name: idx.name.clone(),
                        dim: idx.dim,
                        m: idx.m as u8,
                        ef_construction: idx.ef_construction as usize,
                        ef_search: idx.ef_search as usize,
                        max_elements: idx.max_elements as u64,
                        distance_metric: laoflchdb_embedding_service::IndexConfig::distance_metric_from_str(&idx.distance_metric),
                        storage_format: idx.storage_format.clone(),
                    }
                }).collect();

                let embedding_config = laoflchdb_embedding_service::EmbeddingServiceConfig {
                    indices,
                    kv_db_path: embedding_cfg.kv_db_path.clone(),
                    snapshot_path: embedding_cfg.snapshot_path.clone(),
                    startup_mode: embedding_cfg.startup_mode.clone(),
                    max_filter_multiplier: embedding_cfg.max_filter_multiplier,
                    max_filter_iterations: embedding_cfg.max_filter_iterations,
                    max_search_distance: embedding_cfg.max_search_distance,
                };
                match laoflchdb_embedding_service::EmbeddingIndexServiceImpl::new(&embedding_config).await {
                    Ok(svc) => {
                        let svc = Arc::new(svc);
                        let startup_mode = embedding_cfg.startup_mode.as_str();
                        let is_rebuild = startup_mode == "rebuild";

                        if is_rebuild {
                            // 重建模式：异步重建，不阻塞启动
                            info!("嵌入向量索引启动模式: rebuild（从 RocksDB 异步重建）");
                            let svc_arc = svc.clone();
                            tokio::spawn(async move {
                                let start = std::time::Instant::now();
                                info!("嵌入向量索引开始异步重建...");
                                match svc_arc.rebuild_all_from_rocks_db_public().await {
                                    Ok(n) if n > 0 => info!("嵌入向量索引重建完成: {} 条向量, 耗时 {:?}", n, start.elapsed()),
                                    Ok(_) => info!("嵌入向量索引为空（无数据需要重建）"),
                                    Err(e) => log::warn!("嵌入向量索引重建失败: {}", e),
                                }
                            });
                        } else {
                            // 快照模式：尝试快照恢复，失败则异步重建
                            match svc.try_load_snapshot().await {
                                Ok(Some(n)) => {
                                    info!("嵌入向量索引从快照恢复: {} 条向量", n);
                                }
                                _ => {
                                    info!("未找到快照，异步重建中...");
                                    let svc_arc = svc.clone();
                                    tokio::spawn(async move {
                                        let start = std::time::Instant::now();
                                        info!("嵌入向量索引开始异步重建...");
                                        match svc_arc.rebuild_all_from_rocks_db_public().await {
                                            Ok(n) if n > 0 => info!("嵌入向量索引重建完成: {} 条向量, 耗时 {:?}", n, start.elapsed()),
                                            Ok(_) => info!("嵌入向量索引为空（无数据需要重建）"),
                                            Err(e) => log::warn!("嵌入向量索引重建失败: {}", e),
                                        }
                                    });
                                }
                            }
                        }
                        info!("嵌入向量索引服务已启动");
                        self.embedding_service = Some(svc.clone());
                        Some(svc)
                    }
                    Err(e) => {
                        log::error!("嵌入向量索引服务启动失败: {}", e);
                        None
                    }
                }
            }
            _ => {
                info!("嵌入向量索引服务未启用");
                None
            }
        };

        // 创建向量化服务实例（在图片服务之前创建，因为图片服务需要引用）
        let (use_cuda, text_encoder_enabled, text_encoder_device) = config
            .vector_service
            .as_ref()
            .map(|c| {
                let device = if c.text_encoder_device.trim().is_empty() {
                    None
                } else {
                    Some(c.text_encoder_device.trim())
                };
                (c.use_cuda, c.text_encoder_enabled, device)
            })
            .unwrap_or((true, true, None));
        let vector_service = Arc::new(laoflchdb_vector_service::VectorServiceImpl::new_with_text_encoder_config(
            &config.model_path,
            auto_load_models.clone(),
            use_cuda,
            text_encoder_enabled,
            text_encoder_device,
        ));

        // 创建对象存储服务（如果配置启用）
        let object_store_service = match &config.object_store {
            Some(obj_cfg) if obj_cfg.enabled => {
                let obj_config = laoflchdb_object_store_service::ObjectStoreConfig {
                    enabled: true,
                    db_path: obj_cfg.db_path.clone(),
                    schema_name: "object_store".to_string(),
                    blob_db: obj_cfg.blob_db.clone(),
                    s3_access_key: obj_cfg.s3_access_key.clone(),
                    s3_secret_key: obj_cfg.s3_secret_key.clone(),
                    s3_region: obj_cfg.s3_region.clone(),
                };
                match laoflchdb_object_store_service::ObjectStoreServiceImpl::new(&obj_config).await {
                    Ok(svc) => {
                        info!("对象存储服务已启动");
                        Some(Arc::new(svc))
                    }
                    Err(e) => {
                        log::error!("对象存储服务启动失败: {}", e);
                        None
                    }
                }
            }
            _ => {
                info!("对象存储服务未启用");
                None
            }
        };

        // 创建图片服务（如果配置启用，且对象存储服务已启动）
        let image_service = match (&config.image_service, &object_store_service) {
            (Some(img_cfg), Some(os_svc)) if img_cfg.enabled => {
                let img_config = laoflchdb_image_service::ImageServiceConfig {
                    enabled: true,
                    default_bucket: img_cfg.default_bucket.clone(),
                    image_duplicate_distance: img_cfg.image_duplicate_distance,
                    upload_concurrency: img_cfg.upload_concurrency,
                };
                // 将全文索引服务注入图片服务，用于图片标签（标签实体与图片→标签映射）
                let image_index_svc = self.index_service.clone().map(|arc| {
                    let adapter = crate::service::index::ImageTagIndexStoreAdapter::new(arc);
                    Arc::new(adapter) as Arc<dyn laoflchdb_image_service::ImageTagIndexStore>
                });
                let img_svc = laoflchdb_image_service::ImageServiceImpl::new(
                    os_svc.clone(),
                    img_config,
                    Some(vector_service.clone()),
                    embedding_service.clone(),
                    image_index_svc.clone(),
                );
                // 启动时初始化图片标签索引并执行旧结构迁移（避免懒迁移导致首屏显示旧字段）
                if let Some(ref adapter) = image_index_svc {
                    if let Err(e) = adapter.ensure_image_tag_indexes().await {
                        log::warn!("初始化图片标签索引失败: {}", e);
                    }
                }
                info!("图片服务已启动");
                Some(Arc::new(img_svc))
            }
            (Some(img_cfg), _) if img_cfg.enabled => {
                log::warn!("图片服务已启用但对象存储服务未启用，图片服务需要对象存储服务支持，将不启动图片服务");
                None
            }
            _ => {
                info!("图片服务未启用");
                None
            }
        };

        // 注入图片服务与向量索引服务到 AccessService（图片自动分类 gRPC 使用）
        self.access_service
            .with_classify_services(image_service.clone(), embedding_service.clone());

        // 设置图片获取回调（VectorService 通过 image_key 获取图片数据时需要）
        if let Some(ref img_svc) = image_service {
            use laoflchdb_image_service::proto::GetImageRequest;
            use laoflchdb_image_service::proto::image_service_server::ImageService;
            let img_svc = img_svc.clone();
            let fetcher: laoflchdb_vector_service::ImageFetcher = std::sync::Arc::new(move |bucket: &str, key: &str| -> Result<Vec<u8>, String> {
                let rt = tokio::runtime::Handle::current();
                let img = img_svc.clone();
                let bucket = bucket.to_string();
                let key = key.to_string();
                rt.block_on(async move {
                    let req = tonic::Request::new(GetImageRequest { bucket, key });
                    let resp = img.get_image(req).await.map_err(|e| e.to_string())?;
                    let resp = resp.into_inner();
                    if resp.success {
                        Ok(resp.data)
                    } else {
                        Err(resp.message)
                    }
                })
            });
            vector_service.set_image_fetcher(fetcher);
        }

        // 创建人脸服务（如果配置启用）
        let face_service = match (&config.face_service, &image_service) {
            (Some(face_cfg), Some(img_svc)) if face_cfg.enabled => {
                let face_config = laoflchdb_face_service::FaceServiceConfig {
                    enabled: true,
                    model_dir: face_cfg.model_dir.clone(),
                    scrfd_model_file: face_cfg.scrfd_model_file.clone(),
                    arcface_model_file: face_cfg.arcface_model_file.clone(),
                    det_threshold: face_cfg.det_threshold,
                    max_faces: face_cfg.max_faces,
                    face_duplicate_distance: face_cfg.face_duplicate_distance,
                    same_person_threshold: face_cfg.same_person_threshold,
                    use_gpu: face_cfg.use_gpu,
                };
                // 将全文索引服务注入人脸服务，用于保存人脸分类元数据与"人脸→分类"归属关系
                let face_index_svc = self.index_service.clone().map(|arc| {
                    let adapter = crate::service::index::FaceClassIndexStoreAdapter::new(arc);
                    Arc::new(adapter) as Arc<dyn laoflchdb_face_service::FaceClassIndexStore>
                });
                let face_svc = laoflchdb_face_service::FaceServiceImpl::new(
                    face_config,
                    Some(img_svc.clone()),
                    embedding_service.clone(),
                    face_index_svc.clone(),
                );
                // 启动时初始化人脸分类标签索引并执行旧结构迁移（避免懒迁移导致首屏显示旧字段）
                if let Some(ref adapter) = face_index_svc {
                    if let Err(e) = adapter.ensure_face_class_tag_indexes().await {
                        log::warn!("初始化人脸分类标签索引失败: {}", e);
                    }
                }
                info!("人脸服务已启动");
                Some(Arc::new(face_svc))
            }
            (Some(face_cfg), _) if face_cfg.enabled => {
                log::warn!("人脸服务已启用但图片服务未启用，人脸服务需要图片服务支持保存对齐人脸图片，将不启动人脸服务");
                None
            }
            _ => {
                info!("人脸服务未启用");
                None
            }
        };

        // 创建文本摘要服务（如果配置启用）
        let text_summarize_service = match &config.text_summarize {
            Some(ts_cfg) if ts_cfg.enabled => {
                let ts_config = laoflchdb_text_summarize_service::TextSummarizeServiceConfig {
                    model_path: ts_cfg.model_path.clone(),
                    use_cuda: ts_cfg.use_cuda,
                    max_input_tokens: ts_cfg.max_input_tokens,
                    default_max_length: ts_cfg.default_max_length,
                    default_min_length: ts_cfg.default_min_length,
                    prefix_zh: ts_cfg.prefix_zh.clone(),
                    prefix_en: ts_cfg.prefix_en.clone(),
                    dtype: ts_cfg.dtype.clone(),
                    repetition_penalty: ts_cfg.repetition_penalty,
                    no_repeat_ngram_size: ts_cfg.no_repeat_ngram_size,
                };
                match laoflchdb_text_summarize_service::TextSummarizeService::new(ts_config) {
                    Ok(svc) => {
                        info!("文本摘要服务已启动: {}", svc.model_name());
                        Some(Arc::new(svc))
                    }
                    Err(e) => {
                        log::error!("文本摘要服务启动失败: {}", e);
                        None
                    }
                }
            }
            _ => {
                info!("文本摘要服务未启用");
                None
            }
        };

        // 创建精排服务（如果配置启用）
        let reranker_service = match &config.reranker {
            Some(rr_cfg) if rr_cfg.enabled => {
                let rr_config = laoflchdb_reranker_service::RerankerServiceConfig {
                    model_path: rr_cfg.model_path.clone(),
                    use_cuda: rr_cfg.use_cuda,
                    max_seq_len: rr_cfg.max_seq_len,
                    default_top_n: rr_cfg.default_top_n,
                    dtype: rr_cfg.dtype.clone(),
                };
                match laoflchdb_reranker_service::RerankerService::new(rr_config) {
                    Ok(svc) => {
                        info!("精排服务已启动: {}", svc.model_name());
                        Some(Arc::new(svc))
                    }
                    Err(e) => {
                        log::error!("精排服务启动失败: {}", e);
                        None
                    }
                }
            }
            _ => {
                info!("精排服务未启用");
                None
            }
        };

        // 创建图服务（如果配置启用）：内置属性图 GraphQL schema，数据存于 kv_rocksdb
        let graph_service = match &config.graph_service {
            Some(graph_cfg) if graph_cfg.enabled => {
                // 多图：graphs 非空时按配置逐张加载；为空则把顶层配置作为默认图（向后兼容）
                let entries: Vec<(String, laoflchdb_graph_service::GraphServiceConfig)> =
                    if graph_cfg.graphs.is_empty() {
                        vec![("default".to_string(), graph_cfg.to_service_config())]
                    } else {
                        let mut list: Vec<_> = graph_cfg
                            .graphs
                            .iter()
                            .map(|(name, cfg)| (name.clone(), cfg.to_service_config()))
                            .collect();
                        list.sort_by(|a, b| a.0.cmp(&b.0));
                        list
                    };
                match laoflchdb_graph_service::GraphServiceImpl::new_multi(
                    entries,
                    graph_cfg.default_graph.clone(),
                )
                .await
                {
                    Ok(svc) => {
                        info!(
                            "图服务已启动: 图={:?}, 默认图={}",
                            svc.graph_names(),
                            svc.default_graph_name()
                        );
                        Some(Arc::new(svc))
                    }
                    Err(e) => {
                        log::error!("图服务启动失败: {}", e);
                        None
                    }
                }
            }
            _ => {
                info!("图服务未启用");
                None
            }
        };

        // 创建 Raft 分布式 KV 存储服务（如果配置启用）
        let raft_service_handle = match &config.raft_service {
            Some(raft_cfg) if raft_cfg.enabled => {
                let raft_cfg_clone = raft_cfg.clone();
                let addr = raft_cfg.address.clone();
                let group_count = raft_cfg.groups.len();

                // 创建独立的 Raft 服务实例（Arc 共享：后台初始化 + gRPC 服务器 + REST 路由）
                match laoflchdb_raft_service::RaftKvServiceImpl::new(&raft_cfg_clone).await {
                    Ok(svc) => {
                        let svc = Arc::new(svc);
                        let svc_start = svc.clone();
                        let svc_grpc = svc.clone();
                        // 在后台任务中初始化 Raft 并启动 gRPC 服务器
                        tokio::spawn(async move {
                            if let Err(e) = svc_start.start().await {
                                log::error!("Raft 服务初始化失败: {}", e);
                                return;
                            }
                            log::info!("Raft 服务初始化成功 ({} 个组)", group_count);

                            // 启动 gRPC 服务器（复用已初始化的服务实例）
                            if let Err(e) = laoflchdb_raft_service::start_raft_service(svc_grpc).await {
                                log::error!("Raft gRPC 服务错误: {}", e);
                            }
                        });
                        info!("Raft 分布式 KV 服务已启动: addr={}, groups={}", addr, group_count);
                        Some((svc, group_count, addr))
                    }
                    Err(e) => {
                        log::error!("Raft 服务初始化失败: {}", e);
                        None
                    }
                }
            }
            _ => {
                info!("Raft 服务未启用");
                None
            }
        };

        // 创建 raw_store 数据面服务（如果配置启用）
        if let Some(raw_cfg) = &config.raw_store {
            if raw_cfg.enabled {
                match laoflchdb_raw_store_service::RawStoreServiceImpl::from_config(raw_cfg) {
                    Ok(svc) => {
                        if let Some(reg_cfg) = &raw_cfg.raft_registry {
                            let _ = laoflchdb_raw_store_service::registry::spawn_registration(
                                reg_cfg.clone(),
                                raw_cfg.node_id,
                                raw_cfg.advertise_addr.clone(),
                            );
                        }
                        let svc_start = svc.clone();
                        tokio::spawn(async move {
                            if let Err(e) =
                                laoflchdb_raw_store_service::start_raw_store_service(svc_start).await
                            {
                                log::error!("raw_store gRPC 服务错误: {}", e);
                            }
                        });
                        info!("raw_store 数据面服务已启动: addr={}", raw_cfg.address);
                    }
                    Err(e) => log::error!("raw_store 服务初始化失败: {}", e),
                }
            } else {
                info!("raw_store 服务未启用");
            }
        }

        // 创建分布式对象存储网关（如果配置启用）
        if let Some(dos_cfg) = &config.distributed_object_store {
            if dos_cfg.enabled {
                let dos_cfg_clone = dos_cfg.clone();
                let listen_addr = dos_cfg.listen_addr.clone();
                tokio::spawn(async move {
                    if let Err(e) =
                        laoflchdb_distributed_object_store::start_distributed_object_store(
                            dos_cfg_clone,
                        )
                        .await
                    {
                        log::error!("分布式对象存储网关错误: {}", e);
                    }
                });
                info!("分布式对象存储网关已启动: addr={}", listen_addr);
            } else {
                info!("分布式对象存储网关未启用");
            }
        }

        let object_store_service = object_store_service.clone();

        if config.access_protocols.is_empty() {
            let addr = config.addr.clone();

            info!("启动 gRPC 服务: {}", addr);
            println!("\n🚀 LaoflchDB 服务启动成功！");
            println!("   gRPC 服务监听: {}", addr);
            let grpc_service: crate::GrpcService = self.access_service.get_grpc_service(None);

            let vector_service = vector_service.clone();
            tokio::spawn(async move {
                if let Err(e) = start_grpc_server(grpc_service, vector_service, embedding_service, object_store_service, image_service, face_service, text_summarize_service, graph_service, &addr).await {
                    log::error!("gRPC 服务错误: {}", e);
                }
            });
        } else {
            let mut started_protocols = Vec::new();
            
            for protocol_config in &config.access_protocols {
                if !protocol_config.enabled {
                    continue;
                }

                let addr = protocol_config.addr.as_ref().unwrap_or(&config.addr);
                let protocol = &protocol_config.protocol;
                let service_id = protocol_config.service_id.clone();

                match protocol.as_str() {
                    "grpc" => {
                        info!("启动 gRPC 服务: {} (service_id: {:?})", addr, service_id);
                        started_protocols.push((protocol.to_string(), addr.to_string()));
                        let grpc_service = self.access_service.get_grpc_service(service_id);
                        let addr_owned = addr.to_string();
                        let vector_service_clone = vector_service.clone();
                        let embedding_service_clone = embedding_service.clone();

                        let object_store_service_clone = object_store_service.clone();
                        let image_service_clone = image_service.clone();
                        let face_service_clone = face_service.clone();
                        let text_summarize_service_clone = text_summarize_service.clone();
                        let graph_service_clone = graph_service.clone();

                        tokio::spawn(async move {
                            if let Err(e) = start_grpc_server(grpc_service, vector_service_clone, embedding_service_clone, object_store_service_clone, image_service_clone, face_service_clone, text_summarize_service_clone, graph_service_clone, &addr_owned).await {
                                log::error!("gRPC 服务错误: {}", e);
                            }
                        });
                    }
                    "rest" | "http" => {
                        info!("启动 REST 服务: {} (service_id: {:?})", addr, service_id);
                        started_protocols.push((protocol.to_string(), addr.to_string()));
                        let mut rest_service = self.access_service.get_rest_service(service_id);
                        // 如果对象存储服务已启用，创建并挂载其 REST 路由
                        if let Some(ref os_svc) = object_store_service {
                            let os_router = laoflchdb_object_store_service::create_rest_router(os_svc.clone());
                            rest_service = rest_service.with_object_store_router(os_router);
                        }
                        // 如果图片服务已启用，创建并挂载其 REST 路由
                        if let Some(ref img_svc) = image_service {
                            let img_router = laoflchdb_image_service::create_rest_router(img_svc.clone());
                            rest_service = rest_service.with_image_router(img_router);
                        }
                        // 如果人脸服务已启用，创建并挂载其 REST 路由
                        if let Some(ref face_svc) = face_service {
                            let face_router = laoflchdb_face_service::create_rest_router(face_svc.clone());
                            rest_service = rest_service.with_face_router(face_router);
                        }
                        // 如果精排服务已启用，创建并挂载 OpenAI 兼容精排路由（/v1/rerank）
                        if let Some(ref rr_svc) = reranker_service {
                            let rr_router = laoflchdb_reranker_service::create_rest_router(rr_svc.clone());
                            rest_service = rest_service.with_reranker_router(rr_router);
                        }
                        // 如果图服务已启用，创建并挂载 GraphQL REST 路由（POST /graphql）
                        if let Some(ref graph_svc) = graph_service {
                            let graph_router = laoflchdb_graph_service::create_rest_router(graph_svc.clone());
                            rest_service = rest_service.with_graph_router(graph_router);
                        }
                        // 如果 Raft 服务已启用，创建并挂载 Raft KV 路由（/api/v1/raft）
                        if let Some((ref raft_svc, _, _)) = raft_service_handle {
                            let raft_router = laoflchdb_raft_service::rest::create_rest_router(raft_svc.clone());
                            rest_service = rest_service.with_raft_router(raft_router);
                        }
                        let addr_owned = addr.to_string();

                        tokio::spawn(async move {
                            if let Err(e) = rest_service.start(&addr_owned).await {
                                log::error!("REST 服务启动失败: {}", e);
                            }
                        });
                    }
                    "s3" => {
                        info!("启动 S3 服务: {} (service_id: {:?})", addr, service_id);
                        started_protocols.push((protocol.to_string(), addr.to_string()));
                        if let Some(ref os_svc) = object_store_service {
                            let s3_config = laoflchdb_object_store_service::s3::S3Config {
                                access_key: config.object_store.as_ref()
                                    .map(|c| c.s3_access_key.clone())
                                    .unwrap_or_else(|| "admin".to_string()),
                                secret_key: config.object_store.as_ref()
                                    .map(|c| c.s3_secret_key.clone())
                                    .unwrap_or_else(|| "laoflchdb".to_string()),
                                region: config.object_store.as_ref()
                                    .map(|c| c.s3_region.clone())
                                    .unwrap_or_else(|| "us-east-1".to_string()),
                            };
                            let s3_router = laoflchdb_object_store_service::s3::create_s3_router(
                                os_svc.clone(),
                                s3_config,
                            );
                            let addr_owned = addr.to_string();
                            tokio::spawn(async move {
                                let listener = match tokio::net::TcpListener::bind(&addr_owned).await {
                                    Ok(l) => l,
                                    Err(e) => {
                                        log::error!("S3 服务监听失败: {}", e);
                                        return;
                                    }
                                };
                                if let Err(e) = axum::serve(listener, s3_router).await {
                                    log::error!("S3 服务错误: {}", e);
                                }
                            });
                        } else {
                            log::warn!("S3 协议需要启用对象存储服务");
                        }
                    }
                    other => {
                        log::warn!("不支持的协议类型: {}", other);
                    }
                }
            }
            
            println!("\n🚀 LaoflchDB 服务启动成功！");
            for (protocol, addr) in started_protocols {
                println!("   {} 服务监听: {}", protocol.to_uppercase(), addr);
            }
        }

        Ok(())
    }

    pub fn schema_manager(&self) -> &Arc<SchemaManager> {
        &self.schema_manager
    }
    
    pub fn sql_engine(&self) -> &Arc<tokio::sync::RwLock<dyn SQLEngine>> {
        &self.sql_engine
    }

    /// 关闭服务，保存 HNSW 快照
    pub async fn shutdown(&self) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
        if let Some(ref svc) = self.embedding_service {
            log::info!("正在保存 HNSW 索引快照...");
            match svc.save_snapshot_on_shutdown().await {
                Ok(path) => log::info!("HNSW 索引快照已保存: {}", path),
                Err(e) => log::warn!("保存 HNSW 索引快照失败: {}", e),
            }
        }
        Ok(())
    }
}


/// 健康检测：根据配置登记本节点角色、节点编号、已启动服务（类型/协议/监听地址与端口）
/// 与健康检测访问地址。任意节点的健康端点都会返回这份信息。
fn register_health_node(config: &DatabaseConfig) {
    use laoflchdb_health::ServiceEndpoint;
    use serde_json::json;

    let raw_enabled = config.raw_store.as_ref().map(|c| c.enabled).unwrap_or(false);
    let dos_enabled = config
        .distributed_object_store
        .as_ref()
        .map(|c| c.enabled)
        .unwrap_or(false);
    let raft_enabled = config
        .raft_service
        .as_ref()
        .map(|c| c.enabled)
        .unwrap_or(false);

    let mut health_endpoints: Vec<String> = Vec::new();

    // 节点角色、node_id 与角色相关补充信息
    let (role, node_id, details) = if raw_enabled && !dos_enabled && !raft_enabled {
        let c = config.raw_store.as_ref().unwrap();
        let details = json!({
            "db_path": config.db_path,
            "data_path": c.data_path,
            "advertise_addr": c.advertise_addr,
            "fsync": c.fsync,
            "shard_depth": c.shard_depth,
            "registry_group": c.raft_registry.as_ref().map(|r| r.group_id.clone()),
            "raft_endpoints": c.raft_registry.as_ref().map(|r| r.endpoints.clone()),
        });
        let node_id = if c.node_id > 0 { Some(c.node_id.to_string()) } else { None };
        ("raw_store", node_id, details)
    } else if dos_enabled && !raw_enabled && !raft_enabled {
        let c = config.distributed_object_store.as_ref().unwrap();
        let details = json!({
            "listen_addr": c.listen_addr,
            "advertise_addr": c.advertise_addr,
            "s3_region": c.s3_region,
            "chunk_size_bytes": c.chunk_size_bytes,
            "replication_factor": c.replication_factor,
            "write_quorum": c.effective_write_quorum(),
            "raw_store_seeds": c.raw_store_seeds,
            "meta_group": c.raft_meta.group_id,
            "registry_group": c.raft_meta.registry_group_id,
            "raft_endpoints": c.raft_meta.endpoints,
        });
        let node_id = if c.node_id > 0 { Some(c.node_id.to_string()) } else { None };
        ("s3_access", node_id, details)
    } else if raft_enabled && !raw_enabled && !dos_enabled {
        let c = config.raft_service.as_ref().unwrap();
        let groups: Vec<serde_json::Value> = c
            .groups
            .iter()
            .map(|g| {
                json!({
                    "group_id": g.group_id,
                    "name": g.name,
                    "node_id": g.node_id,
                    "self_addr": g.self_addr,
                    "bootstrap": g.bootstrap,
                    "peers": g.peers.len(),
                })
            })
            .collect();
        let node_id = c.groups.first().map(|g| g.node_id.to_string());
        let details = json!({
            "db_path": config.db_path,
            "data_path": c.data_path,
            "address": c.address,
            "storage_type": c.storage.as_ref().map(|s| s.storage_type.clone()),
            "dual_write": c.dual_write.as_ref().map(|d| d.enabled),
            "groups": groups,
        });
        ("raft", node_id, details)
    } else if raw_enabled || dos_enabled || raft_enabled {
        (
            "mixed",
            None,
            json!({
                "raw_store": raw_enabled,
                "distributed_object_store": dos_enabled,
                "raft_service": raft_enabled,
            }),
        )
    } else {
        let protocols: Vec<serde_json::Value> = config
            .access_protocols
            .iter()
            .filter(|p| p.enabled)
            .map(|p| {
                json!({
                    "protocol": p.protocol,
                    "addr": p.addr.clone().unwrap_or_else(|| config.addr.clone()),
                    "service_id": p.service_id,
                })
            })
            .collect();
        let enabled_services: Vec<&str> = {
            let mut v = Vec::new();
            if config.vector_service.as_ref().map(|c| c.enabled).unwrap_or(false) { v.push("vector_service"); }
            if config.embedding_index.as_ref().map(|c| c.enabled).unwrap_or(false) { v.push("embedding_index"); }
            if config.object_store.as_ref().map(|c| c.enabled).unwrap_or(false) { v.push("object_store"); }
            if config.image_service.as_ref().map(|c| c.enabled).unwrap_or(false) { v.push("image_service"); }
            if config.face_service.as_ref().map(|c| c.enabled).unwrap_or(false) { v.push("face_service"); }
            if config.text_summarize.as_ref().map(|c| c.enabled).unwrap_or(false) { v.push("text_summarize"); }
            if config.reranker.as_ref().map(|c| c.enabled).unwrap_or(false) { v.push("reranker"); }
            if config.graph_service.as_ref().map(|c| c.enabled).unwrap_or(false) { v.push("graph_service"); }
            v
        };
        (
            "standalone",
            None,
            json!({
                "db_path": config.db_path,
                "index_path": config.index_path,
                "model_path": config.model_path,
                "access_protocols": protocols,
                "enabled_services": enabled_services,
            }),
        )
    };
    laoflchdb_health::set_node(role, node_id, Some(details));

    // ── 各服务入口登记 ──
    // raft gRPC（raft_service.address，节点间通信）
    if raft_enabled {
        let c = config.raft_service.as_ref().unwrap();
        laoflchdb_health::add_service(
            ServiceEndpoint::new("raft", "grpc", c.address.clone())
                .with_role("raft-kv")
                .with_detail(json!({ "groups": c.groups.len() })),
        );
    }
    // raw_store gRPC 数据面 + 独立健康检测端口
    if raw_enabled {
        let c = config.raw_store.as_ref().unwrap();
        laoflchdb_health::add_service(
            ServiceEndpoint::new("raw_store", "grpc", c.address.clone())
                .with_role("data")
                .with_detail(json!({
                    "node_id": c.node_id,
                    "advertise_addr": c.advertise_addr,
                })),
        );
        if !laoflchdb_raw_store_service::is_health_disabled(&c.health_address) {
            laoflchdb_health::add_service(
                ServiceEndpoint::new("health", "http", c.health_address.clone())
                    .with_role("raw_store-health"),
            );
            health_endpoints.push(format!("http://{}/health", c.health_address));
        }
    }
    // 分布式 S3 网关（自带 /health、/healthz、/_health）
    if dos_enabled {
        let c = config.distributed_object_store.as_ref().unwrap();
        laoflchdb_health::add_service(
            ServiceEndpoint::new("s3_access", "s3", c.listen_addr.clone())
                .with_role("access")
                .with_detail(json!({
                    "node_id": c.node_id,
                    "advertise_addr": c.advertise_addr,
                })),
        );
        health_endpoints.push(format!("http://{}/health", c.listen_addr));
        health_endpoints.push(format!("http://{}/_health", c.listen_addr));
    }
    // 主程序自带协议入口（grpc / rest / s3）
    if config.access_protocols.is_empty() {
        // 与 start() 行为一致：未配置 access_protocols 时默认在 config.addr 启动 gRPC
        laoflchdb_health::add_service(
            ServiceEndpoint::new("grpc", "grpc", config.addr.clone()).with_role("default"),
        );
    } else {
        for p in config.access_protocols.iter().filter(|p| p.enabled) {
            let addr = p.addr.clone().unwrap_or_else(|| config.addr.clone());
            let svc_role = p.service_id.clone().unwrap_or_default();
            match p.protocol.as_str() {
                "grpc" => {
                    laoflchdb_health::add_service(
                        ServiceEndpoint::new("grpc", "grpc", addr).with_role(svc_role),
                    );
                }
                "rest" | "http" => {
                    laoflchdb_health::add_service(
                        ServiceEndpoint::new("rest", "http", addr.clone()).with_role(svc_role),
                    );
                    health_endpoints.push(format!("http://{}/health", addr));
                }
                "s3" => {
                    laoflchdb_health::add_service(
                        ServiceEndpoint::new("s3", "s3", addr).with_role(svc_role),
                    );
                }
                _ => {}
            }
        }
    }
    laoflchdb_health::set_health_endpoints(health_endpoints);
}

async fn start_grpc_server(
    laoflchdb_service: impl crate::pb::rpc::laoflch_db_server::LaoflchDb,
    vector_service: Arc<laoflchdb_vector_service::VectorServiceImpl>,
    embedding_service: Option<std::sync::Arc<laoflchdb_embedding_service::EmbeddingIndexServiceImpl>>,
    object_store_service: Option<std::sync::Arc<laoflchdb_object_store_service::ObjectStoreServiceImpl>>,
    image_service: Option<std::sync::Arc<laoflchdb_image_service::ImageServiceImpl>>,
    face_service: Option<std::sync::Arc<laoflchdb_face_service::FaceServiceImpl>>,
    text_summarize_service: Option<std::sync::Arc<laoflchdb_text_summarize_service::TextSummarizeService>>,
    graph_service: Option<std::sync::Arc<laoflchdb_graph_service::GraphServiceImpl>>,
    addr: &str,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    use tonic::transport::Server;
    use crate::pb::rpc::laoflch_db_server::LaoflchDbServer;
    use laoflchdb_vector_service::proto::vector_service_server::VectorServiceServer;
    use laoflchdb_embedding_service::proto::embedding_index_service_server::EmbeddingIndexServiceServer;
    use laoflchdb_object_store_service::proto::object_store_service_server::ObjectStoreServiceServer;
    use laoflchdb_image_service::proto::image_service_server::ImageServiceServer;
    use laoflchdb_face_service::proto::face_service_server::FaceServiceServer;
    use laoflchdb_text_summarize_service::SummarizeServiceServer;
    use laoflchdb_graph_service::proto::graph_service_server::GraphServiceServer;

    let addr_copy = addr.to_string();
    info!("gRPC 服务监听: {}", addr_copy);

    let max_frame_size: u32 = 5 * 1024 * 1024; // 5MB（客户端切片为 4MB，留出 protobuf 编码开销空间）
    let mut server = Server::builder()
        .max_frame_size(Some(max_frame_size))
        .add_service(LaoflchDbServer::new(laoflchdb_service))
        .add_service(VectorServiceServer::from_arc(vector_service));

    // 如果有嵌入向量索引服务配置，则注册
    if let Some(embedding) = embedding_service {
        server = server.add_service(EmbeddingIndexServiceServer::new(embedding));
    }

    // 如果有对象存储服务配置，则注册
    if let Some(object_store) = object_store_service {
        server = server.add_service(ObjectStoreServiceServer::new(object_store));
    }

    // 如果有图片服务配置，则注册
    if let Some(image) = image_service {
        server = server.add_service(ImageServiceServer::new(image));
    }

    // 如果有 face 服务配置，则注册
    if let Some(face) = face_service {
        server = server.add_service(FaceServiceServer::from_arc(face));
    }

    // 如果有文本摘要服务配置，则注册
    if let Some(ts) = text_summarize_service {
        server = server.add_service(SummarizeServiceServer::new(ts));
    }

    // 如果有图服务配置，则注册（GraphQL 通过 gRPC 执行）
    if let Some(graph) = graph_service {
        server = server.add_service(GraphServiceServer::from_arc(graph));
    }

    server.serve(addr_copy.parse()?).await?;

    Ok(())
}