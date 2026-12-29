//! # imgproxy 图片处理服务驱动 (imgproxy Image Driver)

use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;

use super::{ImageDriver, ImageOptions, ResizeFit, encode_path_segments, sanitize_image_format};
use crate::common::media::error::{MediaError, MediaResult};

type HmacSha256 = Hmac<Sha256>;

/// imgproxy 高性能图片转换服务驱动
///
/// 生成规范格式：`{endpoint}/{signature}/{options}/plain/{source_url}`
/// 非空的 `key`/`salt` 若不是合法 Hex 将显式报错，绝不静默降级为 `/unsafe/`。
#[derive(Clone)]
pub struct ImgproxyDriver {
    endpoint: String,
    key_bytes: Option<Vec<u8>>,
    salt_bytes: Option<Vec<u8>>,
    source_base_url: Option<String>,
}

impl std::fmt::Debug for ImgproxyDriver {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ImgproxyDriver")
            .field("endpoint", &self.endpoint)
            .field("signed", &(self.key_bytes.is_some() && self.salt_bytes.is_some()))
            .field("source_base_url", &self.source_base_url)
            .finish()
    }
}

fn decode_optional_hex(label: &str, raw: Option<&str>) -> MediaResult<Option<Vec<u8>>> {
    let Some(trimmed) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    hex::decode(trimmed)
        .map(Some)
        .map_err(|e| MediaError::InvalidInput(format!("Invalid imgproxy {label} hex: {e}")))
}

impl ImgproxyDriver {
    /// 严格构造（非空但非法的 hex 密钥/盐立即返回错误）
    pub fn try_new(
        endpoint: impl Into<String>,
        key_hex: Option<&str>,
        salt_hex: Option<&str>,
        source_base_url: Option<String>,
    ) -> MediaResult<Self> {
        let key_bytes = decode_optional_hex("key", key_hex)?;
        let salt_bytes = decode_optional_hex("salt", salt_hex)?;
        if key_bytes.is_some() != salt_bytes.is_some() {
            return Err(MediaError::InvalidInput(
                "imgproxy key and salt must both be set or both empty".to_string(),
            ));
        }

        let ep = endpoint.into().trim().trim_end_matches('/').to_string();
        let base_url = source_base_url
            .map(|s| s.trim().trim_end_matches('/').to_string())
            .filter(|s| !s.is_empty());

        Ok(Self {
            endpoint: ep,
            key_bytes,
            salt_bytes,
            source_base_url: base_url,
        })
    }

    /// 构造驱动（非法密钥配置记告警且不会生成有效签名，仅用于兼容无密钥本地测试）
    pub fn new(
        endpoint: impl Into<String>,
        key_hex: Option<&str>,
        salt_hex: Option<&str>,
        source_base_url: Option<String>,
    ) -> Self {
        match Self::try_new(endpoint, key_hex, salt_hex, source_base_url) {
            Ok(driver) => driver,
            Err(err) => {
                tracing::error!(error = %err, "imgproxy 密钥配置无效，已拒绝启用 /unsafe/ 降级");
                Self {
                    endpoint: String::new(),
                    key_bytes: None,
                    salt_bytes: None,
                    source_base_url: None,
                }
            }
        }
    }

    /// 对处理路径计算 imgproxy HMAC-SHA256 签名（Base64 URL 无填充格式）
    fn sign_path(&self, path_to_sign: &str) -> String {
        match (&self.key_bytes, &self.salt_bytes) {
            (Some(key), Some(salt)) => {
                if let Ok(mut mac) = HmacSha256::new_from_slice(key) {
                    mac.update(salt);
                    mac.update(path_to_sign.as_bytes());
                    URL_SAFE_NO_PAD.encode(mac.finalize().into_bytes())
                } else {
                    tracing::error!("imgproxy HMAC 初始化失败");
                    "invalid-signature".to_string()
                }
            }
            _ => "unsafe".to_string(),
        }
    }
}

impl ImageDriver for ImgproxyDriver {
    fn build_url(&self, relative_path: &str, options: &ImageOptions) -> String {
        let trimmed = relative_path.trim().trim_start_matches('/');
        // 防 SSRF：仅允许相对路径拼到受控 `source_base_url` / `local:///`，禁止任意外部 URL 透传
        let encoded_path = if trimmed.contains("://") {
            let parsed = url::Url::parse(trimmed).ok();
            let same_origin = parsed
                .as_ref()
                .zip(self.source_base_url.as_deref().and_then(|b| url::Url::parse(b).ok()))
                .is_some_and(|(src, base)| {
                    src.scheme() == base.scheme() && src.host_str() == base.host_str() && src.port() == base.port()
                });
            if same_origin {
                trimmed.to_string()
            } else {
                tracing::warn!(source = %trimmed, "已阻止 imgproxy 透传非受控绝对源 URL");
                return String::new();
            }
        } else {
            let seg = encode_path_segments(trimmed);
            if let Some(base) = &self.source_base_url {
                format!("{base}/{seg}")
            } else {
                format!("local:///{seg}")
            }
        };

        if self.endpoint.is_empty() {
            return String::new();
        }

        let mut parts = Vec::new();
        if options.width.is_some() || options.height.is_some() {
            let fit_str = match options.fit.unwrap_or(ResizeFit::Cover) {
                ResizeFit::Cover | ResizeFit::Outside => "fill",
                ResizeFit::Contain | ResizeFit::Inside => "fit",
                ResizeFit::Fill => "force",
            };
            let w = options.width.unwrap_or(0);
            let h = options.height.unwrap_or(0);
            parts.push(format!("rs:{fit_str}:{w}:{h}"));
        }

        if let Some(q) = options.quality {
            parts.push(format!("q:{}", q.clamp(1, 100)));
        }

        if let Some(fmt) = options.format.as_deref().and_then(sanitize_image_format) {
            parts.push(format!("ext:{fmt}"));
        }

        let options_segment = if parts.is_empty() {
            String::new()
        } else {
            format!("/{}", parts.join("/"))
        };

        let path_to_sign = format!("{options_segment}/plain/{encoded_path}");
        let signature = self.sign_path(&path_to_sign);
        format!("{}/{signature}{path_to_sign}", self.endpoint)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_try_new_rejects_invalid_hex_and_unpaired_secrets() {
        assert!(ImgproxyDriver::try_new("https://img.example.com", Some("not-hex"), Some("00"), None).is_err());
        assert!(ImgproxyDriver::try_new("https://img.example.com", Some("0011"), None, None).is_err());
        assert!(ImgproxyDriver::try_new("https://img.example.com", Some("0011"), Some("2233"), None).is_ok());
    }

    #[test]
    fn test_blocks_foreign_origin_ssrf_source() {
        let driver = ImgproxyDriver::try_new(
            "https://img.example.com",
            None,
            None,
            Some("https://cdn.example.com".to_string()),
        )
        .unwrap();
        assert_eq!(
            driver.build_url("http://169.254.169.254/latest/meta-data/", &ImageOptions::default()),
            ""
        );
    }
}
