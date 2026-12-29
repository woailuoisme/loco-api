use async_trait::async_trait;
use loco_rs::{
    Error, Result,
    app::{AppContext, Initializer},
    environment::Environment,
};

use crate::common::{config::split_csv_entries, realtime::CentrifugoConfig};

pub struct ConfigValidatorInitializer;

/// 提取 URI 的协议前缀，绝不将包含密码的完整 URI 输出至错误日志
fn redact_uri_scheme(uri: &str) -> &str {
    uri.split("://").next().unwrap_or("<missing-scheme>")
}

#[async_trait]
impl Initializer for ConfigValidatorInitializer {
    fn name(&self) -> String {
        "config-validator".to_string()
    }

    async fn before_run(&self, ctx: &AppContext) -> Result<()> {
        if ctx.environment == Environment::Test {
            return Ok(());
        }

        // 1. Validate JWT secret: exists, non-empty, and length >= 32 bytes
        let jwt_config = ctx
            .config
            .get_jwt_config()
            .map_err(|e| Error::string(&format!("Config validation failed: unable to get JWT config: {e}")))?;

        let secret = jwt_config.secret.trim();
        if secret.is_empty() {
            return Err(Error::string(
                "Config validation failed: auth.jwt.secret (JWT_SECRET) must not be empty",
            ));
        }
        if secret.len() < 32 {
            return Err(Error::string(&format!(
                "Config validation failed: auth.jwt.secret (JWT_SECRET) must be at least 32 chars (current length: {}). Run `cargo loco task jwt:secret` or set a strong JWT_SECRET environment variable.",
                secret.len()
            )));
        }

        // 2. Validate PostgreSQL database URI (主 crate 与迁移仅启用 Postgres，报错绝不打印完整 URI 凭据)
        let db_uri = ctx.config.database.uri.trim();
        if db_uri.is_empty() {
            return Err(Error::string(
                "Config validation failed: database.uri (DB_URL) must not be empty",
            ));
        }

        if !(db_uri.starts_with("postgres://") || db_uri.starts_with("postgresql://")) {
            let scheme = redact_uri_scheme(db_uri);
            return Err(Error::string(&format!(
                "Config validation failed: invalid database.uri scheme ('{scheme}'), only postgres:// or postgresql:// is supported"
            )));
        }

        // 3. 生产环境安全基线校验
        if ctx.environment == Environment::Production {
            if let Some(cors) = &ctx.config.server.middlewares.cors
                && cors.enable
            {
                let origins = split_csv_entries(cors.allow_origins.iter().map(String::as_str));
                if origins.is_empty() || origins.iter().any(|o| o == "*") {
                    return Err(Error::string(
                        "Config validation failed: CORS_ALLOWED_ORIGINS must specify explicit non-wildcard origins when CORS is enabled in production",
                    ));
                }
            }

            if let Some(cfg) = CentrifugoConfig::try_from_ctx(ctx).map_err(|e| Error::string(&e))?
                && !cfg.ws_url.trim().is_empty()
                && !cfg.is_configured()
            {
                return Err(Error::string(
                    "Config validation failed: CENTRIFUGO_API_KEY and CENTRIFUGO_TOKEN_HMAC_SECRET must not be empty when Centrifugo is enabled in production",
                ));
            }
        }

        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_initializer_name() {
        let init = ConfigValidatorInitializer;
        assert_eq!(init.name(), "config-validator");
    }

    #[test]
    fn test_redact_uri_scheme_never_leaks_credentials() {
        let redacted = redact_uri_scheme("mysql://root:super_secret@127.0.0.1/db");
        assert_eq!(redacted, "mysql");
        assert!(!redacted.contains("super_secret"));
    }
}
