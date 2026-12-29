//! # 安全 Cookie、客户端信息与 CSRF 校验模块
//!
//! 生产环境严格仅接受 `__Host-` 前缀 Cookie（`Path=/`、无 `Domain`、强制 `Secure`），
//! 拒绝非前缀回退以彻底消除 Cookie Tossing 漏洞。

use axum::{
    Json,
    http::{HeaderMap, HeaderValue, StatusCode, header::SET_COOKIE},
    response::{IntoResponse, Response},
};
use loco_rs::{app::AppContext, environment::Environment};
use serde::Serialize;

use crate::{
    common::config::ProxySettings,
    dtos::auth::SignInResponse,
    errors::AppError,
    services::auth::oauth2::{is_trusted_origin, normalize_origin},
    setup::middleware::rate_limit,
};

pub const SESSION_COOKIE_MAX_AGE_SECS: i64 = 7 * 86400;
pub const CHALLENGE_COOKIE_MAX_AGE_SECS: i64 = 300;
const OAUTH_STATE_COOKIE_MAX_AGE_SECS: i64 = 900;
const MAX_USER_AGENT_LEN: usize = 512;

pub(crate) const SESSION_COOKIE_SUFFIX: &str = "better-auth.session_token";
pub(crate) const CHALLENGE_COOKIE_SUFFIX: &str = "better-auth.challenge";
pub(crate) const OAUTH_STATE_COOKIE_SUFFIX: &str = "better-auth.oauth_state";

#[must_use]
pub fn is_secure_cookie_env(ctx: &AppContext) -> bool {
    ctx.environment == Environment::Production
}

const fn cookie_security(is_production: bool) -> (&'static str, &'static str) {
    if is_production {
        ("__Host-", "; Secure")
    } else {
        ("", "")
    }
}

/// 严格按环境匹配 Cookie 名称，使用 `split_once('=')` 零分配比对（生产禁止无 `__Host-` 回退）
#[must_use]
pub(crate) fn extract_cookie_value(headers: &HeaderMap, is_production: bool, suffix: &str) -> Option<String> {
    let cookie_val = headers.get(axum::http::header::COOKIE)?.to_str().ok()?;
    let (prefix, _) = cookie_security(is_production);

    for pair in cookie_val.split(';') {
        let Some((name, val)) = pair.trim().split_once('=') else {
            continue;
        };
        let name = name.trim();
        let matches_name = if prefix.is_empty() {
            name == suffix
        } else {
            name.strip_prefix(prefix).is_some_and(|rest| rest == suffix)
        };
        if matches_name {
            let trimmed = val.trim();
            if !trimmed.is_empty() {
                return Some(trimmed.to_string());
            }
        }
    }
    None
}

/// 判断是否显式携带了 `Authorization: Bearer <token>` 请求头
#[must_use]
pub fn extract_bearer_token(headers: &HeaderMap) -> Option<String> {
    let auth_val = headers.get(axum::http::header::AUTHORIZATION)?.to_str().ok()?;
    let token = auth_val.strip_prefix("Bearer ")?.trim();
    (!token.is_empty()).then(|| token.to_string())
}

/// 优先提取 Bearer Token，回退提取环境对应 Cookie
#[must_use]
pub fn extract_token_from_headers(headers: &HeaderMap, is_production: bool) -> Option<String> {
    extract_bearer_token(headers).or_else(|| extract_cookie_value(headers, is_production, SESSION_COOKIE_SUFFIX))
}

/// 判断当前请求是否依赖 Session Cookie（用于条件性 CSRF 校验，避免误杀移动端/CLI）
#[must_use]
pub fn uses_session_cookie(headers: &HeaderMap, is_production: bool) -> bool {
    extract_bearer_token(headers).is_none()
        && extract_cookie_value(headers, is_production, SESSION_COOKIE_SUFFIX).is_some()
}

/// 判断当前请求是否依赖 Challenge Cookie
#[must_use]
pub fn uses_challenge_cookie(headers: &HeaderMap, is_production: bool) -> bool {
    headers.get("x-better-auth-challenge").is_none()
        && extract_cookie_value(headers, is_production, CHALLENGE_COOKIE_SUFFIX).is_some()
}

/// 提取客户端真实 IP（遵循 `remote_ip` 与 `settings.proxy`）与限长截断的 User-Agent
#[must_use]
pub fn extract_client_info(ctx: &AppContext, headers: &HeaderMap) -> (Option<String>, Option<String>) {
    let proxy_settings = ProxySettings::from_ctx(ctx);
    let ip = rate_limit::trust_proxy_headers(ctx)
        .then(|| rate_limit::parse_trusted_proxy_ip(headers, &proxy_settings))
        .flatten()
        .map(|addr| addr.to_string());
    let ua = headers
        .get(axum::http::header::USER_AGENT)
        .and_then(|v| v.to_str().ok())
        .map(|s| {
            let trimmed = s.trim();
            if trimmed.len() <= MAX_USER_AGENT_LEN {
                trimmed.to_string()
            } else {
                trimmed.chars().take(MAX_USER_AGENT_LEN).collect()
            }
        });
    (ip, ua)
}

fn build_cookie_header(is_production: bool, suffix: &str, value: &str, max_age_seconds: i64) -> Option<HeaderValue> {
    let (prefix, secure) = cookie_security(is_production);
    let cookie = format!("{prefix}{suffix}={value}; Path=/; HttpOnly; SameSite=Lax{secure}; Max-Age={max_age_seconds}");
    HeaderValue::try_from(cookie)
        .inspect_err(|err| tracing::warn!(error = %err, suffix = %suffix, "生成 Set-Cookie Header 失败"))
        .ok()
}

fn append_cookie(headers: &mut HeaderMap, cookie: Option<HeaderValue>) {
    if let Some(value) = cookie {
        headers.append(SET_COOKIE, value);
    }
}

#[must_use]
pub fn build_session_cookie(is_production: bool, token: &str, max_age_seconds: i64) -> Option<HeaderValue> {
    build_cookie_header(is_production, SESSION_COOKIE_SUFFIX, token, max_age_seconds)
}

#[must_use]
pub fn build_clear_cookie(is_production: bool, suffix: &str) -> Option<HeaderValue> {
    build_cookie_header(is_production, suffix, "", 0)
}

#[must_use]
pub fn build_challenge_cookie(is_production: bool, token: &str, max_age_seconds: i64) -> Option<HeaderValue> {
    build_cookie_header(is_production, CHALLENGE_COOKIE_SUFFIX, token, max_age_seconds)
}

#[must_use]
pub fn build_oauth_state_cookie(is_production: bool, state: &str) -> Option<HeaderValue> {
    build_cookie_header(
        is_production,
        OAUTH_STATE_COOKIE_SUFFIX,
        state,
        OAUTH_STATE_COOKIE_MAX_AGE_SECS,
    )
}

#[must_use]
pub fn extract_oauth_state_cookie(headers: &HeaderMap, is_production: bool) -> Option<String> {
    extract_cookie_value(headers, is_production, OAUTH_STATE_COOKIE_SUFFIX)
}

#[must_use]
pub fn extract_challenge_token_from_headers(headers: &HeaderMap, is_production: bool) -> Option<String> {
    if let Some(val) = headers.get("x-better-auth-challenge").and_then(|v| v.to_str().ok()) {
        let t = val.trim();
        if !t.is_empty() {
            return Some(t.to_string());
        }
    }
    extract_cookie_value(headers, is_production, CHALLENGE_COOKIE_SUFFIX)
}

#[must_use]
pub fn respond_with_oauth_state_cookie<T: Serialize>(ctx: &AppContext, state: &str, body: T) -> Response {
    let mut resp_headers = HeaderMap::new();
    append_cookie(
        &mut resp_headers,
        build_oauth_state_cookie(is_secure_cookie_env(ctx), state),
    );
    (StatusCode::OK, resp_headers, Json(body)).into_response()
}

#[must_use]
pub fn respond_with_session_cookie<T: Serialize>(
    ctx: &AppContext,
    status: StatusCode,
    token: &str,
    body: T,
) -> Response {
    let mut resp_headers = HeaderMap::new();
    append_cookie(
        &mut resp_headers,
        build_session_cookie(is_secure_cookie_env(ctx), token, SESSION_COOKIE_MAX_AGE_SECS),
    );
    (status, resp_headers, Json(body)).into_response()
}

#[must_use]
pub fn respond_with_session_and_clear<T: Serialize>(
    ctx: &AppContext,
    status: StatusCode,
    token: &str,
    clear_suffix: &str,
    body: T,
) -> Response {
    let is_prod = is_secure_cookie_env(ctx);
    let mut resp_headers = HeaderMap::new();
    append_cookie(
        &mut resp_headers,
        build_session_cookie(is_prod, token, SESSION_COOKIE_MAX_AGE_SECS),
    );
    append_cookie(&mut resp_headers, build_clear_cookie(is_prod, clear_suffix));
    (status, resp_headers, Json(body)).into_response()
}

#[must_use]
pub fn respond_clearing_session_cookie<T: Serialize>(ctx: &AppContext, status: StatusCode, body: T) -> Response {
    let mut resp_headers = HeaderMap::new();
    append_cookie(
        &mut resp_headers,
        build_clear_cookie(is_secure_cookie_env(ctx), SESSION_COOKIE_SUFFIX),
    );
    (status, resp_headers, Json(body)).into_response()
}

#[must_use]
pub fn respond_clearing_session_no_content(ctx: &AppContext) -> Response {
    let mut resp_headers = HeaderMap::new();
    append_cookie(
        &mut resp_headers,
        build_clear_cookie(is_secure_cookie_env(ctx), SESSION_COOKIE_SUFFIX),
    );
    (StatusCode::NO_CONTENT, resp_headers).into_response()
}

/// 统一格式化包含 Session / 2FA Challenge 的登录响应，并按需清除一次性辅助 Cookie
#[must_use]
pub fn format_sign_in_result(
    ctx: &AppContext,
    resp: (SignInResponse, Option<String>),
    clear_suffix: Option<&str>,
) -> Response {
    let (sign_in_resp, challenge) = resp;
    let is_prod = is_secure_cookie_env(ctx);
    let mut resp_headers = HeaderMap::new();

    if sign_in_resp.two_factor_redirect.is_some() {
        if let Some(ref ch) = challenge {
            append_cookie(
                &mut resp_headers,
                build_challenge_cookie(is_prod, ch, CHALLENGE_COOKIE_MAX_AGE_SECS),
            );
        }
    } else if let Some(ref token) = sign_in_resp.token
        && !token.is_empty()
    {
        append_cookie(
            &mut resp_headers,
            build_session_cookie(is_prod, token, SESSION_COOKIE_MAX_AGE_SECS),
        );
    }

    if let Some(suffix) = clear_suffix {
        append_cookie(&mut resp_headers, build_clear_cookie(is_prod, suffix));
    }

    (StatusCode::OK, resp_headers, Json(sign_in_resp)).into_response()
}

/// 校验 Cookie 认证变更请求的 `Origin`/`Referer` 与 `Sec-Fetch-Site`
pub fn verify_cookie_csrf(ctx: &AppContext, headers: &HeaderMap) -> Result<(), AppError> {
    if extract_bearer_token(headers).is_some() {
        return Ok(());
    }

    if let Some(sec_fetch_site) = headers.get("sec-fetch-site").and_then(|v| v.to_str().ok())
        && sec_fetch_site.trim().eq_ignore_ascii_case("cross-site")
    {
        return Err(AppError::forbidden("Cross-site cookie request blocked"));
    }

    let request_origin = headers
        .get(axum::http::header::ORIGIN)
        .and_then(|v| v.to_str().ok())
        .and_then(normalize_origin)
        .or_else(|| {
            headers
                .get(axum::http::header::REFERER)
                .and_then(|v| v.to_str().ok())
                .and_then(normalize_origin)
        });

    let Some(origin) = request_origin else {
        if ctx.environment == Environment::Production {
            return Err(AppError::forbidden(
                "Missing Origin header for cookie-authenticated request",
            ));
        }
        return Ok(());
    };

    if is_trusted_origin(ctx, &origin) {
        Ok(())
    } else {
        Err(AppError::forbidden("Untrusted Origin for cookie-authenticated request"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_cookie_security_uses_host_prefix_in_prod_and_rejects_downgrade() {
        let cookie_dev = build_session_cookie(false, "tok123", 3600).unwrap();
        let s_dev = cookie_dev.to_str().unwrap();
        assert!(s_dev.contains("better-auth.session_token=tok123"));
        assert!(!s_dev.contains("; Secure"));

        let cookie_prod = build_session_cookie(true, "tok123", 3600).unwrap();
        let s_prod = cookie_prod.to_str().unwrap();
        assert!(s_prod.contains("__Host-better-auth.session_token=tok123"));
        assert!(s_prod.contains("; Secure"));
        assert!(build_session_cookie(false, "bad\r\nvalue", 3600).is_none());

        // Cookie Tossing 防御：生产环境忽略排在前面的非 __Host- 同名 Cookie
        let mut headers = HeaderMap::new();
        headers.insert(
            axum::http::header::COOKIE,
            HeaderValue::from_static("better-auth.session_token=evil; __Host-better-auth.session_token=good"),
        );
        assert_eq!(
            extract_cookie_value(&headers, true, SESSION_COOKIE_SUFFIX).as_deref(),
            Some("good")
        );
    }

    #[test]
    fn test_conditional_csrf_cookie_detection() {
        let mut bearer_and_cookie = HeaderMap::new();
        bearer_and_cookie.insert(
            axum::http::header::AUTHORIZATION,
            HeaderValue::from_static("Bearer abc"),
        );
        bearer_and_cookie.insert(
            axum::http::header::COOKIE,
            HeaderValue::from_static("better-auth.session_token=xyz"),
        );
        assert!(!uses_session_cookie(&bearer_and_cookie, false));

        let mut cookie_only = HeaderMap::new();
        cookie_only.insert(
            axum::http::header::COOKIE,
            HeaderValue::from_static("better-auth.session_token=xyz"),
        );
        assert!(uses_session_cookie(&cookie_only, false));

        let mut ch_header = HeaderMap::new();
        ch_header.insert("x-better-auth-challenge", HeaderValue::from_static("ch_tok"));
        ch_header.insert(
            axum::http::header::COOKIE,
            HeaderValue::from_static("better-auth.challenge=other"),
        );
        assert!(!uses_challenge_cookie(&ch_header, false));

        let mut ch_cookie = HeaderMap::new();
        ch_cookie.insert(
            axum::http::header::COOKIE,
            HeaderValue::from_static("better-auth.challenge=ch_tok"),
        );
        assert!(uses_challenge_cookie(&ch_cookie, false));
    }
}
