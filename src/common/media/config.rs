//! # 媒体服务配置对象 (Media Configuration)

use std::sync::Arc;

use secrecy::{ExposeSecret, SecretString};
use serde::{Deserialize, Serialize};

use super::driver::{AliyunOssDriver, CloudflareDriver, DirectDriver, ImageDriver, ImgproxyDriver};
use crate::common::config::load_setting;

fn deserialize_opt_secret<'de, D>(deserializer: D) -> std::result::Result<Option<SecretString>, D::Error>
where
    D: serde::Deserializer<'de>,
{
    Option::<String>::deserialize(deserializer).map(|opt| opt.map(SecretString::from))
}

fn serialize_opt_secret<S>(val: &Option<SecretString>, serializer: S) -> std::result::Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    match val {
        Some(_) => serializer.serialize_some("[REDACTED]"),
        None => serializer.serialize_none(),
    }
}

/// 支持的媒体驱动类型
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum MediaDriverKind {
    #[default]
    Direct,
    Imgproxy,
    Cloudflare,
    AliyunOss,
}

/// imgproxy 驱动专属配置（密钥字段脱敏）
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct ImgproxyConfig {
    #[serde(default)]
    pub endpoint: String,
    #[serde(
        default,
        deserialize_with = "deserialize_opt_secret",
        serialize_with = "serialize_opt_secret"
    )]
    pub key: Option<SecretString>,
    #[serde(
        default,
        deserialize_with = "deserialize_opt_secret",
        serialize_with = "serialize_opt_secret"
    )]
    pub salt: Option<SecretString>,
    #[serde(default)]
    pub source_base_url: Option<String>,
}

/// Cloudflare Images 驱动专属配置
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct CloudflareConfig {
    #[serde(default)]
    pub domain: String,
}

/// 阿里云 OSS 图片处理驱动专属配置
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct AliyunOssConfig {
    #[serde(default)]
    pub bucket: String,
    #[serde(default)]
    pub endpoint: String,
}

/// 媒体模块顶级配置对象
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct MediaConfig {
    #[serde(default)]
    pub driver: MediaDriverKind,
    #[serde(default)]
    pub base_url: Option<String>,
    #[serde(default)]
    pub imgproxy: Option<ImgproxyConfig>,
    #[serde(default)]
    pub cloudflare: Option<CloudflareConfig>,
    #[serde(default)]
    pub aliyun_oss: Option<AliyunOssConfig>,
}

impl MediaConfig {
    /// 从 `AppContext` 的 `settings.media` 解析加载（解析失败记 `warn`）
    #[must_use]
    pub fn from_ctx(ctx: &loco_rs::prelude::AppContext) -> Self {
        load_setting(ctx, "media").unwrap_or_default()
    }

    /// 根据配置实例化全局 `ImageDriver`
    #[must_use]
    pub fn build_driver(&self) -> Arc<dyn ImageDriver> {
        match self.driver {
            MediaDriverKind::Direct => Arc::new(DirectDriver::new(self.base_url.as_deref().unwrap_or(""))),
            MediaDriverKind::Imgproxy => {
                let cfg = self.imgproxy.clone().unwrap_or_default();
                let source_base = cfg.source_base_url.or_else(|| self.base_url.clone());
                Arc::new(ImgproxyDriver::new(
                    cfg.endpoint,
                    cfg.key.as_ref().map(ExposeSecret::expose_secret),
                    cfg.salt.as_ref().map(ExposeSecret::expose_secret),
                    source_base,
                ))
            }
            MediaDriverKind::Cloudflare => {
                let cfg = self.cloudflare.clone().unwrap_or_default();
                Arc::new(CloudflareDriver::new(cfg.domain))
            }
            MediaDriverKind::AliyunOss => {
                let cfg = self.aliyun_oss.clone().unwrap_or_default();
                Arc::new(AliyunOssDriver::new(cfg.bucket, cfg.endpoint))
            }
        }
    }
}
