//! # 实时通讯频道 (Channel) 领域模型
//!
//! 定义实时频道强类型枚举，统一管理频道的命名空间规约与解析。
//! 订阅鉴权由上层控制器/模型完成，避免 `common` 层反向依赖业务模型。

/// 实时通讯频道领域对象
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RealtimeChannel {
    /// 用户私人频道 (`user:{user_id}`)
    User(String),
    /// 组织专属频道 (`private:org_{org_id}`)
    Organization(String),
    /// 公共广播或系统通知频道 (`public:{name}`)
    Public(String),
}

impl RealtimeChannel {
    /// 解析原始频道字符串并拒绝空 ID 标识（如 `"user:"`、`"private:org_"`、`"public:"`）
    #[must_use]
    pub fn parse(raw: &str) -> Option<Self> {
        let raw = raw.trim();
        if let Some(uid) = raw.strip_prefix("user:").or_else(|| raw.strip_prefix("personal:")) {
            (!uid.is_empty()).then(|| Self::User(uid.to_string()))
        } else if let Some(org_id) = raw.strip_prefix("private:org_").or_else(|| raw.strip_prefix("org:")) {
            (!org_id.is_empty()).then(|| Self::Organization(org_id.to_string()))
        } else {
            raw.strip_prefix("public:")
                .or_else(|| raw.strip_prefix("broadcast:"))
                .or_else(|| raw.strip_prefix("notification:"))
                .filter(|name| !name.is_empty())
                .map(|name| Self::Public(name.to_string()))
        }
    }
}
