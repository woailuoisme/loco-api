//! # Meilisearch 全文搜索引擎驱动 (Meilisearch Engine)

use std::time::Duration;

use async_trait::async_trait;
use loco_rs::prelude::*;
use meilisearch_sdk::client::Client;
use serde_json::Value;

use crate::common::scout::{
    builder::{ScoutQuery, SearchResult},
    config::MeilisearchConfig,
    traits::Engine,
};

/// Meilisearch 全文搜索引擎驱动结构体（推荐通过 `AppContext::shared_store` 共享复用）
#[derive(Clone)]
pub struct MeilisearchEngine {
    client: Client,
    config: MeilisearchConfig,
}

impl MeilisearchEngine {
    /// 创建 `MeilisearchEngine` 实例
    pub fn new(config: MeilisearchConfig) -> Result<Self> {
        let client = Client::new(&config.host, config.expose_api_key())
            .map_err(|e| Error::string(&format!("Meilisearch client init failed: {e}")))?;
        Ok(Self { client, config })
    }

    /// 获取底层官方 SDK Client 句柄
    #[must_use]
    pub fn client(&self) -> &Client {
        &self.client
    }

    fn timeout(&self) -> Duration {
        Duration::from_secs(self.config.timeout_sec.max(1))
    }
}

/// 构造 Meilisearch 异步任务响应 JSON（task_uid + index_uid）
fn task_response(task_uid: u32, index_uid: Option<&str>) -> Value {
    serde_json::json!({
        "task_uid": task_uid,
        "index_uid": index_uid,
    })
}

#[async_trait]
impl Engine for MeilisearchEngine {
    async fn update(&self, index_name: &str, docs: &[Value]) -> Result<Value> {
        let prefixed_index = self.config.prefixed_index(index_name);
        let index = self.client.index(&prefixed_index);

        let task_info = tokio::time::timeout(self.timeout(), index.add_documents(docs, Some("id")))
            .await
            .map_err(|_| Error::string("Meilisearch update timed out"))?
            .map_err(|e| Error::string(&format!("Meilisearch update failed: {e}")))?;

        tracing::info!(
            task_uid = task_info.task_uid,
            index = %prefixed_index,
            doc_count = docs.len(),
            "Meilisearch 文档已提交索引任务"
        );

        Ok(task_response(task_info.task_uid, task_info.index_uid.as_deref()))
    }

    async fn delete(&self, index_name: &str, ids: &[&str]) -> Result<Value> {
        let prefixed_index = self.config.prefixed_index(index_name);
        let index = self.client.index(&prefixed_index);

        let task_info = tokio::time::timeout(self.timeout(), index.delete_documents(ids))
            .await
            .map_err(|_| Error::string("Meilisearch delete timed out"))?
            .map_err(|e| Error::string(&format!("Meilisearch delete failed: {e}")))?;

        tracing::info!(
            task_uid = task_info.task_uid,
            index = %prefixed_index,
            id_count = ids.len(),
            "Meilisearch 文档批量删除请求已提交"
        );

        Ok(task_response(task_info.task_uid, task_info.index_uid.as_deref()))
    }

    async fn flush(&self, index_name: &str) -> Result<Value> {
        let prefixed_index = self.config.prefixed_index(index_name);
        let index = self.client.index(&prefixed_index);

        let task_info = tokio::time::timeout(self.timeout(), index.delete_all_documents())
            .await
            .map_err(|_| Error::string("Meilisearch flush timed out"))?
            .map_err(|e| Error::string(&format!("Meilisearch flush failed: {e}")))?;

        tracing::info!(
            task_uid = task_info.task_uid,
            index = %prefixed_index,
            "Meilisearch 索引清空请求已提交"
        );

        Ok(task_response(task_info.task_uid, task_info.index_uid.as_deref()))
    }

    async fn search(&self, index_name: &str, query: &ScoutQuery) -> Result<SearchResult> {
        let prefixed_index = self.config.prefixed_index(index_name);
        let index = self.client.index(&prefixed_index);

        let sort_refs: Vec<&str> = query.sort.iter().map(String::as_str).collect();
        let mut search_builder = index.search();
        search_builder.with_query(&query.q);

        if let Some(filter) = &query.filter {
            search_builder.with_filter(filter);
        }
        if !sort_refs.is_empty() {
            search_builder.with_sort(&sort_refs);
        }
        if let Some(limit) = query.limit {
            search_builder.with_limit(limit);
        }
        if let Some(offset) = query.offset {
            search_builder.with_offset(offset);
        }

        let search_results = tokio::time::timeout(self.timeout(), search_builder.execute::<Value>())
            .await
            .map_err(|_| Error::string("Meilisearch search timed out"))?
            .map_err(|e| Error::string(&format!("Meilisearch search failed: {e}")))?;

        let hits: Vec<Value> = search_results.hits.into_iter().map(|h| h.result).collect();
        let estimated_total_hits = search_results.estimated_total_hits.unwrap_or(hits.len());

        Ok(SearchResult {
            hits,
            estimated_total_hits,
            processing_time_ms: search_results.processing_time_ms,
            limit: query.limit.unwrap_or(20),
            offset: query.offset.unwrap_or(0),
        })
    }
}
