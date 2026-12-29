//! 海量数据分批导入与 Zip 炸弹前置防护实现
//!
//! > **说明**：`calamine` 解析 `.xlsx` 时仍会把单个工作表反序列化为 `Range<Data>`，
//! > 因此本模块在打开前强制校验 Zip 解压体积上限与最大导入行数，防止内存耗尽。

use std::io::{Read, Seek, SeekFrom};

use calamine::{Reader, Xlsx};
use loco_rs::prelude::*;
use serde::{Deserialize, Serialize};

use super::{ExcelImport, ImportOptions, RowError, reader};

/// 单个 `.xlsx` 压缩包最大允许总解压体积（100 MiB，防 Zip 炸弹）
const MAX_XLSX_UNCOMPRESSED_BYTES: u64 = 100 * 1024 * 1024;
/// 最大允许压缩比（解压 / 压缩）
const MAX_XLSX_COMPRESSION_RATIO: u64 = 100;
/// 单个 `.xlsx` 最大允许工作表数量
const MAX_XLSX_SHEETS: usize = 32;
/// 单次导入最大允许数据行数
const MAX_IMPORT_ROWS: usize = 100_000;

/// 扫描 Zip Central Directory 预检未压缩总大小与压缩比（零额外 crate 依赖）
pub(super) fn check_xlsx_zip_limits<R: Read + Seek>(reader: &mut R) -> Result<(), Error> {
    let compressed_len = reader
        .seek(SeekFrom::End(0))
        .map_err(|_| Error::BadRequest("无法读取 Excel 文件大小".to_string()))?;
    if compressed_len == 0 {
        return Err(Error::BadRequest("Excel 文件为空".to_string()));
    }

    // 读取末尾至多 65 KiB + 22 字节定位 EOCD (`PK\x05\x06`)
    let tail_len = compressed_len.min(65_557) as usize;
    reader
        .seek(SeekFrom::End(-(tail_len as i64)))
        .map_err(|_| Error::BadRequest("无法读取 Excel 文件尾".to_string()))?;
    let mut tail = vec![0u8; tail_len];
    reader
        .read_exact(&mut tail)
        .map_err(|_| Error::BadRequest("无法读取 Excel 文件尾".to_string()))?;

    let eocd_pos = tail
        .windows(4)
        .rposition(|w| w == [0x50, 0x4b, 0x05, 0x06])
        .ok_or_else(|| Error::BadRequest("非法的 XLSX (ZIP) 文件结构".to_string()))?;
    if eocd_pos + 22 > tail.len() {
        return Err(Error::BadRequest("损坏的 XLSX 文件头".to_string()));
    }

    let cd_size = u32::from_le_bytes(tail[eocd_pos + 12..eocd_pos + 16].try_into().unwrap_or([0; 4])) as u64;
    let cd_offset = u32::from_le_bytes(tail[eocd_pos + 16..eocd_pos + 20].try_into().unwrap_or([0; 4])) as u64;

    if cd_offset.saturating_add(cd_size) > compressed_len || cd_size > 16 * 1024 * 1024 {
        return Err(Error::BadRequest("非法的 XLSX 中央目录".to_string()));
    }

    reader
        .seek(SeekFrom::Start(cd_offset))
        .map_err(|_| Error::BadRequest("无法定位 XLSX 中央目录".to_string()))?;
    let mut cd = vec![0u8; cd_size as usize];
    reader
        .read_exact(&mut cd)
        .map_err(|_| Error::BadRequest("读取 XLSX 中央目录失败".to_string()))?;

    let mut pos = 0usize;
    let mut total_uncompressed = 0u64;
    while pos + 46 <= cd.len() {
        if cd[pos..pos + 4] != [0x50, 0x4b, 0x01, 0x02] {
            break;
        }
        let uncomp = u32::from_le_bytes(cd[pos + 24..pos + 28].try_into().unwrap_or([0; 4])) as u64;
        let fname_len = u16::from_le_bytes(cd[pos + 28..pos + 30].try_into().unwrap_or([0; 2])) as usize;
        let extra_len = u16::from_le_bytes(cd[pos + 30..pos + 32].try_into().unwrap_or([0; 2])) as usize;
        let comment_len = u16::from_le_bytes(cd[pos + 32..pos + 34].try_into().unwrap_or([0; 2])) as usize;

        total_uncompressed = total_uncompressed.saturating_add(uncomp);
        if total_uncompressed > MAX_XLSX_UNCOMPRESSED_BYTES {
            return Err(Error::BadRequest("Excel 解压体积超过安全上限".to_string()));
        }
        pos = pos
            .saturating_add(46)
            .saturating_add(fname_len)
            .saturating_add(extra_len)
            .saturating_add(comment_len);
    }

    if total_uncompressed
        > compressed_len
            .saturating_mul(MAX_XLSX_COMPRESSION_RATIO)
            .max(1024 * 1024)
    {
        return Err(Error::BadRequest("Excel 压缩比异常，已拒绝解析".to_string()));
    }

    reader
        .seek(SeekFrom::Start(0))
        .map_err(|_| Error::BadRequest("重置 Excel Reader 失败".to_string()))?;
    Ok(())
}

/// 分批回调导入执行结果汇总
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ChunkImportSummary {
    /// 成功解析并通过校验处理的总数据行数
    pub total_valid_rows: usize,
    /// 解析失败或校验不通过的错误明细集合
    pub errors: Vec<RowError>,
}

impl ChunkImportSummary {
    /// 是否存在校验或解析错误
    #[must_use]
    pub fn has_errors(&self) -> bool {
        !self.errors.is_empty()
    }
}

/// 带 Zip 炸弹保护、错误熔断与分批回调的 Excel 导入 API
pub fn import_in_chunks_from_reader<R, T, F>(
    mut reader: R,
    options: &ImportOptions,
    mut on_chunk_cb: F,
) -> Result<ChunkImportSummary, Error>
where
    R: Read + Seek,
    T: ExcelImport,
    F: FnMut(&[T]) -> Result<(), Error>,
{
    check_xlsx_zip_limits(&mut reader)?;

    let mut workbook: Xlsx<_> = calamine::open_workbook_from_rs(reader).map_err(|e| {
        tracing::error!("打开 Excel Reader 失败: {:?}", e);
        Error::BadRequest("无法识别的 Excel 文件格式".to_string())
    })?;

    let all_sheets = workbook.sheet_names();
    if all_sheets.len() > MAX_XLSX_SHEETS {
        return Err(Error::BadRequest(format!(
            "Excel 工作表数量超过安全上限 ({MAX_XLSX_SHEETS})"
        )));
    }
    let target_sheets = reader::resolve_target_sheets(&all_sheets, T::sheet_name())?;

    let chunk_size = options.chunk_size.max(1);
    let mut chunk_buffer = Vec::with_capacity(chunk_size);
    let mut errors = Vec::new();
    let mut total_valid_rows = 0usize;
    let mut seen_data_rows = 0usize;
    let mut should_stop = false;

    for sheet_name in target_sheets {
        if should_stop {
            break;
        }

        let range = match workbook.worksheet_range(&sheet_name) {
            Ok(r) => r,
            Err(e) => {
                tracing::error!(sheet = %sheet_name, error = ?e, "读取工作表失败");
                continue;
            }
        };

        let mut rows_iter = range.rows();
        let Some(header_row) = rows_iter.next() else {
            continue;
        };

        let headers_map = reader::build_headers_map(header_row);

        for (row_idx, row_cells) in rows_iter.enumerate() {
            if errors.len() >= options.max_errors {
                tracing::warn!(max_errors = options.max_errors, "Excel 导入错误达熔断上限，提前中止");
                should_stop = true;
                break;
            }
            if seen_data_rows >= MAX_IMPORT_ROWS {
                return Err(Error::BadRequest(format!(
                    "Excel 导入行数超过单次上限 ({MAX_IMPORT_ROWS})"
                )));
            }

            if reader::is_empty_row(row_cells) {
                continue;
            }
            seen_data_rows += 1;

            let line_number = row_idx + 2;
            let excel_row = reader::ExcelRow::new(line_number, &headers_map, row_cells);

            match T::from_row(&excel_row) {
                Ok(item) => {
                    chunk_buffer.push(item);
                    total_valid_rows += 1;
                }
                Err(mut errs) => errors.append(&mut errs),
            }

            if chunk_buffer.len() >= chunk_size {
                on_chunk_cb(&chunk_buffer)?;
                chunk_buffer.clear();
            }
        }
    }

    if !chunk_buffer.is_empty() {
        on_chunk_cb(&chunk_buffer)?;
        chunk_buffer.clear();
    }

    Ok(ChunkImportSummary {
        total_valid_rows,
        errors,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_check_xlsx_zip_limits_rejects_zip_bomb_entry() {
        // Synthetic ZIP with 1 central directory entry claiming 200 MiB uncompressed size
        let mut cd = Vec::new();
        cd.extend_from_slice(&[0x50, 0x4b, 0x01, 0x02]);
        cd.extend_from_slice(&[0u8; 16]); // version/flags/method/time/date/CRC (offset 4..20)
        cd.extend_from_slice(&100_u32.to_le_bytes()); // compressed size (offset 20..24)
        cd.extend_from_slice(&(200_u32 * 1024 * 1024).to_le_bytes()); // uncompressed size (offset 24..28)
        cd.extend_from_slice(&0_u16.to_le_bytes()); // fname len
        cd.extend_from_slice(&0_u16.to_le_bytes()); // extra len
        cd.extend_from_slice(&0_u16.to_le_bytes()); // comment len
        cd.extend_from_slice(&[0u8; 12]); // disk/attr/local offset

        let mut eocd = Vec::new();
        eocd.extend_from_slice(&[0x50, 0x4b, 0x05, 0x06]);
        eocd.extend_from_slice(&[0u8; 8]); // disks + counts
        eocd.extend_from_slice(&(cd.len() as u32).to_le_bytes()); // cd size
        eocd.extend_from_slice(&0_u32.to_le_bytes()); // cd offset
        eocd.extend_from_slice(&0_u16.to_le_bytes()); // comment len

        let mut zip = cd;
        zip.extend_from_slice(&eocd);
        let mut cursor = std::io::Cursor::new(zip);
        assert!(check_xlsx_zip_limits(&mut cursor).is_err());
    }
}
