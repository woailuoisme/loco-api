//! # 仿 Laravel Scout 全文搜索引擎模块
//!
//! 提供强类型 `Searchable` 接口、Meilisearch 驱动与 Fluent 查询构造器 (`ScoutBuilder`)。
//! 后台队列入列请直接调用 `crate::workers::scout::ScoutWorker::perform_later`，保持 `common` 层无反向依赖。
//!
//! ## 示例
//! ```rust,ignore
//! use locos::common::scout::{Scout, ScoutBuilder, Searchable};
//! use serde_json::json;
//!
//! impl Searchable for Article {
//!     fn searchable_as(&self) -> &'static str { "articles" }
//!     fn get_searchable_key(&self) -> String { self.id.to_string() }
//!     fn to_searchable_value(&self) -> loco_rs::Result<serde_json::Value> {
//!         Ok(json!({ "id": self.id, "title": self.title }))
//!     }
//! }
//!
//! Scout::searchable(&ctx, &article).await?;
//! let articles = ScoutBuilder::new(&ctx, "articles")
//!     .query("Rust")
//!     .get_models::<ArticleEntity>(&ctx.db)
//!     .await?;
//! ```

pub mod builder;
pub mod config;
pub mod engines;
pub mod traits;

pub use builder::{ScoutBuilder, ScoutQuery, SearchResult};
pub use config::MeilisearchConfig;
pub use engines::MeilisearchEngine;
pub use traits::{Engine, Searchable};

use std::collections::BTreeMap;
use std::sync::Arc;

use loco_rs::prelude::*;
use serde_json::Value;

/// 全文检索同步操作入口
pub struct Scout;

impl Scout {
    /// 从 `shared_store` 或配置获取 `MeilisearchEngine`
    fn engine_from_ctx(ctx: &AppContext) -> Result<Arc<MeilisearchEngine>> {
        if let Some(engine) = ctx.shared_store.get::<Arc<MeilisearchEngine>>() {
            return Ok(engine);
        }
        let config = MeilisearchConfig::from_ctx(ctx).ok_or_else(|| Error::string("Meilisearch config is not set"))?;
        Ok(Arc::new(MeilisearchEngine::new(config)?))
    }

    /// 同步/异步更新单个模型记录至 Meilisearch 索引
    pub async fn searchable<T: Searchable + ?Sized>(ctx: &AppContext, model: &T) -> Result<()> {
        let engine = Self::engine_from_ctx(ctx)?;
        let docs = vec![model.to_searchable_value()?];
        engine.update(model.searchable_as(), &docs).await?;
        Ok(())
    }

    /// 按目标索引名分组批量更新模型记录至 Meilisearch（兼容混合索引切片）
    pub async fn searchable_batch<T: Searchable>(ctx: &AppContext, models: &[T]) -> Result<()> {
        if models.is_empty() {
            return Ok(());
        }
        let engine = Self::engine_from_ctx(ctx)?;
        let mut grouped: BTreeMap<&str, Vec<Value>> = BTreeMap::new();
        for m in models {
            grouped
                .entry(m.searchable_as())
                .or_default()
                .push(m.to_searchable_value()?);
        }
        for (index_name, docs) in grouped {
            engine.update(index_name, &docs).await?;
        }
        Ok(())
    }

    /// 从 Meilisearch 索引中删除单个模型记录
    pub async fn unsearchable<T: Searchable + ?Sized>(ctx: &AppContext, model: &T) -> Result<()> {
        let engine = Self::engine_from_ctx(ctx)?;
        let key = model.get_searchable_key();
        engine.delete(model.searchable_as(), &[&key]).await?;
        Ok(())
    }
}
