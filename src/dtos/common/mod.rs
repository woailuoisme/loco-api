//! 通用数据传输对象与辅助类型 (Common DTOs)
//!
//! 严格遵循 `API.md` 第 5 章响应契约：
//! - 分页列表返回 `{"items": [...], "meta": {...}}`（`PaginatedResource<T>`）
//! - 其余成功响应直接返回 `Json<T>` 业务对象
//! - 所有错误统一通过 [`crate::errors::AppError`] 渲染为扁平 [`ApiError`]

pub mod extract;
pub mod pagination;
pub mod response;

pub use extract::{ValidJson, ValidQuery};
pub use pagination::{PageMeta, PaginatedResource, PaginationRequest};
pub use response::{ApiError, error_code_for, status_for_code};
