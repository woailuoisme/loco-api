//! 分页相关数据结构 (Pagination Types)
//!
//! 全部字段遵循 `API.md` §5.1 / §6.1：`camelCase` JSON 命名，空列表 `totalPages == 0`。

use serde::{Deserialize, Serialize};
use ts_rs::TS;
use utoipa::ToSchema;

use crate::common::consts::pagination::{DEFAULT_PAGE, DEFAULT_PAGE_SIZE, MAX_PAGE_SIZE};

/// 通用分页查询提取参数 (`?page=1&pageSize=20`)
#[derive(Debug, Clone, Copy, Serialize, Deserialize, utoipa::IntoParams, utoipa::ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PaginationRequest {
    /// 页码 (从 1 开始，默认 1)
    pub page: Option<u64>,
    /// 每页数量 (默认 20，最大 100)
    pub page_size: Option<u64>,
}

impl PaginationRequest {
    #[must_use]
    pub fn new(page: Option<u64>, page_size: Option<u64>) -> Self {
        Self { page, page_size }
    }

    #[must_use]
    pub fn page(&self) -> u64 {
        self.page.unwrap_or(DEFAULT_PAGE).max(1)
    }

    #[must_use]
    pub fn page_size(&self) -> u64 {
        self.page_size.unwrap_or(DEFAULT_PAGE_SIZE).clamp(1, MAX_PAGE_SIZE)
    }

    /// 饱和运算计算 SQL offset，杜绝超大 `page` 参数引发溢出 panic / 回绕
    #[must_use]
    pub fn offset(&self) -> u64 {
        self.page().saturating_sub(1).saturating_mul(self.page_size())
    }
}

impl Default for PaginationRequest {
    fn default() -> Self {
        Self {
            page: Some(DEFAULT_PAGE),
            page_size: Some(DEFAULT_PAGE_SIZE),
        }
    }
}

/// 通用分页元数据 (`{"page": 1, "pageSize": 20, "total": 100, "totalPages": 5}`)
#[derive(Debug, Clone, Serialize, Deserialize, TS, ToSchema)]
#[serde(rename_all = "camelCase")]
pub struct PageMeta {
    #[ts(type = "number")]
    pub page: u64,
    #[ts(type = "number")]
    pub page_size: u64,
    #[ts(type = "number")]
    pub total: u64,
    #[ts(type = "number")]
    pub total_pages: u64,
}

impl PageMeta {
    /// 构造分页元数据（`total == 0` 时按 `API.md` §5.1 返回 `total_pages == 0`）
    #[must_use]
    pub fn new(page: u64, page_size: u64, total: u64) -> Self {
        let page_size = page_size.max(1);
        let total_pages = if total == 0 { 0 } else { total.div_ceil(page_size) };
        Self {
            page,
            page_size,
            total,
            total_pages,
        }
    }
}

/// 全系统唯一的分页响应信封：`{"items": [...], "meta": {...}}`
#[derive(Debug, Clone, Serialize, Deserialize, ToSchema)]
pub struct PaginatedResource<T> {
    pub items: Vec<T>,
    pub meta: PageMeta,
}

impl<T> PaginatedResource<T> {
    #[must_use]
    pub fn new(items: Vec<T>, total: u64, page: u64, page_size: u64) -> Self {
        Self {
            items,
            meta: PageMeta::new(page, page_size, total),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_pagination_query_defaults_bounds_and_overflow() {
        let q = PaginationRequest::new(None, None);
        assert_eq!(q.page(), 1);
        assert_eq!(q.page_size(), 20);
        assert_eq!(q.offset(), 0);

        let q = PaginationRequest::new(Some(0), Some(500));
        assert_eq!(q.page(), 1);
        assert_eq!(q.page_size(), 100);

        let q = PaginationRequest::new(Some(u64::MAX), Some(100));
        assert_eq!(q.offset(), u64::MAX);
    }

    #[test]
    fn test_page_meta_empty_returns_zero_total_pages() {
        let empty = PageMeta::new(1, 20, 0);
        assert_eq!(empty.total_pages, 0);

        let json = serde_json::to_value(PageMeta::new(1, 20, 25)).unwrap();
        assert_eq!(json["page"], 1);
        assert_eq!(json["pageSize"], 20);
        assert_eq!(json["total"], 25);
        assert_eq!(json["totalPages"], 2);
    }
}
