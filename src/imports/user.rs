//! 用户 Excel 导入定义

use std::str::FromStr;

use crate::{
    common::excel::{ExcelImport, ExcelRow, RowError},
    dtos::admin::UserImportRow,
    models::user::UserRole,
};

/// 用户导入表头 (按列名匹配，顺序无关)
pub const USER_IMPORT_HEADINGS: &[&str] = &["邮箱", "名称", "角色"];

impl ExcelImport for UserImportRow {
    fn from_row(row: &ExcelRow) -> Result<Self, Vec<RowError>> {
        let raw_email = row.get_string("邮箱");
        let raw_name = row.get_string("名称");
        let raw_role = row.get_string("角色");
        let email = raw_email.trim().to_lowercase();
        let name = raw_name.trim().to_string();
        let role = trim_opt(&raw_role);

        let mut errors = Vec::new();
        if let Some(ref r) = role
            && UserRole::from_str(r).is_err()
        {
            errors.push(RowError {
                line: row.line,
                column: "角色".to_string(),
                raw_value: raw_role.clone(),
                message: "角色仅允许 user 或 admin".to_string(),
            });
        }

        let item = Self {
            email,
            name,
            role: role.map(|r| r.to_ascii_lowercase()),
        };

        if let Err(validation_errors) = validator::Validate::validate(&item) {
            for (field, field_errs) in validation_errors.field_errors() {
                let (column, raw_value) = match field.as_ref() {
                    "email" => ("邮箱", raw_email.clone()),
                    "name" => ("名称", raw_name.clone()),
                    "role" => ("角色", raw_role.clone()),
                    other => (other, String::new()),
                };
                let message = field_errs
                    .first()
                    .and_then(|e| e.message.as_ref().map(ToString::to_string))
                    .unwrap_or_else(|| format!("{column}格式不合法"));
                errors.push(RowError {
                    line: row.line,
                    column: column.to_string(),
                    raw_value,
                    message,
                });
            }
        }

        if errors.is_empty() { Ok(item) } else { Err(errors) }
    }

    fn sheet_name() -> Option<&'static str> {
        Some("用户导入")
    }
}

/// 去除首尾空白，全空白视为 `None`
fn trim_opt(value: &str) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use super::*;
    use calamine::Data;

    fn make_row(email: &str, name: &str, role: &str) -> ExcelRow<'static> {
        let headers = Box::leak(Box::new(HashMap::from([
            ("邮箱".to_string(), 0usize),
            ("名称".to_string(), 1usize),
            ("角色".to_string(), 2usize),
        ])));
        let cells = Box::leak(Box::new(vec![
            Data::String(email.to_string()),
            Data::String(name.to_string()),
            Data::String(role.to_string()),
        ]));
        ExcelRow::new(2, headers, cells)
    }

    #[test]
    fn test_user_import_row_validates_email_and_role() {
        let ok = UserImportRow::from_row(&make_row("alice@example.com", "Alice", "ADMIN")).unwrap();
        assert_eq!(ok.email, "alice@example.com");
        assert_eq!(ok.role.as_deref(), Some("admin"));

        let bad_email = UserImportRow::from_row(&make_row("not-an-email", "Alice", "user")).unwrap_err();
        assert!(bad_email.iter().any(|e| e.column == "邮箱"));

        let bad_role = UserImportRow::from_row(&make_row("bob@example.com", "Bob", "supergod")).unwrap_err();
        assert!(bad_role.iter().any(|e| e.column == "角色"));
    }
}
