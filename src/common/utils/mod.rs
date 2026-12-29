//! # 常用业务工具模块 (Utils Module)
//!
//! 提供安全随机数/验证码生成 (`CodeUtil`) 与上传文件校验/清洗工具 (`UploadUtil`)。
//!
//! > **说明**：密码哈希统一采用 Loco 原生 `loco_rs::prelude::hash` (`hash::hash_password` / `hash::verify_password`)。

pub mod code;
pub mod upload;

pub use code::CodeUtil;
pub use upload::{NamingStrategy, UploadConfig, UploadUtil};
