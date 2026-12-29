//! # OAuth2 / OIDC 外部认证编排模块
//!
//! 安全加固：
//! - PKCE (`S256`) + OIDC `nonce` 校验 + One-Tap `jti` 缓存防重放；
//! - `ProviderConfig.client_secret` 使用 `SecretString`；
//! - `resolve_oauth_user` 先校验用户状态再绑定、`email_verified=true` 落库、`create_user` 映射 409、
//!   关联未验证邮箱的既有账号时自动吊销既有会话（防 pre-account takeover）；
//! - 未知 `kid` 时失效 JWKS 缓存并重拉一次；
//! - `constant_time_eq` 校验 OAuth `state`；
//! - `default_callback` 复用 `ctx.config.server.full_url()`；
//! - 登录收尾统一走 `session::Entity::issue_sign_in_outcome`（强制 2FA）。

use std::time::Duration;

use base64::prelude::*;
use jsonwebtoken::{Algorithm, DecodingKey, Validation, decode, decode_header, jwk::JwkSet};
use loco_rs::{environment::Environment, prelude::*};
use secrecy::{ExposeSecret, SecretString};
use serde::Deserialize;
use sha2::{Digest, Sha256};

use crate::{
    common::config::{build_http_client, constant_time_eq, split_csv_entries},
    dtos::auth::{
        OAuth2CallbackRequest, OAuth2UrlResource, OneTapCallbackRequest, SignInOAuth2Request, SignInResponse,
    },
    errors::{AppError, AppResult},
    models::{account, session, user, verification},
};

const GOOGLE_ISSUER: &str = "https://accounts.google.com";
const GOOGLE_AUTHORIZE_URL: &str = "https://accounts.google.com/o/oauth2/v2/auth";
const GOOGLE_TOKEN_URL: &str = "https://oauth2.googleapis.com/token";
const GOOGLE_JWKS_URL: &str = "https://www.googleapis.com/oauth2/v3/certs";
const OAUTH_SCOPE: &str = "openid email profile";
const HTTP_TIMEOUT_SECS: u64 = 10;
const JWKS_CACHE_TTL_SECS: u64 = 3600;
const ONE_TAP_REPLAY_TTL_SECS: u64 = 3600;

struct Endpoints {
    authorize_url: String,
    token_url: String,
    jwks_url: String,
    issuer: String,
}

fn deserialize_secret<'de, D>(deserializer: D) -> std::result::Result<SecretString, D::Error>
where
    D: serde::Deserializer<'de>,
{
    String::deserialize(deserializer).map(SecretString::from)
}

#[derive(Deserialize)]
struct ProviderConfig {
    client_id: String,
    #[serde(default = "empty_secret", deserialize_with = "deserialize_secret")]
    client_secret: SecretString,
    authorize_url: Option<String>,
    token_url: Option<String>,
    jwks_url: Option<String>,
    issuer: Option<String>,
}

fn empty_secret() -> SecretString {
    SecretString::from(String::new())
}

impl std::fmt::Debug for ProviderConfig {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ProviderConfig")
            .field("client_id", &self.client_id)
            .field("client_secret", &"[REDACTED]")
            .finish()
    }
}

#[derive(Deserialize)]
struct TokenResponse {
    id_token: Option<String>,
    access_token: Option<String>,
}

#[derive(Deserialize)]
struct IdClaims {
    email: Option<String>,
    email_verified: Option<bool>,
    sub: String,
    name: Option<String>,
    nonce: Option<String>,
    jti: Option<String>,
}

#[derive(serde::Serialize, serde::Deserialize)]
struct StatePayload {
    provider_id: String,
    redirect_uri: String,
    code_verifier: String,
    nonce: String,
}

/// 生成 PKCE `S256` 挑战值
fn pkce_challenge_s256(verifier: &str) -> String {
    BASE64_URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()))
}

async fn shared_http_client() -> AppResult<&'static reqwest::Client> {
    static HTTP_CLIENT: tokio::sync::OnceCell<reqwest::Client> = tokio::sync::OnceCell::const_new();
    HTTP_CLIENT
        .get_or_try_init(|| async { build_http_client(Duration::from_secs(HTTP_TIMEOUT_SECS)) })
        .await
        .map_err(AppError::internal)
}

/// 从 URL 字符串提取 `scheme://authority` 规范源
pub(crate) fn normalize_origin(raw: &str) -> Option<String> {
    let url = url::Url::parse(raw.trim()).ok()?;
    let host = url.host_str()?.to_ascii_lowercase();
    let scheme = url.scheme().to_ascii_lowercase();
    Some(match url.port() {
        Some(port) => format!("{scheme}://{host}:{port}"),
        None => format!("{scheme}://{host}"),
    })
}

/// 判断给定规范源是否在当前服务自身源或非通配符 CORS 允许列表中（自动按逗号拆分）
pub(crate) fn is_trusted_origin(ctx: &AppContext, candidate_origin: &str) -> bool {
    let mut allowed: Vec<String> = Vec::new();
    if let Some(self_origin) = normalize_origin(&ctx.config.server.full_url()) {
        allowed.push(self_origin);
    }
    if let Some(cors) = &ctx.config.server.middlewares.cors {
        for raw in split_csv_entries(cors.allow_origins.iter().map(String::as_str)) {
            if raw != "*"
                && let Some(norm) = normalize_origin(&raw)
            {
                allowed.push(norm);
            }
        }
    }
    allowed.iter().any(|entry| entry == candidate_origin)
}

fn provider_config(ctx: &AppContext, provider_id: &str, require_secret: bool) -> AppResult<ProviderConfig> {
    let raw = ctx
        .config
        .settings
        .as_ref()
        .and_then(|s| s.get("oauth2"))
        .and_then(|o| o.get(provider_id))
        .ok_or_else(|| AppError::bad_request(format!("OAuth provider `{provider_id}` is not configured")))?;

    let cfg: ProviderConfig = serde_json::from_value(raw.clone())
        .map_err(|e| AppError::bad_request(format!("Invalid OAuth provider `{provider_id}` config: {e}")))?;

    if cfg.client_id.trim().is_empty() || (require_secret && cfg.client_secret.expose_secret().trim().is_empty()) {
        return Err(AppError::bad_request(format!(
            "OAuth provider `{provider_id}` credentials are incomplete"
        )));
    }
    Ok(cfg)
}

fn endpoints(provider: &ProviderConfig) -> Endpoints {
    Endpoints {
        authorize_url: provider
            .authorize_url
            .clone()
            .unwrap_or_else(|| GOOGLE_AUTHORIZE_URL.to_string()),
        token_url: provider
            .token_url
            .clone()
            .unwrap_or_else(|| GOOGLE_TOKEN_URL.to_string()),
        jwks_url: provider.jwks_url.clone().unwrap_or_else(|| GOOGLE_JWKS_URL.to_string()),
        issuer: provider.issuer.clone().unwrap_or_else(|| GOOGLE_ISSUER.to_string()),
    }
}

async fn fetch_jwks(ctx: &AppContext, jwks_url: &str, force_refresh: bool) -> AppResult<JwkSet> {
    let cache_key = format!("oauth2:jwks:{jwks_url}");
    if force_refresh {
        let _ = ctx.cache.remove(&cache_key).await;
    }

    let url = jwks_url.to_string();
    ctx.cache
        .get_or_insert_with_expiry(&cache_key, Duration::from_secs(JWKS_CACHE_TTL_SECS), async move {
            let client = shared_http_client()
                .await
                .map_err(|e| loco_rs::Error::string(&e.to_string()))?;
            let jwks: JwkSet = client
                .get(&url)
                .send()
                .await
                .map_err(|e| loco_rs::Error::string(&format!("Failed to fetch JWKS: {e}")))?
                .error_for_status()
                .map_err(|e| loco_rs::Error::string(&format!("Failed to fetch JWKS: {e}")))?
                .json()
                .await
                .map_err(|e| loco_rs::Error::string(&format!("Failed to parse JWKS: {e}")))?;
            Ok(jwks)
        })
        .await
        .map_err(|e| AppError::internal(format!("Failed to fetch JWKS: {e}")))
}

/// 验证 OIDC `id_token`（未知 `kid` 时强制刷新 JWKS 一次以适配密钥轮换）
async fn verify_id_token(
    ctx: &AppContext,
    token: &str,
    endpoints: &Endpoints,
    client_id: &str,
    expected_nonce: Option<&str>,
) -> AppResult<IdClaims> {
    let header = decode_header(token).map_err(|e| AppError::unauthorized(format!("Malformed id_token: {e}")))?;
    if !matches!(
        header.alg,
        Algorithm::RS256 | Algorithm::RS384 | Algorithm::RS512 | Algorithm::ES256 | Algorithm::ES384 | Algorithm::EdDSA
    ) {
        return Err(AppError::unauthorized("Unsupported id_token signing algorithm"));
    }

    let kid = header
        .kid
        .as_deref()
        .ok_or_else(|| AppError::unauthorized("id_token missing kid"))?;

    let mut jwks = fetch_jwks(ctx, &endpoints.jwks_url, false).await?;
    let jwk = match jwks.find(kid) {
        Some(k) => k,
        None => {
            jwks = fetch_jwks(ctx, &endpoints.jwks_url, true).await?;
            jwks.find(kid)
                .ok_or_else(|| AppError::unauthorized("Unknown signing key"))?
        }
    };
    let key = DecodingKey::from_jwk(jwk).map_err(|e| AppError::internal(format!("Invalid JWK: {e}")))?;

    let mut validation = Validation::new(header.alg);
    validation.set_audience(&[client_id]);
    validation.set_issuer(&[&endpoints.issuer]);

    let claims = decode::<IdClaims>(token, &key, &validation)
        .map(|d| d.claims)
        .map_err(|e| {
            tracing::warn!(error = %e, "id_token verification failed");
            AppError::unauthorized("id_token verification failed")
        })?;

    if let Some(expected) = expected_nonce {
        let actual = claims
            .nonce
            .as_deref()
            .ok_or_else(|| AppError::unauthorized("id_token missing nonce claim"))?;
        if !constant_time_eq(actual, expected) {
            return Err(AppError::unauthorized("id_token nonce mismatch"));
        }
    }

    Ok(claims)
}

async fn exchange_code(
    token_url: &str,
    code: &str,
    code_verifier: &str,
    provider: &ProviderConfig,
    redirect_uri: &str,
) -> AppResult<TokenResponse> {
    let client = shared_http_client().await?;
    let resp = client
        .post(token_url)
        .form(&[
            ("code", code),
            ("code_verifier", code_verifier),
            ("client_id", provider.client_id.as_str()),
            ("client_secret", provider.client_secret.expose_secret()),
            ("redirect_uri", redirect_uri),
            ("grant_type", "authorization_code"),
        ])
        .send()
        .await
        .map_err(|e| AppError::internal(format!("Token endpoint unreachable: {e}")))?;

    if !resp.status().is_success() {
        tracing::warn!(status = %resp.status(), "OAuth token exchange rejected");
        return Err(AppError::unauthorized("OAuth authorization failed"));
    }
    resp.json()
        .await
        .map_err(|e| AppError::internal(format!("Invalid token endpoint response: {e}")))
}

fn validate_callback_url(ctx: &AppContext, raw: &str) -> AppResult<String> {
    let parsed = url::Url::parse(raw).map_err(|_| AppError::bad_request("Invalid callback_url"))?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return Err(AppError::bad_request("callback_url must use http or https scheme"));
    }
    let Some(origin) = normalize_origin(parsed.as_str()) else {
        return Err(AppError::bad_request("Invalid callback_url origin"));
    };
    if !is_trusted_origin(ctx, &origin) {
        return Err(AppError::bad_request("callback_url origin is not in allowed origins"));
    }
    Ok(parsed.to_string())
}

/// 在单一事务内校验用户状态并安全关联/创建 OAuth 账号（防封禁用户脏绑定与 pre-account takeover）
async fn resolve_oauth_user(
    db: &DatabaseConnection,
    provider_id: &str,
    claims: &IdClaims,
    access_token: Option<&str>,
    id_token: Option<&str>,
    default_name: &str,
) -> AppResult<user::Model> {
    if claims.email_verified != Some(true) {
        return Err(AppError::unauthorized("OAuth provider email is not verified"));
    }
    let email = claims
        .email
        .as_deref()
        .ok_or_else(|| AppError::unauthorized("id_token missing email claim"))?
        .to_string();

    if let Some(account) = account::Entity::find_by_provider_and_account(db, provider_id, &claims.sub).await? {
        let user = user::Entity::find_by_id_with_deleted(db, account.user_id)
            .await?
            .ok_or_else(|| AppError::internal("OAuth account has no linked user"))?;
        if user.is_deleted() {
            return Err(AppError::forbidden("Account has been deleted"));
        }
        if user.is_banned() {
            return Err(AppError::account_banned("Account is banned"));
        }
        return Ok(user);
    }

    let sub = claims.sub.clone();
    let name = claims.name.clone().unwrap_or_else(|| default_name.to_string());
    let provider = provider_id.to_string();
    let access_tok = access_token.map(ToString::to_string);
    let id_tok = id_token.map(ToString::to_string);

    db.transaction_async(async move |txn| {
        let user = match user::Entity::find_by_email(txn, &email).await? {
            Some(existing) => {
                if existing.is_deleted() {
                    return Err(AppError::forbidden("Account has been deleted"));
                }
                if existing.is_banned() {
                    return Err(AppError::account_banned("Account is banned"));
                }
                // 防 pre-account takeover：若原账号未验证邮箱即绑定已验证 OAuth，撤销旧会话并标记已验证
                if !existing.email_verified {
                    session::Entity::revoke_all_sessions(txn, existing.id).await?;
                    existing.set_email_verified(txn, true).await?
                } else {
                    existing
                }
            }
            None => {
                let created = user::Entity::create_user(txn, &email, &name, None, None)
                    .await
                    .map_err(|e| {
                        if AppError::is_model_unique_violation(&e) {
                            AppError::conflict("OAuth account or email is already linked")
                        } else {
                            AppError::from(e)
                        }
                    })?;
                created.set_email_verified(txn, true).await?
            }
        };

        account::Entity::create_oauth_account(txn, user.id, &provider, &sub, access_tok.as_deref(), id_tok.as_deref())
            .await
            .map_err(|e| {
                if AppError::is_model_unique_violation(&e) {
                    AppError::conflict("OAuth account or email is already linked")
                } else {
                    AppError::from(e)
                }
            })?;
        Ok::<_, AppError>(user)
    })
    .await
    .map_err(AppError::from)
}

/// 生成 OAuth2 授权跳转 URL（含 PKCE `S256`、`state`、`nonce`）
pub async fn sign_in_oauth2(ctx: &AppContext, params: &SignInOAuth2Request) -> AppResult<(OAuth2UrlResource, String)> {
    let provider = provider_config(ctx, &params.provider_id, true)?;
    let endpoints = endpoints(&provider);

    let state = session::Entity::generate_token();
    let code_verifier = session::Entity::generate_token();
    let code_challenge = pkce_challenge_s256(&code_verifier);
    let nonce = session::Entity::generate_token();

    let default_callback = format!(
        "{}{}/oauth2/callback",
        ctx.config.server.full_url().trim_end_matches('/'),
        crate::common::consts::api::AUTH_PREFIX,
    );
    let callback = match params.callback_url.as_deref() {
        Some(raw) => validate_callback_url(ctx, raw)?,
        None => default_callback,
    };
    let payload = serde_json::to_string(&StatePayload {
        provider_id: params.provider_id.clone(),
        redirect_uri: callback.clone(),
        code_verifier,
        nonce: nonce.clone(),
    })
    .map_err(|e| AppError::internal(format!("Serialize oauth state failed: {e}")))?;
    verification::Entity::create_record(&ctx.db, &format!("oauth2:state:{state}"), &payload, 900).await?;

    let url = url::Url::parse_with_params(
        &endpoints.authorize_url,
        &[
            ("response_type", "code"),
            ("client_id", provider.client_id.as_str()),
            ("state", state.as_str()),
            ("nonce", nonce.as_str()),
            ("code_challenge", code_challenge.as_str()),
            ("code_challenge_method", "S256"),
            ("redirect_uri", callback.as_str()),
            ("scope", OAUTH_SCOPE),
        ],
    )
    .map_err(|e| AppError::internal(format!("Failed to build authorize URL: {e}")))?
    .to_string();

    Ok((
        OAuth2UrlResource {
            url,
            redirect: params.redirect.unwrap_or(true),
        },
        state,
    ))
}

/// 处理 OAuth2 回调（常量时间 `state` 校验、PKCE、`nonce`、统一 2FA 闸门）
pub async fn oauth2_callback(
    ctx: &AppContext,
    params: &OAuth2CallbackRequest,
    expected_state_cookie: Option<&str>,
    ip: Option<String>,
    user_agent: Option<String>,
) -> AppResult<(SignInResponse, Option<String>)> {
    if let Some(ref err) = params.error {
        return Err(AppError::unauthorized(format!("OAuth error: {err}")));
    }
    let state = params
        .state
        .as_deref()
        .ok_or_else(|| AppError::bad_request("Missing state"))?;
    if let Some(cookie_state) = expected_state_cookie {
        if !constant_time_eq(cookie_state, state) {
            return Err(AppError::bad_request("OAuth state mismatch"));
        }
    } else if ctx.environment == Environment::Production {
        return Err(AppError::bad_request("Missing OAuth state cookie"));
    }

    let code = params
        .code
        .as_deref()
        .ok_or_else(|| AppError::bad_request("Missing code"))?;

    let ver = verification::Entity::find_valid_by_identifier(&ctx.db, &format!("oauth2:state:{state}"))
        .await?
        .ok_or_else(|| AppError::bad_request("Invalid or expired OAuth state"))?;
    let payload: StatePayload =
        serde_json::from_str(&ver.value).map_err(|e| AppError::internal(format!("Corrupted oauth state: {e}")))?;
    if !ver.consume(&ctx.db).await? {
        return Err(AppError::bad_request("Invalid or expired OAuth state"));
    }

    let provider = provider_config(ctx, &payload.provider_id, true)?;
    let endpoints = endpoints(&provider);
    let tokens = exchange_code(
        &endpoints.token_url,
        code,
        &payload.code_verifier,
        &provider,
        &payload.redirect_uri,
    )
    .await?;
    let id_token = tokens
        .id_token
        .as_deref()
        .ok_or_else(|| AppError::unauthorized("Provider did not return id_token"))?;
    let claims = verify_id_token(ctx, id_token, &endpoints, &provider.client_id, Some(&payload.nonce)).await?;

    let user = resolve_oauth_user(
        &ctx.db,
        &payload.provider_id,
        &claims,
        tokens.access_token.as_deref(),
        Some(id_token),
        "OAuth User",
    )
    .await?;

    session::Entity::issue_sign_in_outcome(&ctx.db, user, &payload.provider_id, ip, user_agent).await
}

/// Google One Tap 回调（校验 `jti` / token 哈希防重放 + 统一 2FA 闸门）
pub async fn one_tap_callback(
    ctx: &AppContext,
    params: &OneTapCallbackRequest,
    ip: Option<String>,
    user_agent: Option<String>,
) -> AppResult<(SignInResponse, Option<String>)> {
    let provider = provider_config(ctx, "google", false)?;
    if let Some(req_client_id) = params.client_id.as_deref()
        && req_client_id != provider.client_id
    {
        return Err(AppError::unauthorized("OAuth client_id mismatch"));
    }
    let endpoints = endpoints(&provider);
    let claims = verify_id_token(ctx, &params.credential, &endpoints, &provider.client_id, None).await?;

    let replay_id = claims
        .jti
        .as_deref()
        .map_or_else(|| crate::common::config::sha256_hex(&params.credential), str::to_string);
    let replay_key = format!("oauth2:onetap:used:{replay_id}");
    if ctx.cache.get::<bool>(&replay_key).await.ok().flatten() == Some(true) {
        return Err(AppError::unauthorized("One-Tap credential already used"));
    }
    let _ = ctx
        .cache
        .insert_with_expiry(&replay_key, &true, Duration::from_secs(ONE_TAP_REPLAY_TTL_SECS))
        .await;

    let user = resolve_oauth_user(
        &ctx.db,
        "google",
        &claims,
        None,
        Some(&params.credential),
        "OneTap User",
    )
    .await?;

    session::Entity::issue_sign_in_outcome(&ctx.db, user, "google", ip, user_agent).await
}
