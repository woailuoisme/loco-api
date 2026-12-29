use axum::{
    body::Body,
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use bytes::Bytes;

/// 媒体处理 HTTP Response 结构体 (MediaResponse)
#[derive(Debug, Clone)]
pub struct MediaResponse {
    /// 媒体二进制字节数据 (O(1) 廉价克隆与零拷贝 HTTP Body 对接)
    pub bytes: Bytes,
    /// HTTP Content-Type 类型
    pub content_type: &'static str,
    /// HTTP 缓存秒数 (`Cache-Control: public, max-age=N`)
    pub cache_max_age_secs: Option<u32>,
}

impl MediaResponse {
    /// 构造新的 MediaResponse 实例
    pub fn new(bytes: impl Into<Bytes>, content_type: &'static str) -> Self {
        Self {
            bytes: bytes.into(),
            content_type,
            cache_max_age_secs: None,
        }
    }

    /// 设置 HTTP 缓存控制 (Cache-Control: public, max-age=N)
    #[must_use]
    pub fn with_cache_secs(mut self, max_age_secs: u32) -> Self {
        self.cache_max_age_secs = Some(max_age_secs);
        self
    }

    /// 包装 PNG 格式二进制图片响应 (Content-Type: image/png)
    pub fn png(bytes: impl Into<Bytes>) -> Self {
        Self::new(bytes, "image/png")
    }

    /// 包装 JPEG 格式二进制图片响应 (Content-Type: image/jpeg)
    pub fn jpeg(bytes: impl Into<Bytes>) -> Self {
        Self::new(bytes, "image/jpeg")
    }

    /// 包装 WebP 高效格式二进制图片响应 (Content-Type: image/webp)
    pub fn webp(bytes: impl Into<Bytes>) -> Self {
        Self::new(bytes, "image/webp")
    }

    /// 包装 SVG 矢量格式字符串响应 (附加沙箱 CSP 与 `nosniff` 防 XSS)
    pub fn svg(svg_content: impl Into<String>) -> Self {
        Self::new(Bytes::from(svg_content.into()), "image/svg+xml")
    }

    /// 包装带 HTTP 缓存的媒体响应
    pub fn with_cache(bytes: impl Into<Bytes>, content_type: &'static str, max_age_secs: u32) -> Self {
        Self::new(bytes, content_type).with_cache_secs(max_age_secs)
    }
}

impl IntoResponse for MediaResponse {
    fn into_response(self) -> Response {
        let mut response = (StatusCode::OK, Body::from(self.bytes)).into_response();
        let headers = response.headers_mut();

        headers.insert(header::CONTENT_TYPE, HeaderValue::from_static(self.content_type));
        headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));

        if self.content_type == "image/svg+xml" {
            headers.insert(
                header::CONTENT_SECURITY_POLICY,
                HeaderValue::from_static("default-src 'none'; sandbox"),
            );
        }

        let cache_val = match self.cache_max_age_secs {
            Some(secs) => HeaderValue::from_str(&format!("public, max-age={secs}"))
                .unwrap_or_else(|_| HeaderValue::from_static("public, max-age=86400")),
            None => HeaderValue::from_static("public, max-age=86400"),
        };
        headers.insert(header::CACHE_CONTROL, cache_val);

        response
    }
}
