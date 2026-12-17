use crate::service::DatabaseService;
use crate::service::index::IndexService;
use crate::pb::rpc::{
    laoflch_db_server::LaoflchDb,
    GetRequest, GetResponse,
    PutRequest, PutResponse,
    DeleteRequest, DeleteResponse,
    CreateTableRequest, CreateTableResponse,
    DropTableRequest, DropTableResponse,
    ListTablesRequest, ListTablesResponse,
    ListTableColsRequest, ListTableColsResponse,
    UpdateTableCommentRequest, UpdateTableCommentResponse,
    UpdateColumnCommentRequest, UpdateColumnCommentResponse,
    AddRowRequest, AddRowResponse,
    GetRowRequest, GetRowResponse,
    DeleteRowRequest, DeleteRowResponse,
    UpdateRowRequest, UpdateRowResponse,
    GetAllMetaRequest, GetAllMetaResponse,
    GetSchemaInfoRequest, GetSchemaInfoResponse,
    ListSchemasRequest, ListSchemasResponse,
    GetTableMetaRequest, GetTableMetaResponse,
    QueryRequest, QueryResponse,
    SqlQueryRequest, SqlQueryResponse,
    RefreshTablesRequest, RefreshTablesResponse,
    GetVersionRequest, GetVersionResponse,
    SqlQueryResultRow,
    SqlField,
    ColumnMeta as RpcColumnMeta,
    Row as RpcRow,
    LoginRequest, LoginResponse,
    LogoutRequest, LogoutResponse,
    // Index related types
    CreateIndexRequest, CreateIndexResponse,
    DropIndexRequest, DropIndexResponse,
    ListIndicesRequest, ListIndicesResponse,
    GetIndexFieldsRequest, GetIndexFieldsResponse,
    GetIndexMetaRequest, GetIndexMetaResponse,
    SearchIndexRequest, SearchIndexResponse,
    SearchResultItem,
    GetIndexStatsRequest, GetIndexStatsResponse,
    AddDocumentRequest, AddDocumentResponse,
    GetDocumentRequest, GetDocumentResponse,
    DeleteDocumentRequest, DeleteDocumentResponse,
    ListDocumentsRequest, ListDocumentsResponse,
    ClassifyImagesRequest, ClassifyImagesResponse,
    ImageClassGroup,
};
use crate::config::PermissionAction;
use sha2::{Sha256, Digest};

/// 对密码进行 SHA256 哈希
fn hash_password(password: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(password.as_bytes());
    let result = hasher.finalize();
    hex::encode(result)
}

use protobuf::Enum;
use laoflchdb_engines::{ColumnMeta, Row, ColumnType, Query, QueryRow, SpecialFields};
use std::sync::Arc;
use std::sync::Mutex;
use tonic::{Request, Response, Status};

pub mod rest;
pub mod permission;
pub mod auth;
pub use rest::RestService;
pub use permission::{PermissionChecker, PermissionContext, PermissionCheckResult};
pub use auth::TokenManager;

#[derive(Clone)]
pub struct GrpcService {
    service: Arc<dyn DatabaseService>,
    index_service: Option<Arc<dyn IndexService>>,
    permission_checker: Option<Arc<PermissionChecker>>,
    service_id: String,
    token_manager: Arc<TokenManager>,
    image_service: Option<Arc<laoflchdb_image_service::ImageServiceImpl>>,
    embedding_service: Option<Arc<laoflchdb_embedding_service::EmbeddingIndexServiceImpl>>,
}

impl GrpcService {
    pub fn new(service: Arc<dyn DatabaseService>) -> Self {
        Self {
            service,
            index_service: None,
            permission_checker: None,
            service_id: "default".to_string(),
            token_manager: Arc::new(TokenManager::default()),
            image_service: None,
            embedding_service: None,
        }
    }

    /// 设置 IndexService
    pub fn with_index_service(mut self, index_service: Arc<dyn IndexService>) -> Self {
        self.index_service = Some(index_service);
        self
    }

    /// 设置图片服务与向量索引服务（用于图片自动分类）
    pub fn with_classify_services(
        mut self,
        image_service: Option<Arc<laoflchdb_image_service::ImageServiceImpl>>,
        embedding_service: Option<Arc<laoflchdb_embedding_service::EmbeddingIndexServiceImpl>>,
    ) -> Self {
        self.image_service = image_service;
        self.embedding_service = embedding_service;
        self
    }
    
    async fn get_user_id_from_metadata(&self, metadata: &tonic::metadata::MetadataMap) -> Option<i64> {
        if let Some(token) = metadata.get("authorization") {
            if let Ok(token_str) = token.to_str() {
                let token_str = token_str.trim_start_matches("Bearer ").trim();
                if let Some(token_info) = self.token_manager.validate_token(token_str).await {
                    return Some(token_info.user_id);
                }
            }
        }
        None
    }
    
    async fn require_authentication_async<T>(&self, request: &Request<T>) -> Result<i64, Status> {
        let metadata = request.metadata();
        match self.get_user_id_from_metadata(metadata).await {
            Some(user_id) => Ok(user_id),
            None => Err(Status::unauthenticated("Authentication required. Please login first.")),
        }
    }

    pub fn with_permissions(
        service: Arc<dyn DatabaseService>,
        permission_checker: Arc<PermissionChecker>,
        service_id: String,
    ) -> Self {
        Self {
            service,
            index_service: None,
            permission_checker: Some(permission_checker),
            service_id,
            token_manager: Arc::new(TokenManager::default()),
            image_service: None,
            embedding_service: None,
        }
    }

    pub fn with_token_manager(
        service: Arc<dyn DatabaseService>,
        permission_checker: Option<Arc<PermissionChecker>>,
        service_id: String,
        token_manager: Arc<TokenManager>,
    ) -> Self {
        Self {
            service,
            index_service: None,
            permission_checker,
            service_id,
            token_manager,
            image_service: None,
            embedding_service: None,
        }
    }

    fn check_permission(&self, schema: &str, table: Option<&str>, action: PermissionAction) -> Result<(), Status> {
        if let Some(ref checker) = self.permission_checker {
            let context = PermissionContext {
                schema: schema.to_string(),
                table: table.map(String::from),
                action,
            };
            let action_name = context.action.to_string();
            let result = checker.check_permission(&self.service_id, &context);
            if !result.allowed {
                log::warn!(
                    "Permission denied for service '{}' on action '{}': {}",
                    self.service_id,
                    action_name,
                    result.reason
                );
                return Err(Status::permission_denied(result.reason));
            }
        }
        Ok(())
    }

    /// 验证请求的认证 token
    async fn validate_auth<T>(&self, request: &Request<T>) -> Result<(), Status> {
        // 从 metadata 中获取 token
        let metadata = request.metadata();
        
        if let Some(token_value) = metadata.get("authorization") {
            if let Ok(token_str) = token_value.to_str() {
                // 移除 "Bearer " 前缀
                let token = if token_str.starts_with("Bearer ") {
                    &token_str[7..]
                } else {
                    token_str
                };
                
                if let Some(_token_info) = self.token_manager.validate_token(token).await {
                    // Token 有效，可以继续
                    return Ok(());
                }
            }
        }
        
        // 从 gRPC 请求中获取 token（可能在某些请求头中）
        Err(Status::unauthenticated("未提供有效的认证 token"))
    }

    /// 验证用户名和密码
    async fn verify_user(&self, username: &str, password: &str) -> Result<i64, String> {
        // 查询 sys.user 表查找用户
        let result = self.service
            .sql_query("sys", &format!(
                "SELECT id, password_hash FROM user WHERE username = '{}'",
                username.replace("'", "''")
            ))
            .await
            .map_err(|e| format!("数据库查询失败: {}", e))?;

        if result.rows.is_empty() {
            return Err("用户名或密码错误".to_string());
        }

        // 获取第一行结果
        let qr = &result.rows[0];
        if !qr.row.is_some() {
            return Err("用户数据异常".to_string());
        }

        let row = qr.row.get_or_default();
        if row.data.len() < 2 {
            return Err("用户数据格式错误".to_string());
        }

        // 解析 id (INT64, 第一列)
        use protobuf::CodedInputStream;
        use laoflchdb_engines::Message;
        let mut input_id = CodedInputStream::from_bytes(&row.data[0]);
        let id_field = laoflchdb_engines::Field::parse_from(&mut input_id)
            .map_err(|_| "无法解析用户ID")?;

        let user_id = match id_field.value {
            Some(laoflchdb_engines::field::field::Value::IntegerValue(i)) => i.value,
            _ => return Err("用户ID格式错误".to_string()),
        };

        // 解析 password_hash (STRING, 第二列)
        let mut input_hash = CodedInputStream::from_bytes(&row.data[1]);
        let hash_field = laoflchdb_engines::Field::parse_from(&mut input_hash)
            .map_err(|_| "无法解析密码哈希")?;

        let stored_hash = match hash_field.value {
            Some(laoflchdb_engines::field::field::Value::StringValue(s)) => s.value,
            _ => return Err("密码哈希格式错误".to_string()),
        };

        // 验证密码
        let input_hash = hash_password(password);
        if input_hash != stored_hash {
            return Err("用户名或密码错误".to_string());
        }

        Ok(user_id)
    }
}

pub struct AccessService {
    service: Arc<dyn DatabaseService>,
    index_service: Option<Arc<dyn IndexService>>,
    permission_checker: Option<Arc<PermissionChecker>>,
    token_manager: Arc<TokenManager>,
    image_service: Mutex<Option<Arc<laoflchdb_image_service::ImageServiceImpl>>>,
    embedding_service: Mutex<Option<Arc<laoflchdb_embedding_service::EmbeddingIndexServiceImpl>>>,
}

impl AccessService {
    pub fn new(service: Arc<dyn DatabaseService>) -> Self {
        Self {
            service,
            index_service: None,
            permission_checker: None,
            token_manager: Arc::new(TokenManager::default()),
            image_service: Mutex::new(None),
            embedding_service: Mutex::new(None),
        }
    }

    pub fn with_permissions(service: Arc<dyn DatabaseService>, permission_checker: Arc<PermissionChecker>) -> Self {
        Self {
            service,
            index_service: None,
            permission_checker: Some(permission_checker),
            token_manager: Arc::new(TokenManager::default()),
            image_service: Mutex::new(None),
            embedding_service: Mutex::new(None),
        }
    }

    pub fn with_permissions_and_index(service: Arc<dyn DatabaseService>, permission_checker: Arc<PermissionChecker>, index_service: Arc<dyn IndexService>) -> Self {
        Self {
            service,
            index_service: Some(index_service),
            permission_checker: Some(permission_checker),
            token_manager: Arc::new(TokenManager::default()),
            image_service: Mutex::new(None),
            embedding_service: Mutex::new(None),
        }
    }

    pub fn with_token_manager(service: Arc<dyn DatabaseService>, permission_checker: Option<Arc<PermissionChecker>>, token_manager: Arc<TokenManager>) -> Self {
        Self {
            service,
            index_service: None,
            permission_checker,
            token_manager,
            image_service: Mutex::new(None),
            embedding_service: Mutex::new(None),
        }
    }

    /// 设置 IndexService
    pub fn with_index_service(mut self, index_service: Arc<dyn IndexService>) -> Self {
        self.index_service = Some(index_service);
        self
    }

    /// 设置图片服务与向量索引服务（用于图片自动分类）
    /// 在 LaoflchDBServer::start 阶段调用，早于 get_grpc_service
    pub fn with_classify_services(
        &self,
        image_service: Option<Arc<laoflchdb_image_service::ImageServiceImpl>>,
        embedding_service: Option<Arc<laoflchdb_embedding_service::EmbeddingIndexServiceImpl>>,
    ) {
        *self.image_service.lock().unwrap() = image_service;
        *self.embedding_service.lock().unwrap() = embedding_service;
    }

    pub fn get_grpc_service(&self, service_id: Option<String>) -> GrpcService {
        let sid = service_id.unwrap_or_else(|| "default".to_string());
        let grpc_service = if let Some(ref checker) = self.permission_checker {
            if let Some(perm) = checker.get_service_policy(&sid) {
                GrpcService::with_token_manager(
                    Arc::clone(&self.service),
                    Some(Arc::clone(checker)),
                    perm.service_id.clone(),
                    Arc::clone(&self.token_manager),
                )
            } else {
                GrpcService::with_token_manager(
                    Arc::clone(&self.service),
                    Some(Arc::new(PermissionChecker::new(true))),
                    sid,
                    Arc::clone(&self.token_manager),
                )
            }
        } else {
            GrpcService::with_token_manager(
                Arc::clone(&self.service),
                Some(Arc::new(PermissionChecker::new(true))),
                sid,
                Arc::clone(&self.token_manager),
            )
        };
        
        // 如果设置了 IndexService，添加到 gRPC 服务
        let grpc_service = if let Some(ref idx) = self.index_service {
            grpc_service.with_index_service(Arc::clone(idx))
        } else {
            grpc_service
        };
        // 注入图片服务与向量索引服务（图片自动分类）
        grpc_service.with_classify_services(
            self.image_service.lock().unwrap().clone(),
            self.embedding_service.lock().unwrap().clone(),
        )
    }

    pub fn get_rest_service(&self, service_id: Option<String>) -> RestService {
        let sid = service_id.unwrap_or_else(|| "default".to_string());
        let rest_service = if let Some(ref checker) = self.permission_checker {
            if let Some(perm) = checker.get_service_policy(&sid) {
                RestService::with_token_manager(
                    Arc::clone(&self.service),
                    Arc::clone(checker),
                    perm.service_id.clone(),
                    Arc::clone(&self.token_manager),
                )
            } else {
                RestService::with_token_manager(
                    Arc::clone(&self.service),
                    Arc::new(PermissionChecker::new(true)),
                    sid,
                    Arc::clone(&self.token_manager),
                )
            }
        } else {
            RestService::with_token_manager(
                Arc::clone(&self.service),
                Arc::new(PermissionChecker::new(true)),
                sid,
                Arc::clone(&self.token_manager),
            )
        };
        
        // 如果设置了 IndexService，添加到 REST 服务
        let rest_service = if let Some(ref idx) = self.index_service {
            rest_service.with_index_service(Arc::clone(idx))
        } else {
            rest_service
        };
        rest_service
    }

    pub fn get_service(&self) -> Arc<dyn DatabaseService> {
        Arc::clone(&self.service)
    }
}

fn convert_column_meta_to_rpc(meta: &ColumnMeta) -> RpcColumnMeta {
    RpcColumnMeta {
        table_id: meta.table_id,
        column_id: meta.column_id,
        column_name: meta.column_name.clone(),
        column_type: meta.column_type.value(),
        comment: meta.comment.clone(),
    }
}

fn convert_row_from_rpc(rpc_row: RpcRow) -> Row {
    use laoflchdb_engines::{EnumOrUnknown, RowType};
    Row {
        row_type: EnumOrUnknown::new(RowType::from_i32(rpc_row.row_type).unwrap_or(RowType::ROW_TYPE_NORMAL)),
        version: rpc_row.version,
        data: rpc_row.data,
        special_fields: SpecialFields::default(),
    }
}

fn convert_row_to_rpc(row: &Row) -> RpcRow {
    RpcRow {
        row_type: row.row_type.value(),
        version: row.version,
        data: row.data.clone(),
    }
}

fn convert_query_from_rpc(req: &QueryRequest) -> Query {
    use laoflchdb_engines::{TableFilter, ColumnFilter, ColumnFilterCondition, FilterOperator, Field, EnumOrUnknown};
    use laoflchdb_engines::field::field::Value;
    use laoflchdb_engines::field::{String, Integer, Bytes, Float, List, Image};
    
    let table_filters = req.table_filters.iter().map(|tf| {
        let column_filters = tf.column_filters.iter().map(|cf| {
            let conditions = cf.conditions.iter().map(|cond| {
                let op = FilterOperator::from_i32(cond.op).unwrap_or(FilterOperator::FILTER_OPERATOR_UNSPECIFIED);
                
                let field_value = cond.value.as_ref().map(|f| {
                    let val = match f.value {
                        Some(ref v) => match v {
                            crate::pb::rpc::field::Value::StringValue(s) => Value::StringValue(String {
                                value: s.value.clone(),
                                special_fields: SpecialFields::default(),
                            }),
                            crate::pb::rpc::field::Value::IntegerValue(i) => Value::IntegerValue(Integer {
                                value: i.value,
                                special_fields: SpecialFields::default(),
                            }),
                            crate::pb::rpc::field::Value::BytesValue(b) => Value::BytesValue(Bytes {
                                value: b.value.clone(),
                                special_fields: SpecialFields::default(),
                            }),
                            crate::pb::rpc::field::Value::FloatValue(fv) => Value::FloatValue(Float {
                                value: fv.value,
                                special_fields: SpecialFields::default(),
                            }),
                            crate::pb::rpc::field::Value::ListValue(l) => Value::ListValue(List {
                                items: l.items.clone(),
                                special_fields: SpecialFields::default(),
                            }),
                            crate::pb::rpc::field::Value::ImageValue(img) => Value::ImageValue(Image {
                                data: img.data.clone(),
                                format: img.format.clone(),
                                special_fields: SpecialFields::default(),
                            }),
                        },
                        None => Value::StringValue(String { 
                            value: std::string::String::new(),
                            special_fields: SpecialFields::default(),
                        }),
                    };
                    
                    Field { value: Some(val), special_fields: SpecialFields::default() }
                });
                
                let values = cond.values.iter().map(|f| {
                    let val = match f.value {
                        Some(ref v) => match v {
                            crate::pb::rpc::field::Value::StringValue(s) => Value::StringValue(String {
                                value: s.value.clone(),
                                special_fields: SpecialFields::default(),
                            }),
                            crate::pb::rpc::field::Value::IntegerValue(i) => Value::IntegerValue(Integer {
                                value: i.value,
                                special_fields: SpecialFields::default(),
                            }),
                            crate::pb::rpc::field::Value::BytesValue(b) => Value::BytesValue(Bytes {
                                value: b.value.clone(),
                                special_fields: SpecialFields::default(),
                            }),
                            crate::pb::rpc::field::Value::FloatValue(fv) => Value::FloatValue(Float {
                                value: fv.value,
                                special_fields: SpecialFields::default(),
                            }),
                            crate::pb::rpc::field::Value::ListValue(l) => Value::ListValue(List {
                                items: l.items.clone(),
                                special_fields: SpecialFields::default(),
                            }),
                            crate::pb::rpc::field::Value::ImageValue(img) => Value::ImageValue(Image {
                                data: img.data.clone(),
                                format: img.format.clone(),
                                special_fields: SpecialFields::default(),
                            }),
                        },
                        None => Value::StringValue(String { 
                            value: std::string::String::new(),
                            special_fields: SpecialFields::default(),
                        }),
                    };
                    
                    Field { value: Some(val), special_fields: SpecialFields::default() }
                }).collect();
                
                ColumnFilterCondition {
                    op: EnumOrUnknown::new(op),
                    value: field_value.into(),
                    values,
                    special_fields: SpecialFields::default(),
                }
            }).collect();
            
            ColumnFilter {
                column_name: cf.column_name.clone(),
                conditions,
                special_fields: SpecialFields::default(),
            }
        }).collect();
        
        TableFilter {
            table_name: tf.table_name.clone(),
            column_filters,
            special_fields: SpecialFields::default(),
        }
    }).collect();
    
    Query {
        table_filters,
        limit: req.limit,
        offset: req.offset,
        projected_columns: req.projected_columns.clone(),
        special_fields: SpecialFields::default(),
    }
}

fn convert_query_row_to_rpc(qr: &QueryRow) -> crate::pb::rpc::QueryRow {
    crate::pb::rpc::QueryRow {
        table_name: qr.table_name.clone(),
        row_id: qr.row_id,
        row: qr.row.as_ref().map(|r| convert_row_to_rpc(r)),
    }
}

#[tonic::async_trait]
impl LaoflchDb for GrpcService {
    async fn login(&self, request: Request<LoginRequest>) -> Result<Response<LoginResponse>, Status> {
        let req = request.into_inner();
        
        // 验证用户名和密码
        match self.verify_user(&req.username, &req.password).await {
            Ok(user_id) => {
                // 生成 token
                let token = self.token_manager.generate_token(user_id, req.username.clone()).await;
                
                Ok(Response::new(LoginResponse {
                    success: true,
                    message: "登录成功".to_string(),
                    token,
                    user_id,
                    username: req.username,
                }))
            }
            Err(e) => Ok(Response::new(LoginResponse {
                success: false,
                message: e.to_string(),
                token: String::new(),
                user_id: 0,
                username: String::new(),
            })),
        }
    }

    async fn logout(&self, request: Request<LogoutRequest>) -> Result<Response<LogoutResponse>, Status> {
        let req = request.into_inner();
        
        if self.token_manager.revoke_token(&req.token).await {
            Ok(Response::new(LogoutResponse {
                success: true,
                message: "已注销登录".to_string(),
            }))
        } else {
            Ok(Response::new(LogoutResponse {
                success: false,
                message: "Token 不存在或已过期".to_string(),
            }))
        }
    }

    async fn get(&self, request: Request<GetRequest>) -> Result<Response<GetResponse>, Status> {
        // 验证 token
        self.validate_auth(&request).await?;
        
        let req = request.into_inner();
        let schema = if req.schema.is_empty() { "sys" } else { &req.schema };
        
        self.check_permission(schema, Some(&req.table), PermissionAction::Get)?;
        
        match self.service.get(schema, &req.table, &req.key).await {
            Ok(value) => Ok(Response::new(GetResponse {
                success: true,
                value: value.unwrap_or_default(),
                message: String::new(),
            })),
            Err(e) => Err(Status::internal(e.to_string())),
        }
    }

    async fn put(&self, request: Request<PutRequest>) -> Result<Response<PutResponse>, Status> {
        let req = request.into_inner();
        let schema = if req.schema.is_empty() { "sys" } else { &req.schema };
        
        self.check_permission(schema, Some(&req.table), PermissionAction::Put)?;
        
        match self.service.put(schema, &req.table, &req.key, &req.value).await {
            Ok(()) => Ok(Response::new(PutResponse { 
                success: true,
                message: String::new(),
            })),
            Err(e) => Err(Status::internal(e.to_string())),
        }
    }

    async fn delete(&self, request: Request<DeleteRequest>) -> Result<Response<DeleteResponse>, Status> {
        let req = request.into_inner();
        let schema = if req.schema.is_empty() { "sys" } else { &req.schema };
        
        self.check_permission(schema, Some(&req.table), PermissionAction::Delete)?;
        
        match self.service.delete(schema, &req.table, &req.key).await {
            Ok(()) => Ok(Response::new(DeleteResponse { 
                success: true,
                message: String::new(),
            })),
            Err(e) => Err(Status::internal(e.to_string())),
        }
    }

    async fn create_table(&self, request: Request<CreateTableRequest>) -> Result<Response<CreateTableResponse>, Status> {
        let req = request.into_inner();
        let schema = if req.schema.is_empty() { "sys" } else { &req.schema };
        let table_name = req.table_name.as_str();
        let table_comment = if req.comment.is_empty() { None } else { Some(req.comment.as_str()) };

        self.check_permission(schema, Some(table_name), PermissionAction::CreateTable)?;

        let columns: Vec<(u32, String, ColumnType, String)> = req.columns
            .into_iter()
            .enumerate()
            .map(|(idx, col)| {
                let ct = ColumnType::from_i32(col.column_type).unwrap_or(ColumnType::COLUMN_TYPE_STRING);
                (idx as u32, col.name, ct, col.comment)
            })
            .collect();
        
        let columns_ref: Vec<(u32, &str, ColumnType, Option<&str>)> = columns.iter()
            .map(|(id, name, col_type, comment)| {
                let col_comment = if comment.is_empty() { None } else { Some(comment.as_str()) };
                (*id, name.as_str(), *col_type, col_comment)
            })
            .collect();

        match self.service.create_table(schema, table_name, table_comment, &columns_ref).await {
            Ok(table_id) => Ok(Response::new(CreateTableResponse {
                success: true,
                table_id,
                message: String::new(),
            })),
            Err(e) => Err(Status::internal(e.to_string())),
        }
    }

    async fn drop_table(&self, request: Request<DropTableRequest>) -> Result<Response<DropTableResponse>, Status> {
        let req = request.into_inner();
        let schema = if req.schema.is_empty() { "sys" } else { &req.schema };
        
        self.check_permission(schema, Some(&req.table_name), PermissionAction::DropTable)?;
        
        match self.service.drop_table(schema, &req.table_name).await {
            Ok(()) => Ok(Response::new(DropTableResponse {
                success: true,
                message: String::new(),
            })),
            Err(e) => Err(Status::internal(e.to_string())),
        }
    }

    async fn list_tables(&self, request: Request<ListTablesRequest>) -> Result<Response<ListTablesResponse>, Status> {
        let req = request.into_inner();
        let schema = if req.schema.is_empty() { "sys" } else { &req.schema };
        
        self.check_permission(schema, None, PermissionAction::ListTables)?;
        
        match self.service.list_tables(schema).await {
            Ok(tables) => Ok(Response::new(ListTablesResponse {
                success: true,
                tables,
                message: String::new(),
            })),
            Err(e) => Err(Status::internal(e.to_string())),
        }
    }

    async fn list_table_cols(&self, request: Request<ListTableColsRequest>) -> Result<Response<ListTableColsResponse>, Status> {
        let req = request.into_inner();
        let schema = if req.schema.is_empty() { "sys" } else { &req.schema };
        
        self.check_permission(schema, Some(&req.table_name), PermissionAction::ListTableCols)?;
        
        match self.service.list_table_cols(schema, &req.table_name).await {
            Ok(columns) => Ok(Response::new(ListTableColsResponse {
                success: true,
                columns: columns.iter().map(convert_column_meta_to_rpc).collect(),
                message: String::new(),
            })),
            Err(e) => Err(Status::internal(e.to_string())),
        }
    }

    async fn update_table_comment(&self, request: Request<UpdateTableCommentRequest>) -> Result<Response<UpdateTableCommentResponse>, Status> {
        let req = request.into_inner();
        let schema = if req.schema.is_empty() { "sys" } else { &req.schema };
        
        match self.service.update_table_comment(schema, &req.table_name, &req.comment).await {
            Ok(_) => Ok(Response::new(UpdateTableCommentResponse {
                success: true,
                message: "表注释更新成功".to_string(),
            })),
            Err(e) => Err(Status::internal(e.to_string())),
        }
    }

    async fn update_column_comment(&self, request: Request<UpdateColumnCommentRequest>) -> Result<Response<UpdateColumnCommentResponse>, Status> {
        let req = request.into_inner();
        let schema = if req.schema.is_empty() { "sys" } else { &req.schema };
        
        match self.service.update_column_comment(schema, &req.table_name, &req.column_name, &req.comment).await {
            Ok(_) => Ok(Response::new(UpdateColumnCommentResponse {
                success: true,
                message: "字段注释更新成功".to_string(),
            })),
            Err(e) => Err(Status::internal(e.to_string())),
        }
    }

    async fn add_row(&self, request: Request<AddRowRequest>) -> Result<Response<AddRowResponse>, Status> {
        let req = request.into_inner();
        let schema = if req.schema.is_empty() { "sys" } else { &req.schema };
        let row = req.row.ok_or_else(|| Status::invalid_argument("Row is required"))?;
        let db_row = convert_row_from_rpc(row);
        
        self.check_permission(schema, Some(&req.table_name), PermissionAction::AddRow)?;
        
        match self.service.add_row(schema, &req.table_name, &db_row).await {
            Ok(row_id) => Ok(Response::new(AddRowResponse {
                success: true,
                row_id,
                message: String::new(),
            })),
            Err(e) => Err(Status::internal(e.to_string())),
        }
    }

    async fn get_row(&self, request: Request<GetRowRequest>) -> Result<Response<GetRowResponse>, Status> {
        let req = request.into_inner();
        let schema = if req.schema.is_empty() { "sys" } else { &req.schema };
        
        self.check_permission(schema, Some(&req.table_name), PermissionAction::GetRow)?;
        
        match self.service.get_row(schema, &req.table_name, req.row_id).await {
            Ok(Some(row)) => Ok(Response::new(GetRowResponse {
                success: true,
                row: Some(convert_row_to_rpc(&row)),
                message: String::new(),
            })),
            Ok(None) => Ok(Response::new(GetRowResponse {
                success: true,
                row: None,
                message: "Row not found".to_string(),
            })),
            Err(e) => Err(Status::internal(e.to_string())),
        }
    }

    async fn delete_row(&self, request: Request<DeleteRowRequest>) -> Result<Response<DeleteRowResponse>, Status> {
        let req = request.into_inner();
        let schema = if req.schema.is_empty() { "sys" } else { &req.schema };
        
        self.check_permission(schema, Some(&req.table_name), PermissionAction::DeleteRow)?;
        
        match self.service.delete_row(schema, &req.table_name, req.row_id).await {
            Ok(()) => Ok(Response::new(DeleteRowResponse {
                success: true,
                message: String::new(),
            })),
            Err(e) => Err(Status::internal(e.to_string())),
        }
    }

    async fn update_row(&self, request: Request<UpdateRowRequest>) -> Result<Response<UpdateRowResponse>, Status> {
        let req = request.into_inner();
        let schema = if req.schema.is_empty() { "sys" } else { &req.schema };
        let row = req.row.ok_or_else(|| Status::invalid_argument("Row is required"))?;
        let db_row = convert_row_from_rpc(row);
        
        self.check_permission(schema, Some(&req.table_name), PermissionAction::UpdateRow)?;
        
        match self.service.update_row(schema, &req.table_name, req.row_id, &db_row).await {
            Ok(()) => Ok(Response::new(UpdateRowResponse {
                success: true,
                message: String::new(),
            })),
            Err(e) => Err(Status::internal(e.to_string())),
        }
    }

    async fn get_all_meta(&self, request: Request<GetAllMetaRequest>) -> Result<Response<GetAllMetaResponse>, Status> {
        let req = request.into_inner();
        let schema = if req.schema.is_empty() { "sys" } else { &req.schema };
        
        self.check_permission(schema, None, PermissionAction::GetAllMeta)?;
        
        match self.service.get_all_meta(schema).await {
            Ok(meta_json) => Ok(Response::new(GetAllMetaResponse {
                success: true,
                meta_json,
                message: String::new(),
            })),
            Err(e) => Err(Status::internal(e.to_string())),
        }
    }

    async fn get_schema_info(&self, request: Request<GetSchemaInfoRequest>) -> Result<Response<GetSchemaInfoResponse>, Status> {
        let req = request.into_inner();
        let schema = if req.schema.is_empty() { "sys" } else { &req.schema };
        
        self.check_permission(schema, None, PermissionAction::GetSchemaInfo)?;
        
        match self.service.get_schema_info(schema).await {
            Ok(info_json) => Ok(Response::new(GetSchemaInfoResponse {
                success: true,
                info_json,
                message: String::new(),
            })),
            Err(e) => Err(Status::internal(e.to_string())),
        }
    }

    async fn list_schemas(&self, request: Request<ListSchemasRequest>) -> Result<Response<ListSchemasResponse>, Status> {
        let _req = request.into_inner();
        
        self.check_permission("sys", None, PermissionAction::ListTables)?;
        
        match self.service.list_schemas().await {
            Ok(schemas) => Ok(Response::new(ListSchemasResponse {
                success: true,
                schemas,
                message: String::new(),
            })),
            Err(e) => Err(Status::internal(e.to_string())),
        }
    }

    async fn get_version(&self, request: Request<GetVersionRequest>) -> Result<Response<GetVersionResponse>, Status> {
        let _req = request.into_inner();

        // 编译期 feature / 构建变体信息（cpu 或 cuda）
        let (features, variant, note) = crate::build_info::summary();
        let features_text = if features.is_empty() {
            "none".to_string()
        } else {
            features.join(",")
        };

        Ok(Response::new(GetVersionResponse {
            success: true,
            version: env!("CARGO_PKG_VERSION").to_string(),
            build_info: format!(
                "Rust {} | variant: {} | features: {}",
                rustc_version_runtime::version(),
                variant,
                features_text
            ),
            message: String::new(),
            features: features.into_iter().map(|f| f.to_string()).collect(),
            build_variant: variant.to_string(),
            feature_note: note.to_string(),
        }))
    }

    async fn get_table_meta(&self, request: Request<GetTableMetaRequest>) -> Result<Response<GetTableMetaResponse>, Status> {
        let req = request.into_inner();
        let schema = if req.schema.is_empty() { "sys" } else { &req.schema };
        
        self.check_permission(schema, Some(&req.table_name), PermissionAction::GetTableMeta)?;
        
        match self.service.get_table_meta(schema, &req.table_name).await {
            Ok(Some(meta)) => Ok(Response::new(GetTableMetaResponse {
                success: true,
                table_id: meta.table_id,
                table_name: meta.table_name,
                column_count: meta.column_count,
                message: String::new(),
            })),
            Ok(None) => Err(Status::not_found("Table not found")),
            Err(e) => Err(Status::internal(e.to_string())),
        }
    }

    async fn query(&self, request: Request<QueryRequest>) -> Result<Response<QueryResponse>, Status> {
        let req = request.into_inner();
        let schema = if req.schema.is_empty() { "sys" } else { &req.schema };
        
        self.check_permission(schema, None, PermissionAction::Query)?;
        
        let db_query = convert_query_from_rpc(&req);
        
        match self.service.query(schema, &db_query).await {
            Ok(result) => {
                let rows: Vec<_> = result.rows.iter().map(convert_query_row_to_rpc).collect();
                Ok(Response::new(QueryResponse {
                    success: true,
                    rows,
                    message: String::new(),
                }))
            },
            Err(e) => Err(Status::internal(e.to_string())),
        }
    }

    async fn sql_query(&self, request: Request<SqlQueryRequest>) -> Result<Response<SqlQueryResponse>, Status> {
        self.require_authentication_async(&request).await?;
        
        let req = request.into_inner();
        let schema = if req.schema.is_empty() { "sys" } else { &req.schema };
        let sql = req.sql.as_str();
        
        self.check_permission(schema, None, PermissionAction::Query)?;
        
        match self.service.sql_query(schema, sql).await {
            Ok(result) => {
                let columns = if !result.columns.is_empty() {
                    result.columns.clone()
                } else if !result.rows.is_empty() {
                    if let Some(first_row) = result.rows.first() {
                        if first_row.row.is_some() {
                            let row = first_row.row.get_or_default();
                            row.data.iter().enumerate()
                                .map(|(idx, _)| format!("col_{}", idx))
                                .collect()
                        } else {
                            Vec::new()
                        }
                    } else {
                        Vec::new()
                    }
                } else {
                    Vec::new()
                };
                let mut rows: Vec<SqlQueryResultRow> = Vec::new();
                
                for qr in &result.rows {
                    if qr.row.is_some() {
                        let row = qr.row.get_or_default();
                        let mut fields: Vec<SqlField> = Vec::new();
                        for data in &row.data {
                            use protobuf::CodedInputStream;
                            use laoflchdb_engines::Message;
                            let mut input = CodedInputStream::from_bytes(data);
                            if let Ok(field) = laoflchdb_engines::Field::parse_from(&mut input) {
                                use laoflchdb_engines::field::field::Value;
                                let sql_field = match field.value {
                                    Some(Value::StringValue(s)) => SqlField {
                                        value: Some(crate::pb::rpc::sql_field::Value::StringValue(s.value)),
                                    },
                                    Some(Value::IntegerValue(i)) => SqlField {
                                        value: Some(crate::pb::rpc::sql_field::Value::Int64Value(i.value)),
                                    },
                                    Some(Value::FloatValue(f)) => SqlField {
                                        value: Some(crate::pb::rpc::sql_field::Value::FloatValue(f.value)),
                                    },
                                    Some(Value::BytesValue(b)) => SqlField {
                                        value: Some(crate::pb::rpc::sql_field::Value::BytesValue(b.value)),
                                    },
                                    _ => SqlField {
                                        value: Some(crate::pb::rpc::sql_field::Value::StringValue(String::new())),
                                    },
                                };
                                fields.push(sql_field);
                            } else {
                                if let Ok(s) = String::from_utf8(data.clone()) {
                                    if let Ok(num) = s.parse::<i64>() {
                                        fields.push(SqlField {
                                            value: Some(crate::pb::rpc::sql_field::Value::Int64Value(num)),
                                        });
                                    } else if let Ok(f) = s.parse::<f64>() {
                                        fields.push(SqlField {
                                            value: Some(crate::pb::rpc::sql_field::Value::FloatValue(f)),
                                        });
                                    } else {
                                        fields.push(SqlField {
                                            value: Some(crate::pb::rpc::sql_field::Value::StringValue(s)),
                                        });
                                    }
                                } else {
                                    fields.push(SqlField {
                                        value: Some(crate::pb::rpc::sql_field::Value::BytesValue(data.clone())),
                                    });
                                }
                            }
                        }
                        rows.push(SqlQueryResultRow { values: fields });
                    }
                }
                
                Ok(Response::new(SqlQueryResponse {
                    success: true,
                    rows,
                    columns,
                    message: String::new(),
                }))
            },
            Err(e) => Err(Status::internal(e.to_string())),
        }
    }
    
    async fn refresh_tables(&self, request: Request<RefreshTablesRequest>) -> Result<Response<RefreshTablesResponse>, Status> {
        let req = request.into_inner();
        let schema = if req.schema.is_empty() { "sys" } else { &req.schema };
        
        self.check_permission(schema, None, PermissionAction::Query)?;
        
        match self.service.refresh_tables(schema).await {
            Ok(tables) => Ok(Response::new(RefreshTablesResponse {
                success: true,
                tables,
                message: String::new(),
            })),
            Err(e) => Err(Status::internal(e.to_string())),
        }
    }
    
    // ==================== Index gRPC 接口 ====================
    
    async fn create_index(&self, request: Request<CreateIndexRequest>) -> Result<Response<CreateIndexResponse>, Status> {
        if let Err(e) = self.validate_auth(&request).await {
            return Ok(Response::new(CreateIndexResponse {
                success: false,
                index_id: 0,
                message: e.message().to_string(),
            }));
        }
        
        let index_service = match self.index_service.as_ref() {
            Some(s) => s,
            None => {
                return Ok(Response::new(CreateIndexResponse {
                    success: false,
                    index_id: 0,
                    message: "Index service not configured".to_string(),
                }));
            }
        };
        
        let req = request.into_inner();
        let index_name = req.index_name.as_str();
        
        let columns: Vec<(u32, &str, ColumnType, Option<&str>)> = req.fields
            .iter()
            .enumerate()
            .map(|(idx, field)| {
                let ct = ColumnType::from_i32(field.field_type).unwrap_or(ColumnType::COLUMN_TYPE_STRING);
                let comment = if field.comment.is_empty() { None } else { Some(field.comment.as_str()) };
                (idx as u32, field.name.as_str(), ct, comment)
            })
            .collect();
        
        match index_service.create_index(index_name, &columns).await {
            Ok(index_id) => Ok(Response::new(CreateIndexResponse {
                success: true,
                index_id,
                message: String::new(),
            })),
            Err(e) => Ok(Response::new(CreateIndexResponse {
                success: false,
                index_id: 0,
                message: e.to_string(),
            })),
        }
    }
    
    async fn drop_index(&self, request: Request<DropIndexRequest>) -> Result<Response<DropIndexResponse>, Status> {
        if let Err(e) = self.validate_auth(&request).await {
            return Ok(Response::new(DropIndexResponse {
                success: false,
                message: e.message().to_string(),
            }));
        }
        
        let index_service = match self.index_service.as_ref() {
            Some(s) => s,
            None => {
                return Ok(Response::new(DropIndexResponse {
                    success: false,
                    message: "Index service not configured".to_string(),
                }));
            }
        };
        
        let req = request.into_inner();
        
        match index_service.drop_index(&req.index_name).await {
            Ok(()) => Ok(Response::new(DropIndexResponse {
                success: true,
                message: String::new(),
            })),
            Err(e) => Ok(Response::new(DropIndexResponse {
                success: false,
                message: e.to_string(),
            })),
        }
    }
    
    async fn list_indices(&self, request: Request<ListIndicesRequest>) -> Result<Response<ListIndicesResponse>, Status> {
        if let Err(e) = self.validate_auth(&request).await {
            return Ok(Response::new(ListIndicesResponse {
                success: false,
                index_names: vec![],
                message: e.message().to_string(),
            }));
        }
        
        let _req = request.into_inner();
        let index_service = match self.index_service.as_ref() {
            Some(s) => s,
            None => {
                return Ok(Response::new(ListIndicesResponse {
                    success: false,
                    index_names: vec![],
                    message: "Index service not configured".to_string(),
                }));
            }
        };
        
        match index_service.list_indices().await {
            Ok(indices) => Ok(Response::new(ListIndicesResponse {
                success: true,
                index_names: indices,
                message: String::new(),
            })),
            Err(e) => Ok(Response::new(ListIndicesResponse {
                success: false,
                index_names: vec![],
                message: e.to_string(),
            })),
        }
    }
    
    async fn get_index_fields(&self, request: Request<GetIndexFieldsRequest>) -> Result<Response<GetIndexFieldsResponse>, Status> {
        if let Err(e) = self.validate_auth(&request).await {
            return Ok(Response::new(GetIndexFieldsResponse {
                success: false,
                fields: vec![],
                message: e.message().to_string(),
            }));
        }
        
        let index_service = match self.index_service.as_ref() {
            Some(s) => s,
            None => {
                return Ok(Response::new(GetIndexFieldsResponse {
                    success: false,
                    fields: vec![],
                    message: "Index service not configured".to_string(),
                }));
            }
        };
        
        let req = request.into_inner();
        
        match index_service.get_index_fields(&req.index_name).await {
            Ok(fields) => {
                let rpc_fields: Vec<RpcColumnMeta> = fields.iter()
                    .map(|f| RpcColumnMeta {
                        table_id: f.table_id,
                        column_id: f.column_id,
                        column_name: f.column_name.clone(),
                        column_type: f.column_type.value(),
                        comment: f.comment.clone(),
                    })
                    .collect();
                Ok(Response::new(GetIndexFieldsResponse {
                    success: true,
                    fields: rpc_fields,
                    message: String::new(),
                }))
            },
            Err(e) => Ok(Response::new(GetIndexFieldsResponse {
                success: false,
                fields: vec![],
                message: e.to_string(),
            })),
        }
    }
    
    async fn get_index_meta(&self, request: Request<GetIndexMetaRequest>) -> Result<Response<GetIndexMetaResponse>, Status> {
        if let Err(e) = self.validate_auth(&request).await {
            return Ok(Response::new(GetIndexMetaResponse {
                success: false,
                index_id: 0,
                index_name: String::new(),
                column_count: 0,
                comment: String::new(),
                message: e.message().to_string(),
            }));
        }
        
        let index_service = match self.index_service.as_ref() {
            Some(s) => s,
            None => {
                return Ok(Response::new(GetIndexMetaResponse {
                    success: false,
                    index_id: 0,
                    index_name: String::new(),
                    column_count: 0,
                    comment: String::new(),
                    message: "Index service not configured".to_string(),
                }));
            }
        };
        
        let req = request.into_inner();
        let index_name_for_resp = req.index_name.clone();
        let not_found_msg = format!("Index '{}' not found", index_name_for_resp);
        
        match index_service.get_index_meta(&req.index_name).await {
            Ok(Some(meta)) => Ok(Response::new(GetIndexMetaResponse {
                success: true,
                index_id: meta.table_id,
                index_name: meta.table_name,
                column_count: meta.column_count,
                comment: meta.comment,
                message: String::new(),
            })),
            Ok(None) => Ok(Response::new(GetIndexMetaResponse {
                success: false,
                index_id: 0,
                index_name: index_name_for_resp,
                column_count: 0,
                comment: String::new(),
                message: not_found_msg,
            })),
            Err(e) => Ok(Response::new(GetIndexMetaResponse {
                success: false,
                index_id: 0,
                index_name: index_name_for_resp,
                column_count: 0,
                comment: String::new(),
                message: e.to_string(),
            })),
        }
    }
    
    async fn search_index(&self, request: Request<SearchIndexRequest>) -> Result<Response<SearchIndexResponse>, Status> {
        if let Err(e) = self.validate_auth(&request).await {
            return Ok(Response::new(SearchIndexResponse {
                success: false,
                results: vec![],
                message: e.message().to_string(),
            }));
        }
        
        let index_service = match self.index_service.as_ref() {
            Some(s) => s,
            None => {
                return Ok(Response::new(SearchIndexResponse {
                    success: false,
                    results: vec![],
                    message: "Index service not configured".to_string(),
                }));
            }
        };
        
        let req = request.into_inner();
        let limit = req.limit.map(|l| l as usize);
        
        // 如果指定了多字段查询，使用多字段搜索
        if !req.field_queries.is_empty() {
            match index_service.search_multi_field(&req.index_name, req.field_queries.clone(), limit).await {
                Ok(results) => {
                    let items: Vec<SearchResultItem> = results.iter()
                        .map(|r| SearchResultItem {
                            doc_id: r.doc_id.clone(),
                            score: r.score,
                            fields: r.fields.clone(),
                        })
                        .collect();
                    Ok(Response::new(SearchIndexResponse {
                        success: true,
                        results: items,
                        message: String::new(),
                    }))
                },
                Err(e) => Ok(Response::new(SearchIndexResponse {
                    success: false,
                    results: vec![],
                    message: e.to_string(),
                })),
            }
        } else {
            match index_service.search(&req.index_name, &req.query, limit).await {
                Ok(results) => {
                    let items: Vec<SearchResultItem> = results.iter()
                        .map(|r| SearchResultItem {
                            doc_id: r.doc_id.clone(),
                            score: r.score,
                            fields: r.fields.clone(),
                        })
                        .collect();
                    Ok(Response::new(SearchIndexResponse {
                        success: true,
                        results: items,
                        message: String::new(),
                    }))
                },
                Err(e) => Ok(Response::new(SearchIndexResponse {
                    success: false,
                    results: vec![],
                    message: e.to_string(),
                })),
            }
        }
    }
    
    async fn get_index_stats(&self, request: Request<GetIndexStatsRequest>) -> Result<Response<GetIndexStatsResponse>, Status> {
        if let Err(e) = self.validate_auth(&request).await {
            return Ok(Response::new(GetIndexStatsResponse {
                success: false,
                total_indices: 0,
                index_names: vec![],
                message: e.message().to_string(),
            }));
        }
        
        let _req = request.into_inner();
        let index_service = match self.index_service.as_ref() {
            Some(s) => s,
            None => {
                return Ok(Response::new(GetIndexStatsResponse {
                    success: false,
                    total_indices: 0,
                    index_names: vec![],
                    message: "Index service not configured".to_string(),
                }));
            }
        };
        
        match index_service.get_stats().await {
            Ok(stats) => Ok(Response::new(GetIndexStatsResponse {
                success: true,
                total_indices: stats.total_indices as u32,
                index_names: stats.index_names,
                message: String::new(),
            })),
            Err(e) => Ok(Response::new(GetIndexStatsResponse {
                success: false,
                total_indices: 0,
                index_names: vec![],
                message: e.to_string(),
            })),
        }
    }
    
    async fn add_document(&self, request: Request<AddDocumentRequest>) -> Result<Response<AddDocumentResponse>, Status> {
        if let Err(e) = self.validate_auth(&request).await {
            return Ok(Response::new(AddDocumentResponse {
                success: false,
                doc_id: String::new(),
                message: e.message().to_string(),
            }));
        }
        
        let index_service = match self.index_service.as_ref() {
            Some(s) => s,
            None => {
                return Ok(Response::new(AddDocumentResponse {
                    success: false,
                    doc_id: String::new(),
                    message: "Index service not configured".to_string(),
                }));
            }
        };
        
        let req = request.into_inner();
        
        match index_service.add_document(&req.index_name, &req.doc_id, req.fields).await {
            Ok(doc_id) => Ok(Response::new(AddDocumentResponse {
                success: true,
                doc_id: doc_id.to_string(),
                message: String::new(),
            })),
            Err(e) => Ok(Response::new(AddDocumentResponse {
                success: false,
                doc_id: String::new(),
                message: e.to_string(),
            })),
        }
    }
    
    async fn get_document(&self, request: Request<GetDocumentRequest>) -> Result<Response<GetDocumentResponse>, Status> {
        if let Err(e) = self.validate_auth(&request).await {
            return Ok(Response::new(GetDocumentResponse {
                success: false,
                doc_id: String::new(),
                fields: std::collections::HashMap::new(),
                message: e.message().to_string(),
            }));
        }
        
        let index_service = match self.index_service.as_ref() {
            Some(s) => s,
            None => {
                return Ok(Response::new(GetDocumentResponse {
                    success: false,
                    doc_id: String::new(),
                    fields: std::collections::HashMap::new(),
                    message: "Index service not configured".to_string(),
                }));
            }
        };
        
        let req = request.into_inner();
        let doc_id_for_resp = req.doc_id.clone();
        let not_found_msg = format!("Document '{}' not found in index '{}'", req.doc_id, req.index_name);
        
        match index_service.get_document(&req.index_name, &req.doc_id).await {
            Ok(Some(doc)) => Ok(Response::new(GetDocumentResponse {
                success: true,
                doc_id: doc.doc_id,
                fields: doc.fields,
                message: String::new(),
            })),
            Ok(None) => Ok(Response::new(GetDocumentResponse {
                success: false,
                doc_id: doc_id_for_resp,
                fields: std::collections::HashMap::new(),
                message: not_found_msg,
            })),
            Err(e) => Ok(Response::new(GetDocumentResponse {
                success: false,
                doc_id: doc_id_for_resp,
                fields: std::collections::HashMap::new(),
                message: e.to_string(),
            })),
        }
    }
    
    async fn delete_document(&self, request: Request<DeleteDocumentRequest>) -> Result<Response<DeleteDocumentResponse>, Status> {
        if let Err(e) = self.validate_auth(&request).await {
            return Ok(Response::new(DeleteDocumentResponse {
                success: false,
                message: e.message().to_string(),
            }));
        }
        
        let index_service = match self.index_service.as_ref() {
            Some(s) => s,
            None => {
                return Ok(Response::new(DeleteDocumentResponse {
                    success: false,
                    message: "Index service not configured".to_string(),
                }));
            }
        };
        
        let req = request.into_inner();
        
        match index_service.delete_document(&req.index_name, &req.doc_id).await {
            Ok(_) => Ok(Response::new(DeleteDocumentResponse {
                success: true,
                message: String::new(),
            })),
            Err(e) => Ok(Response::new(DeleteDocumentResponse {
                success: false,
                message: e.to_string(),
            })),
        }
    }

    async fn list_documents(&self, request: Request<ListDocumentsRequest>) -> Result<Response<ListDocumentsResponse>, Status> {
        if let Err(e) = self.validate_auth(&request).await {
            return Ok(Response::new(ListDocumentsResponse {
                success: false,
                documents: vec![],
                total: 0,
                offset: 0,
                limit: 0,
                has_prev_page: false,
                has_next_page: false,
                message: e.message().to_string(),
            }));
        }

        let index_service = match self.index_service.as_ref() {
            Some(s) => s,
            None => {
                return Ok(Response::new(ListDocumentsResponse {
                    success: false,
                    documents: vec![],
                    total: 0,
                    offset: 0,
                    limit: 0,
                    has_prev_page: false,
                    has_next_page: false,
                    message: "Index service not configured".to_string(),
                }));
            }
        };

        let req = request.into_inner();
        let offset = req.offset.map(|o| o as usize);
        let limit = req.limit.map(|l| l as usize);

        match index_service.scan_documents(&req.index_name, offset, limit).await {
            Ok(page) => {
                let documents: Vec<SearchResultItem> = page.documents.iter()
                    .map(|r| SearchResultItem {
                        doc_id: r.doc_id.clone(),
                        score: r.score,
                        fields: r.fields.clone(),
                    })
                    .collect();
                Ok(Response::new(ListDocumentsResponse {
                    success: true,
                    documents,
                    total: page.total,
                    offset: page.offset as u32,
                    limit: page.limit as u32,
                    has_prev_page: page.has_prev_page,
                    has_next_page: page.has_next_page,
                    message: String::new(),
                }))
            },
            Err(e) => Ok(Response::new(ListDocumentsResponse {
                success: false,
                documents: vec![],
                total: 0,
                offset: 0,
                limit: 0,
                has_prev_page: false,
                has_next_page: false,
                message: e.to_string(),
            })),
        }
    }

    /// 图片自动分类（HDBSCAN，转发到图片服务）
    async fn classify_images(
        &self,
        request: Request<ClassifyImagesRequest>,
    ) -> Result<Response<ClassifyImagesResponse>, Status> {
        if let Err(e) = self.validate_auth(&request).await {
            return Ok(Response::new(ClassifyImagesResponse {
                success: false,
                message: e.message().to_string(),
                groups: vec![],
                total: 0,
                noise_count: 0,
            }));
        }

        let image_service = match self.image_service.as_ref() {
            Some(s) => s,
            None => {
                return Ok(Response::new(ClassifyImagesResponse {
                    success: false,
                    message: "图片服务未启用".to_string(),
                    groups: vec![],
                    total: 0,
                    noise_count: 0,
                }));
            }
        };

        use laoflchdb_image_service::proto::image_service_server::ImageService;
        use laoflchdb_image_service::proto::ClassifyImagesRequest as ImageClassifyImagesRequest;
        let req = request.into_inner();
        let img_req = ImageClassifyImagesRequest {
            bucket: req.bucket.clone(),
            index_name: req.index_name.clone(),
            min_cluster_size: req.min_cluster_size,
            min_samples: req.min_samples,
        };
        let resp = image_service
            .classify_images(tonic::Request::new(img_req))
            .await
            .map_err(|e| e)?
            .into_inner();
        Ok(Response::new(ClassifyImagesResponse {
            success: resp.success,
            message: resp.message,
            groups: resp
                .groups
                .into_iter()
                .map(|g| ImageClassGroup {
                    name: g.name,
                    category: g.category,
                    keys: g.keys,
                })
                .collect(),
            total: resp.total,
            noise_count: resp.noise_count,
        }))
    }
}
