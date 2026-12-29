//! # Cloudflare Images / Image Resizing 驱动 (Cloudflare Image Driver)

use super::{
    ImageDriver, ImageOptions, ResizeFit, encode_path_segments, sanitize_image_format, strip_scheme_and_trailing_slash,
};

/// Cloudflare Images / Image Resizing 驱动
///
/// 生成规范格式：`https://{domain}/cdn-cgi/image/{params}/{source_path}`
#[derive(Debug, Clone)]
pub struct CloudflareDriver {
    domain: String,
}

impl CloudflareDriver {
    pub fn new(domain: impl Into<String>) -> Self {
        Self {
            domain: strip_scheme_and_trailing_slash(&domain.into()),
        }
    }
}

impl ImageDriver for CloudflareDriver {
    fn build_url(&self, relative_path: &str, options: &ImageOptions) -> String {
        let encoded_path = encode_path_segments(relative_path);

        let mut params = Vec::new();
        if let Some(w) = options.width {
            params.push(format!("width={w}"));
        }
        if let Some(h) = options.height {
            params.push(format!("height={h}"));
        }
        if let Some(fit) = options.fit {
            let fit_str = match fit {
                ResizeFit::Cover => "cover",
                ResizeFit::Contain => "contain",
                // Cloudflare Images 中 squash 为强制拉伸填满
                ResizeFit::Fill => "squash",
                ResizeFit::Inside => "scale-down",
                ResizeFit::Outside => "crop",
            };
            params.push(format!("fit={fit_str}"));
        }
        if let Some(fmt) = options.format.as_deref().and_then(sanitize_image_format) {
            params.push(format!("format={fmt}"));
        }
        if let Some(q) = options.quality {
            params.push(format!("quality={}", q.clamp(1, 100)));
        }

        if params.is_empty() {
            format!("https://{}/{encoded_path}", self.domain)
        } else {
            format!(
                "https://{}/cdn-cgi/image/{}/{encoded_path}",
                self.domain,
                params.join(",")
            )
        }
    }
}
