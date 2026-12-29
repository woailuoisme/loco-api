use loco_rs::testing::prelude::*;
use locos::{
    app::App,
    models::{account::Account, session::Session, user::User},
};
use serial_test::serial;
use uuid::Uuid;

#[tokio::test]
#[serial]
async fn test_user_creation_and_lookup() {
    let boot = boot_test::<App>().await.expect("Failed to boot test application");

    let email = format!("user_{}@example.com", Uuid::new_v4().simple());

    let created = User::create_user(&boot.app_context.db, &email, "Test User", None, None)
        .await
        .expect("create user");

    assert_eq!(created.email, email);
    assert_eq!(created.name, "Test User");
    assert!(!created.is_admin());

    let found_by_email = User::find_by_email(&boot.app_context.db, &email)
        .await
        .expect("find by email")
        .expect("user exists");
    assert_eq!(found_by_email.id, created.id);

    let found_by_id = User::find_by_id(&boot.app_context.db, created.id)
        .await
        .expect("find by id")
        .expect("user exists");
    assert_eq!(found_by_id.email, email);
}

#[tokio::test]
#[serial]
async fn test_user_ban_management() {
    let boot = boot_test::<App>().await.expect("Failed to boot test application");

    let email = format!("ban_test_{}@example.com", Uuid::new_v4().simple());
    let created = User::create_user(&boot.app_context.db, &email, "Ban Target", None, None)
        .await
        .expect("create user");

    assert!(!created.banned);

    let banned = created
        .set_banned(&boot.app_context.db, true, Some("Violation of TOS"), None)
        .await
        .expect("set banned");

    assert!(banned.banned);
    assert_eq!(banned.ban_reason, Some("Violation of TOS".to_string()));

    let unbanned = banned
        .set_banned(&boot.app_context.db, false, None, None)
        .await
        .expect("unban user");
    assert!(!unbanned.banned);
    assert_eq!(unbanned.ban_reason, None);
}

#[tokio::test]
#[serial]
async fn test_account_password_and_verification() {
    let boot = boot_test::<App>().await.expect("Failed to boot test application");

    let email = format!("acc_{}@example.com", Uuid::new_v4().simple());
    let user = User::create_user(&boot.app_context.db, &email, "Acc User", None, None)
        .await
        .expect("create user");

    let account = Account::create_credential(&boot.app_context.db, user.id, &user.id.to_string(), "super_secret_pw")
        .await
        .expect("create account");

    assert_eq!(account.user_id, user.id);
    assert_eq!(account.provider_id, "credential");
    assert!(account.verify_password("super_secret_pw").await);
    assert!(!account.verify_password("wrong_password").await);

    let found = Account::find_credential_by_user(&boot.app_context.db, user.id)
        .await
        .expect("find account")
        .expect("account exists");
    assert_eq!(found.id, account.id);
}

#[tokio::test]
#[serial]
async fn test_session_lifecycle_and_revocation() {
    let boot = boot_test::<App>().await.expect("Failed to boot test application");

    let email = format!("sess_{}@example.com", Uuid::new_v4().simple());
    let user = User::create_user(&boot.app_context.db, &email, "Sess User", None, None)
        .await
        .expect("create user");

    let (sess1, token1) = Session::create_session(
        &boot.app_context.db,
        user.id,
        Some("127.0.0.1".into()),
        Some("Mozilla/5.0 Test".into()),
    )
    .await
    .expect("create session 1");

    let (sess2, token2) = Session::create_session(
        &boot.app_context.db,
        user.id,
        Some("127.0.0.1".into()),
        Some("Mozilla/5.0 Test".into()),
    )
    .await
    .expect("create session 2");

    assert!(!sess1.is_expired());
    assert!(!sess2.is_expired());
    // 数据库仅存哈希，绝不存明文 Token
    assert_ne!(sess1.token, token1);
    assert_eq!(sess1.token, Session::hash_token(&token1));

    // 查找会话
    let found1 = Session::find_valid_by_token(&boot.app_context.db, &token1)
        .await
        .expect("find session")
        .expect("session exists");
    assert_eq!(found1.id, sess1.id);

    // 查询所有活跃会话
    let active_sessions = Session::find_active_by_user(&boot.app_context.db, user.id)
        .await
        .expect("find all");
    assert_eq!(active_sessions.len(), 2);

    // 吊销其他会话 (保留 sess1)
    let revoked = Session::revoke_other_sessions(&boot.app_context.db, user.id, &token1)
        .await
        .expect("revoke other sessions");
    assert_eq!(revoked, 1);

    assert!(
        Session::find_valid_by_token(&boot.app_context.db, &token2)
            .await
            .unwrap()
            .is_none()
    );
    assert!(
        Session::find_valid_by_token(&boot.app_context.db, &token1)
            .await
            .unwrap()
            .is_some()
    );

    // 单个会话吊销
    let revoked_single = Session::revoke_by_token(&boot.app_context.db, &token1)
        .await
        .expect("revoke single");
    assert!(revoked_single);
    assert!(
        Session::find_valid_by_token(&boot.app_context.db, &token1)
            .await
            .unwrap()
            .is_none()
    );
}
