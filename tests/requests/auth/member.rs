use axum::http::StatusCode;
use loco_rs::testing::prelude::*;
use locos::{app::App, dtos::auth::*};
use serial_test::serial;
use uuid::Uuid;

#[tokio::test]
#[serial]
async fn test_member_role_escalation_and_sole_owner_guards() {
    request::<App, _, _>(|request, _ctx| async move {
        // 1. 注册 Owner、Admin、普通用户
        let owner_reg = request
            .post("/v1/auth/sign-up/email")
            .add_header("x-forwarded-for", "10.31.1.1")
            .json(&serde_json::json!({
                "email": format!("org_owner_{}@example.com", Uuid::new_v4().simple()),
                "password": "strong_password_123",
                "name": "Owner"
            }))
            .await;
        assert_eq!(owner_reg.status_code(), StatusCode::CREATED);
        let owner_auth: AuthResource = serde_json::from_str(&owner_reg.text()).unwrap();

        let admin_email = format!("org_admin_{}@example.com", Uuid::new_v4().simple());
        let admin_reg = request
            .post("/v1/auth/sign-up/email")
            .add_header("x-forwarded-for", "10.31.1.2")
            .json(&serde_json::json!({
                "email": admin_email,
                "password": "strong_password_123",
                "name": "Admin"
            }))
            .await;
        assert_eq!(admin_reg.status_code(), StatusCode::CREATED);
        let admin_auth: AuthResource = serde_json::from_str(&admin_reg.text()).unwrap();

        // 2. Owner 创建组织并邀请 Admin
        let org_resp = request
            .post("/v1/auth/organization/create")
            .add_header("x-forwarded-for", "10.31.1.3")
            .add_header(
                axum::http::header::AUTHORIZATION,
                format!("Bearer {}", owner_auth.token),
            )
            .json(&serde_json::json!({
                "name": "Security Org",
                "slug": format!("sec-{}", &Uuid::new_v4().simple().to_string()[..6])
            }))
            .await;
        assert_eq!(org_resp.status_code(), StatusCode::OK);
        let org: OrganizationResource = serde_json::from_str(&org_resp.text()).unwrap();

        let inv_resp = request
            .post("/v1/auth/organization/invite-member")
            .add_header("x-forwarded-for", "10.31.1.4")
            .add_header(
                axum::http::header::AUTHORIZATION,
                format!("Bearer {}", owner_auth.token),
            )
            .json(&serde_json::json!({
                "organizationId": org.id,
                "email": admin_email,
                "role": "admin"
            }))
            .await;
        assert_eq!(inv_resp.status_code(), StatusCode::OK);
        let inv: InvitationResource = serde_json::from_str(&inv_resp.text()).unwrap();

        let accept_resp = request
            .post("/v1/auth/organization/accept-invitation")
            .add_header("x-forwarded-for", "10.31.1.5")
            .add_header(
                axum::http::header::AUTHORIZATION,
                format!("Bearer {}", admin_auth.token),
            )
            .json(&serde_json::json!({ "invitationId": inv.id }))
            .await;
        assert_eq!(accept_resp.status_code(), StatusCode::OK);
        let admin_member: MemberResource = serde_json::from_str(&accept_resp.text()).unwrap();

        // 3. 组织 Admin 尝试邀请 owner 应被拒绝（403）
        let escalate_invite = request
            .post("/v1/auth/organization/invite-member")
            .add_header("x-forwarded-for", "10.31.1.6")
            .add_header(
                axum::http::header::AUTHORIZATION,
                format!("Bearer {}", admin_auth.token),
            )
            .json(&serde_json::json!({
                "organizationId": org.id,
                "email": format!("extra_{}@example.com", Uuid::new_v4().simple()),
                "role": "owner"
            }))
            .await;
        assert_eq!(escalate_invite.status_code(), StatusCode::FORBIDDEN);

        // 4. 组织 Admin 尝试把自己提权为 owner 应被拒绝（403）
        let escalate_role = request
            .post("/v1/auth/organization/update-member-role")
            .add_header("x-forwarded-for", "10.31.1.7")
            .add_header(
                axum::http::header::AUTHORIZATION,
                format!("Bearer {}", admin_auth.token),
            )
            .json(&serde_json::json!({
                "organizationId": org.id,
                "memberId": admin_member.id,
                "role": "owner"
            }))
            .await;
        assert_eq!(escalate_role.status_code(), StatusCode::FORBIDDEN);

        // 5. 唯一 Owner 尝试把自己降级为 member 应被拒绝（400）
        let demote_owner = request
            .post("/v1/auth/organization/update-member-role")
            .add_header("x-forwarded-for", "10.31.1.8")
            .add_header(
                axum::http::header::AUTHORIZATION,
                format!("Bearer {}", owner_auth.token),
            )
            .json(&serde_json::json!({
                "organizationId": org.id,
                "memberId": owner_auth.user.id,
                "role": "member"
            }))
            .await;
        assert_eq!(demote_owner.status_code(), StatusCode::BAD_REQUEST);
    })
    .await;
}
