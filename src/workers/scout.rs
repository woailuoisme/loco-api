//! # 全文检索索引更新后台 Worker (ScoutWorker)
//!
//! 使用 tagged enum [`ScoutAction`] 消除非法载荷组合，并优先复用 `shared_store` 中的 `MeilisearchEngine`。

use std::sync::Arc;

use loco_rs::prelude::*;
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::common::scout::{
    config::MeilisearchConfig, engines::meilisearch::MeilisearchEngine, traits::Engine, traits::Searchable,
};

/// 异步索引操作指令（tagged enum 消除 `Option<Value>` 与空 `key` 非法状态）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum ScoutAction {
    Update { document: Value },
    Delete { key: String },
    Flush,
}

/// 全文检索后台 Worker 实例
pub struct ScoutWorker {
    pub ctx: AppContext,
}

/// 队列作业参数对象
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ScoutJobArgs {
    /// 目标索引名
    pub index_name: String,
    /// 索引操作指令
    pub action: ScoutAction,
}

impl ScoutWorker {
    /// 异步入列更新单个可检索模型
    pub async fn enqueue_searchable<T: Searchable + ?Sized>(ctx: &AppContext, model: &T) -> Result<()> {
        let document = model.to_searchable_value()?;
        Self::perform_later(
            ctx,
            ScoutJobArgs {
                index_name: model.searchable_as().to_string(),
                action: ScoutAction::Update { document },
            },
        )
        .await?;
        Ok(())
    }

    /// 异步入列删除单个可检索模型
    pub async fn enqueue_unsearchable<T: Searchable + ?Sized>(ctx: &AppContext, model: &T) -> Result<()> {
        let key = model.get_searchable_key();
        if key.is_empty() {
            return Err(Error::BadRequest("Searchable key must not be empty".to_string()));
        }
        Self::perform_later(
            ctx,
            ScoutJobArgs {
                index_name: model.searchable_as().to_string(),
                action: ScoutAction::Delete { key },
            },
        )
        .await?;
        Ok(())
    }
}

#[async_trait]
impl BackgroundWorker<ScoutJobArgs> for ScoutWorker {
    fn build(ctx: &AppContext) -> Self {
        Self { ctx: ctx.clone() }
    }

    async fn perform(&self, args: ScoutJobArgs) -> Result<()> {
        let engine = if let Some(cached) = self.ctx.shared_store.get::<Arc<MeilisearchEngine>>() {
            cached
        } else {
            let Some(config) = MeilisearchConfig::from_ctx(&self.ctx) else {
                tracing::warn!("Scout Worker 跳过: 未配置 Meilisearch (settings.scout.meilisearch.host)");
                return Ok(());
            };
            Arc::new(MeilisearchEngine::new(config)?)
        };

        match args.action {
            ScoutAction::Update { document } => {
                engine.update(&args.index_name, &[document]).await?;
            }
            ScoutAction::Delete { key } => {
                if key.trim().is_empty() {
                    return Err(Error::BadRequest("Scout delete key must not be empty".to_string()));
                }
                engine.delete(&args.index_name, &[&key]).await?;
            }
            ScoutAction::Flush => {
                engine.flush(&args.index_name).await?;
            }
        }

        Ok(())
    }
}
