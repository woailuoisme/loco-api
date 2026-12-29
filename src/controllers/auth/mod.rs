//! # Better-Auth 兼容认证控制器 (Authentication Controller)
//!
//! 挂载于 `/v1/auth/*`（域名含 `api` 时直接以 `/v1` 为版本前缀），路径与 HTTP 契约对齐 Better Auth 标准：
//! - 注册与邮箱登录 (`/v1/auth/sign-up/email`, `/v1/auth/sign-in/email`)
//! - 会话管理 (`/v1/auth/get-session`, `/v1/auth/sign-out`, `/v1/auth/list-sessions`, `/v1/auth/revoke-session`, `/v1/auth/revoke-other-sessions`, `/v1/auth/multi-session/set-active`)
//! - Email OTP / 2FA / OAuth2 / JWT / Organization / Admin 插件端点

use loco_rs::prelude::*;

use crate::common::consts::api::AUTH_PREFIX;

pub mod cookie;
#[doc(inline)]
pub use crate::controllers::extractors::{AdminUser, AuthSession, extract_optional_auth};
#[doc(inline)]
pub use cookie::*;

mod session;
#[doc(inline)]
pub use session::*;
mod otp;
#[doc(inline)]
pub use otp::*;
mod two_factor;
#[doc(inline)]
pub use two_factor::*;
mod oauth2;
#[doc(inline)]
pub use oauth2::*;
mod jwt;
#[doc(inline)]
pub use jwt::*;
mod organization;
#[doc(inline)]
pub use organization::*;
mod member;
#[doc(inline)]
pub use member::*;
mod admin;
#[doc(inline)]
pub use admin::*;

// ─────────────────────────────────────────────────────────────────────────────
// 路由注册 (Routes)
// ─────────────────────────────────────────────────────────────────────────────

pub fn routes(trust_proxy: bool) -> Routes {
    Routes::new()
        .prefix(AUTH_PREFIX)
        // ── 账户与会话 (Core & Multi-Session) ────────────────────────────────
        .add("/sign-up/email", post(sign_up_email))
        .add("/sign-in/email", post(sign_in_email))
        .add("/get-session", get(get_session))
        .add("/sign-out", post(sign_out))
        .add("/list-sessions", get(list_sessions))
        .add("/revoke-session", post(revoke_session))
        .add("/revoke-other-sessions", post(revoke_other_sessions))
        .add("/multi-session/set-active", post(set_active_session))
        // ── JWT & JWKS ───────────────────────────────────────────────────────
        .add("/token", get(get_jwt_token))
        .add("/jwks", get(get_jwks))
        // ── 邮箱验证码 (Email OTP) ───────────────────────────────────────────
        .add("/email-otp/send-verification-otp", post(send_verification_otp))
        .add("/email-otp/check-verification-otp", post(check_verification_otp))
        .add("/sign-in/email-otp", post(sign_in_email_otp))
        .add("/email-otp/verify-email", post(verify_email))
        .add("/email-otp/reset-password", post(reset_password))
        // ── 二次验证 (2FA) ───────────────────────────────────────────────────
        .add("/two-factor/enable", post(two_factor_enable))
        .add("/two-factor/verify-totp", post(two_factor_verify_totp))
        .add("/two-factor/verify-backup-code", post(two_factor_verify_backup_code))
        .add("/two-factor/disable", post(two_factor_disable))
        .add(
            "/two-factor/generate-backup-codes",
            post(two_factor_generate_backup_codes),
        )
        // ── OAuth2 与 One Tap ────────────────────────────────────────────────
        .add("/sign-in/oauth2", post(sign_in_oauth2))
        .add("/oauth2/callback", get(oauth2_callback))
        .add("/one-tap/callback", post(one_tap_callback))
        // ── Organization / Member / Invitation ───────────────────────────────
        .add("/organization/create", post(create_organization))
        .add("/organization/update", post(update_organization))
        .add("/organization/delete", post(delete_organization))
        .add("/organization/get-full-organization", get(get_full_organization))
        .add("/organization/list", get(list_organizations))
        .add("/organization/set-active", post(set_active_organization))
        .add("/organization/get-active-member", get(get_active_member))
        .add("/organization/invite-member", post(invite_member))
        .add("/organization/accept-invitation", post(accept_invitation))
        .add("/organization/reject-invitation", post(reject_invitation))
        .add("/organization/cancel-invitation", post(cancel_invitation))
        .add("/organization/remove-member", post(remove_member))
        .add("/organization/update-member-role", post(update_member_role))
        .add("/organization/leave", post(leave_organization))
        // ── Admin 插件治理 ───────────────────────────────────────────────────
        .add("/admin/set-role", post(admin_set_role))
        .add("/admin/ban-user", post(admin_ban_user))
        .add("/admin/unban-user", post(admin_unban_user))
        .add("/admin/impersonate-user", post(admin_impersonate_user))
        .add("/admin/stop-impersonating", post(admin_stop_impersonating))
        .add("/admin/list-users", get(admin_list_users))
        .add("/admin/remove-user", post(admin_remove_user))
        .layer(crate::setup::middleware::rate_limit::auth_rate_limit_layer(trust_proxy))
}
