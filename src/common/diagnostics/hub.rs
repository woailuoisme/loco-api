//! # 基础设施健康诊断与探针门面 (Diagnostics Hub)

use std::{
    path::Path,
    time::{Duration, Instant},
};

use axum::body::Bytes;
use loco_rs::{config::StorageConfig, prelude::*};
use serde::{Deserialize, Serialize};
use utoipa::ToSchema;

/// 延迟耗时（毫秒）保留两位小数
#[inline]
fn round_ms(elapsed: Duration) -> f64 {
    (elapsed.as_secs_f64() * 100_000.0).round() / 100.0
}

/// 单个服务/组件探针指标 (Terminus 风格)
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ComponentHealth {
    /// 组件驱动类型 ("pg" | "mysql" | "sqlite" | "redis" | "memory" | "null" | "s3" | "local")
    pub kind: String,
    /// 组件状态 ("up" | "down")
    pub status: String,
    /// 探针响应延迟时间 (毫秒 ms)
    pub latency_ms: f64,
    /// 异常提示说明 (健康时为 None)
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

impl ComponentHealth {
    #[must_use]
    pub fn is_up(&self) -> bool {
        self.status == "up"
    }

    fn up(kind: &str, start: Instant) -> Self {
        Self {
            kind: kind.to_string(),
            status: "up".to_string(),
            latency_ms: round_ms(start.elapsed()),
            error: None,
        }
    }

    fn down(kind: &str, start: Instant, error: impl Into<String>) -> Self {
        Self {
            kind: kind.to_string(),
            status: "down".to_string(),
            latency_ms: round_ms(start.elapsed()),
            error: Some(error.into()),
        }
    }
}

/// 各基础设施核心组件健康探针集合
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct HealthChecks {
    /// 数据库健康探针
    pub db: ComponentHealth,
    /// 缓存健康探针
    pub cache: ComponentHealth,
    /// 对象存储健康探针
    pub storage: ComponentHealth,
}

/// 就绪探针总体响应结构
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct ReadinessData {
    /// 总体服务就绪状态 ("up" | "down")
    pub status: String,
    /// 基础设施各组件详细探针指标
    pub checks: HealthChecks,
}

impl ReadinessData {
    #[must_use]
    pub fn is_all_up(&self) -> bool {
        self.checks.db.is_up() && self.checks.cache.is_up() && self.checks.storage.is_up()
    }
}

/// 从真实配置推断存储驱动名称
fn storage_kind(cfg: &StorageConfig) -> &'static str {
    let raw = format!("{cfg:?}").to_ascii_lowercase();
    if raw.contains("aws") || raw.contains("s3") {
        "s3"
    } else if raw.contains("local") {
        "local"
    } else if raw.contains("memory") {
        "memory"
    } else if raw.contains("null") {
        "null"
    } else {
        "storage"
    }
}

/// 统一健康诊断中心
pub struct DiagnosticsHub;

impl DiagnosticsHub {
    /// 探针: 执行数据库 ping 存活性与延迟检测
    pub async fn check_db(ctx: &AppContext) -> ComponentHealth {
        let start = Instant::now();
        let kind =
            if ctx.config.database.uri.starts_with("postgres") || ctx.config.database.uri.starts_with("postgresql") {
                "pg"
            } else if ctx.config.database.uri.starts_with("mysql") {
                "mysql"
            } else {
                "sqlite"
            };

        match tokio::time::timeout(Duration::from_secs(3), ctx.db.ping()).await {
            Ok(Ok(_)) => ComponentHealth::up(kind, start),
            Ok(Err(err)) => ComponentHealth::down(kind, start, format!("db ping failed: {err}")),
            Err(_) => ComponentHealth::down(kind, start, "db ping timed out (3s)"),
        }
    }

    /// 探针: 执行缓存带短 TTL (10s) 的写入/读取/清理检测（防止超时泄漏 Redis Key）
    pub async fn check_cache(ctx: &AppContext) -> ComponentHealth {
        let start = Instant::now();
        let kind = match ctx.config.cache {
            loco_rs::config::CacheConfig::Redis { .. } => "redis",
            loco_rs::config::CacheConfig::InMem { .. } => "memory",
            loco_rs::config::CacheConfig::Null => "null",
            _ => "unknown",
        };

        let probe_id = uuid::Uuid::now_v7().simple();
        let test_key = format!("_health_ready_probe:{probe_id}");
        let test_val = "ping";

        let probe = async {
            ctx.cache
                .insert_with_expiry(&test_key, &test_val, Duration::from_secs(10))
                .await
                .map_err(|e| format!("cache write failed: {e}"))?;
            let res: Option<String> = ctx
                .cache
                .get(&test_key)
                .await
                .map_err(|e| format!("cache read failed: {e}"))?;
            let _ = ctx.cache.remove(&test_key).await;
            if res.as_deref() != Some(test_val) {
                return Err("cache value mismatch".to_string());
            }
            Ok(())
        };

        match tokio::time::timeout(Duration::from_secs(3), probe).await {
            Ok(Ok(())) => ComponentHealth::up(kind, start),
            Ok(Err(err)) => ComponentHealth::down(kind, start, err),
            Err(_) => ComponentHealth::down(kind, start, "cache probe timed out (3s)"),
        }
    }

    /// 探针: 对象存储探针（使用低开销 `exists` 检查避免高频 readiness 写入/泄漏；
    /// 若存储仅支持读写验证则回退单次短键校验并尽力删除）。
    pub async fn check_storage(ctx: &AppContext) -> ComponentHealth {
        let start = Instant::now();
        let kind = storage_kind(&ctx.config.storage);

        let probe_path = Path::new("_health_ready_probe_readonly_check.txt");
        let probe = async {
            // 只读探测：验证凭据、连通性与 Bucket 可访问性，不产生写放大与对象泄漏
            match ctx.storage.exists(probe_path).await {
                Ok(_) => Ok::<(), String>(()),
                Err(err) => {
                    // 某些测试/内存驱动可能不支持空键 exists，回退最小写删探测
                    tracing::debug!(error = %err, "storage exists probe failed, falling back");
                    let probe_id = uuid::Uuid::now_v7().simple();
                    let filename = format!("_health_ready_probe_{probe_id}.txt");
                    let test_path = Path::new(&filename);
                    let test_bytes = Bytes::from_static(b"ping");
                    ctx.storage
                        .upload(test_path, &test_bytes)
                        .await
                        .map_err(|e| format!("storage upload failed: {e}"))?;
                    let _ = ctx.storage.delete(test_path).await;
                    Ok(())
                }
            }
        };

        match tokio::time::timeout(Duration::from_secs(3), probe).await {
            Ok(Ok(())) => ComponentHealth::up(kind, start),
            Ok(Err(err)) => ComponentHealth::down(kind, start, err),
            Err(_) => ComponentHealth::down(kind, start, "storage probe timed out (3s)"),
        }
    }

    /// 并发检查所有就绪探针并汇总
    pub async fn check_readiness(ctx: &AppContext) -> ReadinessData {
        let (db, cache, storage) = tokio::join!(Self::check_db(ctx), Self::check_cache(ctx), Self::check_storage(ctx));
        let status = if db.is_up() && cache.is_up() && storage.is_up() {
            "up"
        } else {
            "down"
        };

        ReadinessData {
            status: status.to_string(),
            checks: HealthChecks { db, cache, storage },
        }
    }
}
