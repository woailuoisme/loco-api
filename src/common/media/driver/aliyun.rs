//! # 阿里云 OSS 图片处理驱动 (Aliyun OSS Image Driver)

use super::{
    ImageDriver, ImageOptions, ResizeFit, encode_path_segments, sanitize_image_format, strip_scheme_and_trailing_slash,
};

/// 阿里云 OSS 图片处理服务驱动
///
/// 生成规范格式：`https://{bucket}.{endpoint}/{relative_path}?x-oss-process=image/{actions}`
#[derive(Debug, Clone)]
pub struct AliyunOssDriver {
    bucket: String,
    endpoint: String,
}

impl AliyunOssDriver {
    pub fn new(bucket: impl Into<String>, endpoint: impl Into<String>) -> Self {
        Self {
            bucket: bucket.into().trim().to_string(),
            endpoint: strip_scheme_and_trailing_slash(&endpoint.into()),
        }
    }
}

impl ImageDriver for AliyunOssDriver {
    fn build_url(&self, relative_path: &str, options: &ImageOptions) -> String {
        let encoded_path = encode_path_segments(relative_path);
        let base_url = format!("https://{}.{}/{}", self.bucket, self.endpoint, encoded_path);

        let mut actions = Vec::new();

        if options.width.is_some() || options.height.is_some() {
            let mut resize_parts = vec!["resize".to_string()];

            if let Some(fit) = options.fit {
                let m = match fit {
                    ResizeFit::Cover => "m_fill",
                    ResizeFit::Contain => "m_fit",
                    // 强制拉伸填满目标宽高应使用 m_fixed
                    ResizeFit::Fill => "m_fixed",
                    ResizeFit::Inside => "m_lfit",
                    ResizeFit::Outside => "m_mfit",
                };
                resize_parts.push(m.to_string());
            }

            if let Some(w) = options.width {
                resize_parts.push(format!("w_{w}"));
            }
            if let Some(h) = options.height {
                resize_parts.push(format!("h_{h}"));
            }

            actions.push(resize_parts.join(","));
        }

        if let Some(fmt) = options.format.as_deref().and_then(sanitize_image_format) {
            actions.push(format!("format,{fmt}"));
        }

        if let Some(q) = options.quality {
            actions.push(format!("quality,q_{}", q.clamp(1, 100)));
        }

        if actions.is_empty() {
            base_url
        } else {
            format!("{base_url}?x-oss-process=image/{}", actions.join("/"))
        }
    }
}
