//! # 全文检索 Fluent 查询构造器 (ScoutBuilder & ScoutQuery & SearchResult)

use std::collections::HashMap;
use std::sync::Arc;

use loco_rs::prelude::*;
use sea_orm::{ColumnTrait, EntityTrait, Iterable, PrimaryKeyToColumn, QueryFilter};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::{config::MeilisearchConfig, engines::meilisearch::MeilisearchEngine, traits::Engine};

/// Meilisearch 检索请求参数包 (ScoutQuery)
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ScoutQuery {
    /// 全文搜索关键字
    pub q: String,
    /// 过滤条件表达式
    pub filter: Option<String>,
    /// 排序条件数组
    pub sort: Vec<String>,
    /// 返回结果限制数量
    pub limit: Option<usize>,
    /// 分页偏移量
    pub offset: Option<usize>,
}

/// Meilisearch 搜索命中响应结果 (SearchResult)
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct SearchResult {
    /// 命中的文档 JSON 列表
    pub hits: Vec<Value>,
    /// 预计总命中数
    #[serde(default)]
    pub estimated_total_hits: usize,
    /// 处理耗时 (毫秒)
    #[serde(default)]
    pub processing_time_ms: usize,
    /// 限制数量
    #[serde(default)]
    pub limit: usize,
    /// 分页偏移
    #[serde(default)]
    pub offset: usize,
}

impl SearchResult {
    /// 从命中的文档列表中提取主键字符串列表（同时兼容 `Uuid` 与整数 ID）
    #[must_use]
    pub fn extract_ids(&self) -> Vec<String> {
        self.hits
            .iter()
            .filter_map(|hit| match hit.get("id")? {
                Value::String(s) if !s.is_empty() => Some(s.clone()),
                Value::Number(n) => Some(n.to_string()),
                _ => None,
            })
            .collect()
    }
}

/// Scout Fluent 检索构造器 (ScoutBuilder)
pub struct ScoutBuilder<'a> {
    ctx: &'a AppContext,
    index_name: String,
    query: ScoutQuery,
}

impl<'a> ScoutBuilder<'a> {
    /// 创建一个新的检索构造器
    pub fn new(ctx: &'a AppContext, index_name: impl Into<String>) -> Self {
        Self {
            ctx,
            index_name: index_name.into(),
            query: ScoutQuery::default(),
        }
    }

    pub fn query(mut self, q: impl Into<String>) -> Self {
        self.query.q = q.into();
        self
    }

    pub fn filter(mut self, filter: impl Into<String>) -> Self {
        self.query.filter = Some(filter.into());
        self
    }

    pub fn sort(mut self, sort: &[&str]) -> Self {
        self.query.sort = sort.iter().map(ToString::to_string).collect();
        self
    }

    pub fn limit(mut self, limit: usize) -> Self {
        self.query.limit = Some(limit);
        self
    }

    pub fn offset(mut self, offset: usize) -> Self {
        self.query.offset = Some(offset);
        self
    }

    pub fn paginate(mut self, page: usize, per_page: usize) -> Self {
        let p = page.max(1);
        let size = per_page.max(1);
        self.query.limit = Some(size);
        self.query.offset = Some(p.saturating_sub(1).saturating_mul(size));
        self
    }

    /// 获取引擎实例（优先复用 `shared_store` 中预建的 `Arc<MeilisearchEngine>`）
    fn resolve_engine(&self) -> Result<Arc<MeilisearchEngine>> {
        if let Some(engine) = self.ctx.shared_store.get::<Arc<MeilisearchEngine>>() {
            return Ok(engine);
        }
        let config =
            MeilisearchConfig::from_ctx(self.ctx).ok_or_else(|| Error::string("Meilisearch config is not set"))?;
        Ok(Arc::new(MeilisearchEngine::new(config)?))
    }

    /// 执行检索并获取原始响应 JSON
    pub async fn get_raw(&self) -> Result<SearchResult> {
        let engine = self.resolve_engine()?;
        engine.search(&self.index_name, &self.query).await
    }

    /// 执行检索并提取字符串主键列表（兼容 `Uuid` / 整数 ID）
    pub async fn get_ids(&self) -> Result<Vec<String>> {
        Ok(self.get_raw().await?.extract_ids())
    }

    /// 执行检索并反查数据库还原实体列表（保持相关度排序，拒绝无主键全表扫描）
    pub async fn get_models<E>(&self, db: &DatabaseConnection) -> Result<Vec<E::Model>>
    where
        E: EntityTrait,
        E::Model: Send + Sync + Serialize,
        E::Column: ColumnTrait,
    {
        let ids = self.get_ids().await?;
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let primary_key = E::PrimaryKey::iter()
            .next()
            .ok_or_else(|| Error::string("Entity has no primary key column"))?;
        let col = primary_key.into_column();

        // 若主键为 UUID 则按 UUID 过滤，否则尝试按 i64 过滤
        let uuid_ids: Vec<uuid::Uuid> = ids.iter().filter_map(|s| uuid::Uuid::parse_str(s).ok()).collect();
        let query = if uuid_ids.len() == ids.len() {
            E::find().filter(col.is_in(uuid_ids))
        } else {
            let int_ids: Vec<i64> = ids.iter().filter_map(|s| s.parse::<i64>().ok()).collect();
            if int_ids.is_empty() {
                return Ok(Vec::new());
            }
            E::find().filter(col.is_in(int_ids))
        };

        let models = query
            .all(db)
            .await
            .map_err(|e| Error::string(&format!("Database query failed: {e}")))?;

        let mut model_map: HashMap<String, E::Model> = models
            .into_iter()
            .filter_map(|m| {
                let val = serde_json::to_value(&m).ok()?;
                let id_str = match val.get("id")? {
                    Value::String(s) => s.clone(),
                    Value::Number(n) => n.to_string(),
                    _ => return None,
                };
                Some((id_str, m))
            })
            .collect();

        Ok(ids.into_iter().filter_map(|id| model_map.remove(&id)).collect())
    }
}
