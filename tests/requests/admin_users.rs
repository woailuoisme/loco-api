use axum::http::StatusCode;
use loco_rs::testing::prelude::*;
use locos::{app::App, dtos::admin::AdminUserResource, dtos::auth::AuthResource, models::user};
use serial_test::serial;
use uuid::Uuid;

#[tokio::test]
#[serial]
async fn test_admin_users_crud_and_authorization() {
    request::<App, _, _>(|request, ctx| async move {
        let admin_reg = request
            .post("/v1/auth/sign-up/email")
            .add_header("x-forwarded-for", "10.32.1.1")
            .json(&serde_json::json!({
                "email": format!("adm_u_{}@example.com", Uuid::new_v4().simple()),
                "password": "strong_password_123",
                "name": "Super Admin"
            }))
            .await;
        assert_eq!(admin_reg.status_code(), StatusCode::CREATED);
        let admin_auth: AuthResource = serde_json::from_str(&admin_reg.text()).unwrap();
        let admin_id = Uuid::parse_str(&admin_auth.user.id).unwrap();
        let admin_model = user::Entity::find_by_id(&ctx.db, admin_id).await.unwrap().unwrap();
        admin_model.set_role(&ctx.db, user::UserRole::Admin).await.unwrap();

        let normal_reg = request
            .post("/v1/auth/sign-up/email")
            .add_header("x-forwarded-for", "10.32.1.2")
            .json(&serde_json::json!({
                "email": format!("norm_u_{}@example.com", Uuid::new_v4().simple()),
                "password": "strong_password_123",
                "name": "Normal"
            }))
            .await;
        assert_eq!(normal_reg.status_code(), StatusCode::CREATED);
        let normal_auth: AuthResource = serde_json::from_str(&normal_reg.text()).unwrap();

        // 1. 普通用户访问管理端用户列表应被拒绝（403）
        let forbidden = request
            .get("/v1/admin/users")
            .add_header("x-forwarded-for", "10.32.1.3")
            .add_header(
                axum::http::header::AUTHORIZATION,
                format!("Bearer {}", normal_auth.token),
            )
            .await;
        assert_eq!(forbidden.status_code(), StatusCode::FORBIDDEN);

        // 2. 管理员创建用户
        let target_email = format!("created_{}@example.com", Uuid::new_v4().simple());
        let create_resp = request
            .post("/v1/admin/users")
            .add_header("x-forwarded-for", "10.32.1.4")
            .add_header(
                axum::http::header::AUTHORIZATION,
                format!("Bearer {}", admin_auth.token),
            )
            .json(&serde_json::json!({
                "email": target_email,
                "name": "Created User",
                "role": "user"
            }))
            .await;
        assert_eq!(create_resp.status_code(), StatusCode::CREATED);
        let created: AdminUserResource = serde_json::from_str(&create_resp.text()).unwrap();
        assert_eq!(created.user.email, target_email);

        // 3. 重复邮箱应返回 409 Conflict
        let dup_resp = request
            .post("/v1/admin/users")
            .add_header("x-forwarded-for", "10.32.1.5")
            .add_header(
                axum::http::header::AUTHORIZATION,
                format!("Bearer {}", admin_auth.token),
            )
            .json(&serde_json::json!({
                "email": target_email,
                "name": "Dup User"
            }))
            .await;
        assert_eq!(dup_resp.status_code(), StatusCode::CONFLICT);

        // 4. 更新与删除用户
        let patch_resp = request
            .patch(&format!("/v1/admin/users/{}", created.user.id))
            .add_header("x-forwarded-for", "10.32.1.6")
            .add_header(
                axum::http::header::AUTHORIZATION,
                format!("Bearer {}", admin_auth.token),
            )
            .json(&serde_json::json!({ "name": "Updated User" }))
            .await;
        assert_eq!(patch_resp.status_code(), StatusCode::OK);

        let del_resp = request
            .delete(&format!("/v1/admin/users/{}", created.user.id))
            .add_header("x-forwarded-for", "10.32.1.7")
            .add_header(
                axum::http::header::AUTHORIZATION,
                format!("Bearer {}", admin_auth.token),
            )
            .await;
        assert_eq!(del_resp.status_code(), StatusCode::NO_CONTENT);
    })
    .await;
}
