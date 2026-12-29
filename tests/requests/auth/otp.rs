use axum::http::StatusCode;
use loco_rs::testing::prelude::*;
use locos::{
    app::App,
    dtos::auth::*,
    models::{two_factor, verification},
};
use sea_orm::{ColumnTrait, EntityTrait, QueryFilter};
use serial_test::serial;
use uuid::Uuid;

/// 从 stub mailer 最新投递内容中提取 6 位数字 OTP 验证码
fn extract_latest_otp(ctx: &loco_rs::app::AppContext) -> String {
    let deliveries = ctx.mailer.as_ref().expect("stub mailer enabled").deliveries();
    let msg = deliveries.messages.last().expect("expected OTP email delivery");
    msg.split(|c: char| !c.is_ascii_digit())
        .find(|s| s.len() == 6)
        .expect("6-digit OTP code should exist in email body")
        .to_string()
}

#[tokio::test]
#[serial]
async fn test_email_otp_lifecycle_send_check_signin_verify_reset() {
    request::<App, _, _>(|request, ctx| async move {
        let email = format!("emailotp_{}@example.com", Uuid::new_v4().simple());

        // 1. 发送登录验证码（异步 Worker 在 ForegroundBlocking 下同步执行）
        let send_res = request
            .post("/v1/auth/email-otp/send-verification-otp")
            .json(&serde_json::json!({
                "email": email,
                "type": "sign-in"
            }))
            .await;
        assert_eq!(send_res.status_code(), StatusCode::OK);
        let status_res: StatusResource = serde_json::from_str(&send_res.text()).unwrap();
        assert!(status_res.status);

        // 2. 验证 DB 仅存储 SHA-256 哈希，且明文 OTP 通过邮件投递
        let identifier = format!("email-otp:sign-in:{email}");
        let record = verification::Entity::find()
            .filter(verification::Column::Identifier.eq(&identifier))
            .one(&ctx.db)
            .await
            .unwrap()
            .expect("OTP record must exist in DB");
        let otp = extract_latest_otp(&ctx);
        assert_eq!(otp.len(), 6);
        assert_ne!(record.value, otp);
        assert_eq!(record.value, verification::Entity::hash_value(&otp));

        // 3. check-verification-otp (预检不消耗)
        let check_bad = request
            .post("/v1/auth/email-otp/check-verification-otp")
            .json(&serde_json::json!({
                "email": email,
                "type": "sign-in",
                "otp": "000000"
            }))
            .await;
        assert_eq!(check_bad.status_code(), StatusCode::BAD_REQUEST);

        let check_good = request
            .post("/v1/auth/email-otp/check-verification-otp")
            .json(&serde_json::json!({
                "email": email,
                "type": "sign-in",
                "otp": otp
            }))
            .await;
        assert_eq!(check_good.status_code(), StatusCode::OK);

        // 4. sign-in/email-otp (首次使用自动注册并签发会话)
        let signin_res = request
            .post("/v1/auth/sign-in/email-otp")
            .json(&serde_json::json!({
                "email": email,
                "otp": otp,
                "name": "OTP User"
            }))
            .await;
        assert_eq!(signin_res.status_code(), StatusCode::OK);
        let auth: SignInResponse = serde_json::from_str(&signin_res.text()).unwrap();
        let user = auth.user.expect("user should be present");
        let token = auth.token.expect("token should be present");
        assert_eq!(user.email, email);
        assert!(!token.is_empty());
        assert!(user.email_verified);

        // 5. 验证邮箱 OTP (email-verification)
        let send_verify = request
            .post("/v1/auth/email-otp/send-verification-otp")
            .json(&serde_json::json!({
                "email": email,
                "type": "email-verification"
            }))
            .await;
        assert_eq!(send_verify.status_code(), StatusCode::OK);
        let verify_otp = extract_latest_otp(&ctx);

        let verify_res = request
            .post("/v1/auth/email-otp/verify-email")
            .json(&serde_json::json!({
                "email": email,
                "otp": verify_otp
            }))
            .await;
        assert_eq!(verify_res.status_code(), StatusCode::OK);
        let verified: VerifyEmailOtpResource = serde_json::from_str(&verify_res.text()).unwrap();
        assert!(verified.status);
        assert!(verified.user.email_verified);

        // 6. 重置密码 OTP (forget-password)
        let send_fp = request
            .post("/v1/auth/email-otp/send-verification-otp")
            .json(&serde_json::json!({
                "email": email,
                "type": "forget-password"
            }))
            .await;
        assert_eq!(send_fp.status_code(), StatusCode::OK);
        let fp_otp = extract_latest_otp(&ctx);

        let new_password = "new_strong_password_456";
        let reset_res = request
            .post("/v1/auth/email-otp/reset-password")
            .json(&serde_json::json!({
                "email": email,
                "otp": fp_otp,
                "password": new_password
            }))
            .await;
        assert_eq!(reset_res.status_code(), StatusCode::OK);

        // 使用新密码登录检验
        let login_res = request
            .post("/v1/auth/sign-in/email")
            .json(&serde_json::json!({
                "email": email,
                "password": new_password
            }))
            .await;
        assert_eq!(login_res.status_code(), StatusCode::OK);
    })
    .await;
}

/// 回归测试：已启用 2FA 的账号通过 Email OTP 登录也必须被 2FA Challenge 拦截
#[tokio::test]
#[serial]
async fn test_email_otp_signin_enforces_two_factor_challenge() {
    request::<App, _, _>(|request, ctx| async move {
        let email = format!("otp2fa_{}@example.com", Uuid::new_v4().simple());
        let password = "otp_2fa_password_123";

        let reg = request
            .post("/v1/auth/sign-up/email")
            .json(&serde_json::json!({
                "email": email,
                "password": password,
                "name": "OTP 2FA User"
            }))
            .await;
        assert_eq!(reg.status_code(), StatusCode::CREATED);
        let auth: AuthResource = serde_json::from_str(&reg.text()).unwrap();
        let uid = Uuid::parse_str(&auth.user.id).unwrap();

        // 启用并激活 2FA
        let en = request
            .post("/v1/auth/two-factor/enable")
            .add_header(axum::http::header::AUTHORIZATION, format!("Bearer {}", auth.token))
            .json(&serde_json::json!({ "password": password }))
            .await;
        assert_eq!(en.status_code(), StatusCode::OK);
        let tf = two_factor::Entity::find_by_user_id(&ctx.db, uid)
            .await
            .unwrap()
            .unwrap();
        let secret = totp_rs::Secret::try_from_base32(&tf.secret).unwrap();
        let totp = totp_rs::Builder::new()
            .with_algorithm(totp_rs::Algorithm::SHA1)
            .with_digits(6)
            .with_skew(1)
            .with_step_duration(30)
            .with_secret(secret)
            .build()
            .unwrap();
        let bind = request
            .post("/v1/auth/two-factor/verify-totp")
            .add_header(axum::http::header::AUTHORIZATION, format!("Bearer {}", auth.token))
            .json(&serde_json::json!({ "code": totp.generate_current().to_string() }))
            .await;
        assert_eq!(bind.status_code(), StatusCode::OK);

        // 发送并提交 OTP 登录，必须返回 twoFactorRedirect 且不得直接签发 token
        let send = request
            .post("/v1/auth/email-otp/send-verification-otp")
            .json(&serde_json::json!({ "email": email, "type": "sign-in" }))
            .await;
        assert_eq!(send.status_code(), StatusCode::OK);
        let otp = extract_latest_otp(&ctx);

        let signin = request
            .post("/v1/auth/sign-in/email-otp")
            .json(&serde_json::json!({ "email": email, "otp": otp }))
            .await;
        assert_eq!(signin.status_code(), StatusCode::OK);
        let body: SignInResponse = serde_json::from_str(&signin.text()).unwrap();
        assert_eq!(body.two_factor_redirect, Some(true));
        assert!(body.token.is_none());
    })
    .await;
}
