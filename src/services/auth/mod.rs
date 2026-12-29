//! 认证域外部 IO 编排模块（仅保留跨外部系统调用；单模型/多表领域逻辑已下沉 `src/models/`）

pub mod jwt;
pub mod oauth2;
pub mod otp;
