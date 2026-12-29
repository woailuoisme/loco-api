//! Excel 导入主接口定义与二进制字节解析器

pub mod chunk;
pub mod reader;

pub use chunk::{ChunkImportSummary, import_in_chunks_from_reader};
pub use reader::ExcelRow;

use crate::common::consts;
use loco_rs::prelude::*;
use serde::{Deserialize, Serialize};
use std::io::Cursor;

/// 校验失败的单行错误明细（类似于 Laravel Excel `ValidationException` 结构）
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RowError {
    /// Excel 中的行号（从 1 开始计数，第 1 行为 Header，数据行从 2 开始）
    pub line: usize,
    /// 触发错误的列标题 / 字段名
    pub column: String,
    /// 错误发生时的单元格原始输入文本
    pub raw_value: String,
    /// 具体的错误原因与校验描述
    pub message: String,
}

/// Excel 导入汇总结果包装
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ImportResult<T> {
    /// 成功解析并通过校验的强类型数据行
    pub valid_rows: Vec<T>,
    /// 解析失败或校验不通过的错误集合（按行号与列记录）
    pub errors: Vec<RowError>,
}

impl<T> ImportResult<T> {
    /// 是否存在校验或解析错误
    pub fn has_errors(&self) -> bool {
        !self.errors.is_empty()
    }
}

/// Excel 导入接口（仿 Laravel Excel `ToModel` / `WithHeadingRow` / `WithValidation` 规范）
pub trait ExcelImport: Sized {
    /// 根据强类型零分配 `ExcelRow` 行上下文构造数据对象
    fn from_row(row: &ExcelRow) -> Result<Self, Vec<RowError>>;

    /// 指定要导入的工作表名称（默认读取第一个工作表）
    fn sheet_name() -> Option<&'static str> {
        None
    }
}

/// 海量数据分批导入配置选项
#[derive(Debug, Clone)]
pub struct ImportOptions {
    /// 每一批处理与写入数据库的数据行数（预设 1,000 行）
    pub chunk_size: usize,
    /// 允许收集的最大错误数量阈值（默认 100 条，达到阈值立即熔断提前停止解析，防止海量错误导致内存溢出）
    pub max_errors: usize,
}

impl Default for ImportOptions {
    fn default() -> Self {
        Self {
            chunk_size: consts::excel::DEFAULT_CHUNK_SIZE,
            max_errors: consts::excel::MAX_IMPORT_ERRORS,
        }
    }
}

/// 将二进制 `.xlsx` 字节流解析为强类型列表与错误集合（复用带 Zip 炸弹保护的 `import_in_chunks_from_reader`）
pub fn import_from_bytes<T: ExcelImport + Clone>(bytes: impl AsRef<[u8]>) -> Result<ImportResult<T>, Error> {
    let slice = bytes.as_ref();
    if slice.is_empty() {
        return Err(Error::BadRequest("Excel 导入数据字节流为空".to_string()));
    }

    let mut valid_rows = Vec::new();
    let options = ImportOptions::default();
    let summary = import_in_chunks_from_reader(Cursor::new(slice), &options, |chunk: &[T]| {
        valid_rows.extend(chunk.iter().cloned());
        Ok(())
    })?;

    Ok(ImportResult {
        valid_rows,
        errors: summary.errors,
    })
}
