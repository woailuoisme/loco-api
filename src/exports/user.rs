//! 用户资源 Excel 导出定义

use crate::{
    common::excel::{CellValue, ExcelExport},
    dtos::admin::AdminUserResource,
};

/// 用户导出表头 (时间统一为 UTC，与 [`AdminUserResource::row_cells`] 列顺序严格对应)
const USER_EXPORT_HEADINGS: &[&str] = &[
    "ID",
    "名称",
    "邮箱",
    "邮箱已验证",
    "角色",
    "已封禁",
    "两步验证",
    "最近登录方式",
    "封禁理由",
    "封禁到期 (UTC)",
    "最近登录时间 (UTC)",
    "创建时间 (UTC)",
    "更新时间 (UTC)",
    "注销时间 (UTC)",
];

/// 用户导出列宽（常数内存模式下 `rust_xlsxwriter` 不执行 `autofit()`）
const USER_EXPORT_WIDTHS: &[f64] = &[
    38.0, 20.0, 30.0, 12.0, 12.0, 10.0, 12.0, 16.0, 24.0, 22.0, 22.0, 22.0, 22.0, 22.0,
];

impl ExcelExport for AdminUserResource {
    fn headings() -> Vec<&'static str> {
        USER_EXPORT_HEADINGS.to_vec()
    }

    fn column_widths() -> Option<Vec<f64>> {
        Some(USER_EXPORT_WIDTHS.to_vec())
    }

    fn row_cells(&self) -> Vec<CellValue> {
        vec![
            CellValue::from(self.user.id.clone()),
            CellValue::from(self.user.name.clone()),
            CellValue::from(self.user.email.clone()),
            CellValue::from(self.user.email_verified),
            CellValue::from(self.user.role.clone()),
            CellValue::from(self.user.banned),
            CellValue::from(self.user.two_factor_enabled),
            CellValue::from(self.user.last_login_method.clone()),
            CellValue::from(self.ban_reason.clone()),
            CellValue::from(self.ban_expires.map(|d| d.naive_utc())),
            CellValue::from(self.last_login_at.map(|d| d.naive_utc())),
            CellValue::from(self.user.created_at.naive_utc()),
            CellValue::from(self.user.updated_at.naive_utc()),
            CellValue::from(self.deleted_at.map(|d| d.naive_utc())),
        ]
    }

    fn sheet_name() -> &'static str {
        "用户列表"
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_headings_and_widths_aligned() {
        assert_eq!(AdminUserResource::headings().len(), USER_EXPORT_WIDTHS.len());
    }
}
