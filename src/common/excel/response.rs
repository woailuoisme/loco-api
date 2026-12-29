use axum::{
    body::Body,
    http::{HeaderValue, StatusCode, header},
    response::{IntoResponse, Response},
};
use bytes::Bytes;

/// 构造防头注入且兼容中文文件名的 RFC 5987 `Content-Disposition` 响应头
#[must_use]
fn content_disposition_header(raw_filename: &str) -> HeaderValue {
    let safe_name: String = raw_filename
        .chars()
        .filter(|c| !c.is_control() && !matches!(c, '"' | '\\' | '/' | ';'))
        .collect();
    let final_name = if safe_name.trim().is_empty() {
        "export.xlsx".to_string()
    } else {
        safe_name.trim().to_string()
    };

    let ascii_fallback: String = final_name.chars().map(|c| if c.is_ascii() { c } else { '_' }).collect();

    let mut utf8_encoded = String::with_capacity(final_name.len());
    for byte in final_name.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            utf8_encoded.push(byte as char);
        } else {
            use std::fmt::Write as _;
            let _ = write!(utf8_encoded, "%{byte:02X}");
        }
    }

    let val = format!("attachment; filename=\"{ascii_fallback}\"; filename*=UTF-8''{utf8_encoded}");
    HeaderValue::from_str(&val).unwrap_or_else(|_| HeaderValue::from_static("attachment"))
}

enum ExcelResponseBody {
    Bytes(Bytes),
    AsyncFile {
        file: tokio::fs::File,
        /// 非 Unix 平台在 `TempFileReader` Drop 时清理临时文件（Unix 在打开后已立即 unlink）
        cleanup_path: Option<std::path::PathBuf>,
    },
}

struct TempFileReader {
    file: tokio::fs::File,
    cleanup_path: Option<std::path::PathBuf>,
}

impl tokio::io::AsyncRead for TempFileReader {
    fn poll_read(
        mut self: std::pin::Pin<&mut Self>,
        cx: &mut std::task::Context<'_>,
        buf: &mut tokio::io::ReadBuf<'_>,
    ) -> std::task::Poll<std::io::Result<()>> {
        std::pin::Pin::new(&mut self.file).poll_read(cx, buf)
    }
}

impl Drop for TempFileReader {
    fn drop(&mut self) {
        if let Some(path) = self.cleanup_path.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Excel 文件下载响应（支持 RFC 5987 中文文件名、异步流式读取与临时文件自动回收）
pub struct ExcelResponse {
    body: ExcelResponseBody,
    filename: String,
}

impl ExcelResponse {
    /// 构造 `.xlsx` 文件内存字节流下载响应
    pub fn download(bytes: impl Into<Bytes>, filename: impl Into<String>) -> Self {
        Self {
            body: ExcelResponseBody::Bytes(bytes.into()),
            filename: filename.into(),
        }
    }

    /// 异步打开临时/导出 `.xlsx` 文件并流式下载，响应结束后自动删除源文件（防 `/tmp` PII 泄漏）。
    ///
    /// - Unix：打开 fd 后立即 `unlink`，内核在 fd 关闭时释放磁盘空间（即便进程被中断或连接断开也无泄漏）；
    /// - 其他平台：通过流 `Drop` 钩子清理。
    pub async fn download_temp_file_async(
        path: impl AsRef<std::path::Path>,
        filename: impl Into<String>,
    ) -> std::io::Result<Self> {
        let path_buf = path.as_ref().to_path_buf();
        let file = tokio::fs::File::open(&path_buf).await?;

        #[cfg(unix)]
        let cleanup_path = {
            if let Err(err) = tokio::fs::remove_file(&path_buf).await {
                tracing::warn!(path = %path_buf.display(), error = %err, "临时导出文件即时 unlink 失败");
                Some(path_buf)
            } else {
                None
            }
        };
        #[cfg(not(unix))]
        let cleanup_path = Some(path_buf);

        Ok(Self {
            body: ExcelResponseBody::AsyncFile { file, cleanup_path },
            filename: filename.into(),
        })
    }

    /// 异步打开只读 `.xlsx` 物理文件并流式下载（不删除源文件）
    pub async fn download_file_async(
        path: impl AsRef<std::path::Path>,
        filename: impl Into<String>,
    ) -> std::io::Result<Self> {
        let file = tokio::fs::File::open(path).await?;
        Ok(Self {
            body: ExcelResponseBody::AsyncFile {
                file,
                cleanup_path: None,
            },
            filename: filename.into(),
        })
    }
}

impl IntoResponse for ExcelResponse {
    fn into_response(self) -> Response {
        let disposition_value = content_disposition_header(&self.filename);

        let body = match self.body {
            ExcelResponseBody::Bytes(b) => Body::from(b),
            ExcelResponseBody::AsyncFile { file, cleanup_path } => {
                Body::from_stream(tokio_util::io::ReaderStream::new(TempFileReader { file, cleanup_path }))
            }
        };

        let mut response = Response::new(body);
        *response.status_mut() = StatusCode::OK;

        let headers = response.headers_mut();
        headers.insert(
            header::CONTENT_TYPE,
            HeaderValue::from_static("application/vnd.openxmlformats-officedocument.spreadsheetml.sheet"),
        );
        headers.insert(header::CONTENT_DISPOSITION, disposition_value);
        headers.insert(header::X_CONTENT_TYPE_OPTIONS, HeaderValue::from_static("nosniff"));
        headers.insert(
            header::CACHE_CONTROL,
            HeaderValue::from_static("no-cache, no-store, must-revalidate"),
        );

        response
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_content_disposition_rfc5987_and_header_injection_sanitized() {
        let hv = content_disposition_header("用户列表\r\n;evil.xlsx");
        let s = hv.to_str().unwrap();
        assert!(s.starts_with("attachment; filename=\""));
        assert!(s.contains("filename*=UTF-8''"));
        assert!(!s.contains('\r') && !s.contains('\n'));
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn test_download_temp_file_async_unlinks_source() {
        let path = std::env::temp_dir().join(format!("locos_excel_cleanup_{}.xlsx", uuid::Uuid::now_v7().simple()));
        tokio::fs::write(&path, b"dummy").await.unwrap();
        assert!(path.exists());
        let _resp = ExcelResponse::download_temp_file_async(&path, "report.xlsx")
            .await
            .unwrap();
        assert!(!path.exists());
    }
}
