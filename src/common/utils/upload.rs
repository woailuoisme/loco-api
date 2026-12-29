//! # 高性能文件上传工具 (File Upload Utility)
//!
//! 提供支持单/多文件上传、防 OOM 内存溢出流式读取、扩展名与 MIME 白名单校验及灵活命名/路径策略的文件上传工具。

use axum::extract::multipart::Field;
use chrono::Utc;
use loco_rs::prelude::*;
use sha2::{Digest, Sha256};
use std::{borrow::Cow, collections::HashSet, path::Path as StdPath};
use uuid::Uuid;

use crate::common::consts::storage::{DEFAULT_MAX_FILE_SIZE, DEFAULT_MAX_TOTAL_UPLOAD_SIZE};

/// 文件命名策略枚举
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum NamingStrategy {
    /// UUID 随机独立文件名: `{prefix}/{yyyy}/{mm}/{dd}/{uuid}.{ext}`
    #[default]
    Uuid,
    /// 日期与 UUID 组合文件名: `{prefix}/{yyyyMMdd}_{uuid}/{filename}`
    DateUuid,
    /// SHA-256 内容哈希文件名 (自动去重): `{prefix}/{hash_prefix}/{full_hash}.{ext}`
    Hash,
    /// 原始文件名 (防穿越处理后): `{prefix}/{yyyy}/{mm}/{dd}/{sanitized_filename}`
    Original,
}

/// 上传配置选项 Builder
#[derive(Debug, Clone)]
pub struct UploadConfig {
    /// 单文件字节上限 (Byte)
    pub max_file_size: usize,
    /// 单次上传总字节上限 (Byte)
    pub max_total_size: usize,
    /// 业务前缀目录 (如 "avatars", "documents")
    pub prefix: String,
    /// 允许的文件扩展名白名单（全小写集合，高效 O(1) 校验）
    pub allowed_extensions: Option<HashSet<String>>,
    /// 允许的 MIME Content-Type 前缀白名单（如 `["image/", "application/pdf"]`）
    pub allowed_mime_prefixes: Option<Vec<String>>,
    /// 命名策略
    pub naming_strategy: NamingStrategy,
}

impl Default for UploadConfig {
    fn default() -> Self {
        Self {
            max_file_size: DEFAULT_MAX_FILE_SIZE,
            max_total_size: DEFAULT_MAX_TOTAL_UPLOAD_SIZE,
            prefix: "uploads".to_string(),
            allowed_extensions: None,
            allowed_mime_prefixes: None,
            naming_strategy: NamingStrategy::Uuid,
        }
    }
}

impl UploadConfig {
    /// 创建新配置构建器
    #[must_use]
    pub fn new() -> Self {
        Self::default()
    }

    /// 设置单文件最大字节数
    #[must_use]
    pub fn max_file_size(mut self, size: usize) -> Self {
        self.max_file_size = size;
        self
    }

    /// 设置单次上传总最大字节数
    #[must_use]
    pub fn max_total_size(mut self, size: usize) -> Self {
        self.max_total_size = size;
        self
    }

    /// 设置存储目录前缀
    #[must_use]
    pub fn prefix(mut self, prefix: impl Into<String>) -> Self {
        self.prefix = prefix.into();
        self
    }

    /// 设置扩展名白名单 (转换为小写 HashSet 提高查找效率)
    #[must_use]
    pub fn allowed_extensions(mut self, exts: &[&str]) -> Self {
        self.allowed_extensions = Some(exts.iter().map(|s| s.to_lowercase()).collect());
        self
    }

    /// 设置 MIME 前缀白名单 (例如 `&["image/", "application/pdf"]`)
    #[must_use]
    pub fn allowed_mime_prefixes(mut self, mimes: &[&str]) -> Self {
        self.allowed_mime_prefixes = Some(mimes.iter().map(ToString::to_string).collect());
        self
    }

    /// 设置命名策略
    #[must_use]
    pub fn naming_strategy(mut self, strategy: NamingStrategy) -> Self {
        self.naming_strategy = strategy;
        self
    }
}

/// 高性能文件上传处理工具
pub struct UploadUtil;

impl UploadUtil {
    /// 安全清理文件名（拦截空名、`.`、`..`、控制字符与路径分隔符）
    #[must_use]
    pub fn sanitize_filename(raw_filename: Option<&str>) -> Cow<'_, str> {
        let name = raw_filename.unwrap_or("unnamed_file").trim();
        let needs_sanitize = name.is_empty()
            || matches!(name, "." | "..")
            || name.contains(['\\', '/'])
            || name.chars().any(char::is_control);

        if !needs_sanitize {
            return Cow::Borrowed(name);
        }

        let cleaned: String = name.replace('\\', "/").chars().filter(|c| !c.is_control()).collect();
        let candidate = StdPath::new(&cleaned)
            .file_name()
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty() && !matches!(*s, "." | ".."))
            .unwrap_or("unnamed_file");
        Cow::Owned(candidate.to_string())
    }

    /// 校验并归一化存储相对路径 Key（阻止空路径、前导/尾随斜杠、`.`、`..` 与控制字符）
    pub fn sanitize_key(raw: &str) -> Result<String> {
        use std::path::Component;

        let trimmed = raw.trim();
        if trimmed.is_empty()
            || trimmed.ends_with('/')
            || trimmed.chars().any(char::is_control)
            || trimmed.contains('\\')
        {
            return Err(Error::BadRequest("Invalid file path".to_string()));
        }

        let mut parts = Vec::new();
        for comp in StdPath::new(trimmed).components() {
            match comp {
                Component::Normal(seg) => {
                    let s = seg
                        .to_str()
                        .ok_or_else(|| Error::BadRequest("Invalid file path encoding".to_string()))?;
                    if s.is_empty() || matches!(s, "." | "..") {
                        return Err(Error::BadRequest("Invalid file path".to_string()));
                    }
                    parts.push(s);
                }
                _ => return Err(Error::BadRequest("Invalid file path".to_string())),
            }
        }

        if parts.is_empty() {
            return Err(Error::BadRequest("Invalid file path".to_string()));
        }
        Ok(parts.join("/"))
    }

    /// 基于文件头魔数检测是否为安全栅格图片（PNG / JPEG / GIF / WebP，排除 SVG）
    #[must_use]
    pub fn sniff_safe_image_mime(bytes: &[u8]) -> Option<&'static str> {
        if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            Some("image/png")
        } else if bytes.starts_with(b"\xff\xd8\xff") {
            Some("image/jpeg")
        } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
            Some("image/gif")
        } else if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
            Some("image/webp")
        } else {
            None
        }
    }

    /// 提取文件扩展名 (零堆分配引用切片)
    #[must_use]
    pub fn get_extension(filename: &str) -> &str {
        StdPath::new(filename)
            .extension()
            .and_then(|ext| ext.to_str())
            .unwrap_or("")
    }

    /// 校验文件扩展名与 MIME 类型
    pub fn validate_file(filename: &str, content_type: Option<&str>, config: &UploadConfig) -> Result<()> {
        let ext = Self::get_extension(filename);
        let ext_lowercase = ext.to_lowercase();

        // 校验扩展名白名单 (O(1) HashSet 查找)
        if let Some(ref allowed_exts) = config.allowed_extensions
            && !allowed_exts.contains(&ext_lowercase)
        {
            tracing::warn!(filename = %filename, ext = %ext, "File extension not allowed");
            return Err(Error::BadRequest(format!("File extension '.{ext}' is not allowed")));
        }

        // 校验 MIME 类型白名单（大小写不敏感前缀匹配）
        if let Some(ref allowed_mimes) = config.allowed_mime_prefixes {
            let ct = content_type.unwrap_or("").to_ascii_lowercase();
            let matched = allowed_mimes
                .iter()
                .any(|prefix| ct.starts_with(&prefix.to_ascii_lowercase()));
            if !matched {
                tracing::warn!(filename = %filename, content_type = ?content_type, "MIME type not allowed");
                return Err(Error::BadRequest(format!("Content-Type '{ct}' is not allowed")));
            }
        }

        Ok(())
    }

    /// 分块流式读取 Multipart Field 内容（初始容量预分配防内存多次重分配与爆满）
    pub async fn read_field_bounded(field: &mut Field<'_>, max_size: usize) -> Result<Vec<u8>> {
        // 预分配 8KB 初始缓冲区减少前期扩容重分配开销
        let mut buffer = Vec::with_capacity(8192);

        while let Some(chunk) = field.chunk().await.map_err(|err| {
            tracing::warn!(error = %err, "Error reading multipart chunk stream");
            Error::BadRequest(format!("Failed to read stream chunk: {err}"))
        })? {
            let next_len = buffer.len().checked_add(chunk.len());
            if next_len.is_none_or(|total| total > max_size) {
                tracing::warn!(
                    current_len = buffer.len(),
                    chunk_len = chunk.len(),
                    max_size = max_size,
                    "File exceeded maximum allowed byte limit"
                );
                return Err(Error::BadRequest(format!(
                    "File size exceeds limit of {max_size} bytes"
                )));
            }
            buffer.extend_from_slice(&chunk);
        }

        Ok(buffer)
    }

    /// 根据命名策略生成存储 Key
    pub fn generate_storage_key(filename: &str, bytes: &[u8], config: &UploadConfig) -> String {
        let now = Utc::now();
        let yyyy = now.format("%Y").to_string();
        let mm = now.format("%m").to_string();
        let dd = now.format("%d").to_string();
        let ext = Self::get_extension(filename);
        let ext_suffix = if ext.is_empty() {
            String::new()
        } else {
            format!(".{ext}")
        };

        let prefix = config.prefix.trim_matches('/');
        let join_prefix = |rest: String| {
            if prefix.is_empty() {
                rest
            } else {
                format!("{prefix}/{rest}")
            }
        };

        match config.naming_strategy {
            NamingStrategy::Uuid => {
                let uuid = Uuid::now_v7();
                join_prefix(format!("{yyyy}/{mm}/{dd}/{uuid}{ext_suffix}"))
            }
            NamingStrategy::DateUuid => {
                let date_str = now.format("%Y%m%d_%H%M%S").to_string();
                let uuid = Uuid::now_v7();
                join_prefix(format!("{date_str}_{uuid}/{filename}"))
            }
            NamingStrategy::Hash => {
                let hash_result = hex::encode(Sha256::digest(bytes));
                let hash_sub = &hash_result[..2];
                join_prefix(format!("{hash_sub}/{hash_result}{ext_suffix}"))
            }
            NamingStrategy::Original => join_prefix(format!("{yyyy}/{mm}/{dd}/{filename}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_sanitize_filename() {
        assert_eq!(UploadUtil::sanitize_filename(Some("../../etc/passwd")), "passwd");
        assert_eq!(UploadUtil::sanitize_filename(Some("..")), "unnamed_file");
        assert_eq!(UploadUtil::sanitize_filename(Some(".")), "unnamed_file");
        assert_eq!(UploadUtil::sanitize_filename(Some("")), "unnamed_file");
        assert_eq!(UploadUtil::sanitize_filename(Some("bad\0name.png")), "badname.png");
        assert_eq!(
            UploadUtil::sanitize_filename(Some("C:\\Windows\\system32\\cmd.exe")),
            "cmd.exe"
        );
        assert_eq!(UploadUtil::sanitize_filename(None), "unnamed_file");
        // 零堆分配 Borrowed 检查
        if let Cow::Borrowed(b) = UploadUtil::sanitize_filename(Some("safe_photo.jpg")) {
            assert_eq!(b, "safe_photo.jpg");
        } else {
            panic!("Expected borrowed Cow for safe filename");
        }
    }

    #[test]
    fn test_sanitize_key_and_sniff_mime() {
        assert!(UploadUtil::sanitize_key("").is_err());
        assert!(UploadUtil::sanitize_key("./foo").is_err());
        assert!(UploadUtil::sanitize_key("../foo").is_err());
        assert!(UploadUtil::sanitize_key("dir/").is_err());
        assert_eq!(UploadUtil::sanitize_key("a/b/c.png").unwrap(), "a/b/c.png");
        assert_eq!(
            UploadUtil::sniff_safe_image_mime(b"\x89PNG\r\n\x1a\nrest"),
            Some("image/png")
        );
        assert_eq!(UploadUtil::sniff_safe_image_mime(b"<svg></svg>"), None);
    }

    #[test]
    fn test_get_extension() {
        assert_eq!(UploadUtil::get_extension("avatar.PNG"), "PNG");
        assert_eq!(UploadUtil::get_extension("archive.tar.gz"), "gz");
        assert_eq!(UploadUtil::get_extension("noext"), "");
    }

    #[test]
    fn test_validate_file_extensions() {
        let config = UploadConfig::new().allowed_extensions(&["png", "jpg", "pdf"]);
        UploadUtil::validate_file("image.png", None, &config).unwrap();
        UploadUtil::validate_file("image.JPG", None, &config).unwrap();
        assert!(UploadUtil::validate_file("script.sh", None, &config).is_err());
    }

    #[test]
    fn test_generate_storage_key_strategies() {
        let bytes = b"hello content";

        let cfg_uuid = UploadConfig::new()
            .prefix("avatars")
            .naming_strategy(NamingStrategy::Uuid);
        let key_uuid = UploadUtil::generate_storage_key("photo.jpg", bytes, &cfg_uuid);
        assert!(key_uuid.starts_with("avatars/"));
        assert!(key_uuid.ends_with(".jpg"));

        let cfg_hash = UploadConfig::new()
            .prefix("files")
            .naming_strategy(NamingStrategy::Hash);
        let key_hash = UploadUtil::generate_storage_key("document.pdf", bytes, &cfg_hash);
        assert!(key_hash.starts_with("files/"));
        assert!(key_hash.ends_with(".pdf"));
    }
}
