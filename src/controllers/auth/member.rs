use loco_rs::prelude::*;

use crate::{
    common::consts::openapi::TAG_ORG,
    controllers::extractors::AuthSession,
    dtos::{auth::*, common::ValidJson},
    errors::{AppError, AppResult},
    models::member,
};

/// 邀请新成员加入组织
#[utoipa::path(
    post,
    path = "/v1/auth/organization/invite-member",
    summary = "邀请组织新成员",
    description = "发送组织邀请",
    request_body = InviteMemberRequest,
    responses(
        (status = 200, description = "邀请成功", body = InvitationResource)
    ),
    security(("bearer_auth" = [])),
    tag = TAG_ORG
)]
#[debug_handler]
pub async fn invite_member(
    State(ctx): State<AppContext>,
    auth: AuthSession,
    ValidJson(params): ValidJson<InviteMemberRequest>,
) -> AppResult<Json<InvitationResource>> {
    let org_id = AppError::parse_uuid(&params.organization_id, "organizationId")?;
    let inv = member::Entity::invite_with_auth(&ctx.db, auth.user.id, org_id, &params.email, &params.role).await?;
    Ok(Json(InvitationResource::from(inv)))
}

/// 接受组织加入邀请
#[utoipa::path(
    post,
    path = "/v1/auth/organization/accept-invitation",
    summary = "接受组织邀请",
    description = "接受组织邀请成为成员",
    request_body = AcceptInvitationRequest,
    responses(
        (status = 200, description = "加入成功", body = MemberResource)
    ),
    security(("bearer_auth" = [])),
    tag = TAG_ORG
)]
#[debug_handler]
pub async fn accept_invitation(
    State(ctx): State<AppContext>,
    auth: AuthSession,
    ValidJson(params): ValidJson<AcceptInvitationRequest>,
) -> AppResult<Json<MemberResource>> {
    let invitation_id = AppError::parse_uuid(&params.invitation_id, "invitationId")?;
    let m = member::Entity::accept_invitation_tx(&ctx.db, &auth.user, invitation_id).await?;
    Ok(Json(MemberResource::from(m)))
}

/// 拒绝组织加入邀请
#[utoipa::path(
    post,
    path = "/v1/auth/organization/reject-invitation",
    summary = "拒绝组织邀请",
    description = "拒绝组织邀请",
    request_body = RejectInvitationRequest,
    responses(
        (status = 200, description = "拒绝成功", body = StatusResource)
    ),
    security(("bearer_auth" = [])),
    tag = TAG_ORG
)]
#[debug_handler]
pub async fn reject_invitation(
    State(ctx): State<AppContext>,
    auth: AuthSession,
    ValidJson(params): ValidJson<RejectInvitationRequest>,
) -> AppResult<Json<StatusResource>> {
    let invitation_id = AppError::parse_uuid(&params.invitation_id, "invitationId")?;
    member::Entity::reject_invitation_tx(&ctx.db, &auth.user.email, invitation_id).await?;
    Ok(Json(StatusResource::ok()))
}

/// 撤销已发出的组织邀请
#[utoipa::path(
    post,
    path = "/v1/auth/organization/cancel-invitation",
    summary = "撤销组织邀请",
    description = "撤销挂起的组织邀请",
    request_body = CancelInvitationRequest,
    responses(
        (status = 200, description = "撤销成功", body = StatusResource)
    ),
    security(("bearer_auth" = [])),
    tag = TAG_ORG
)]
#[debug_handler]
pub async fn cancel_invitation(
    State(ctx): State<AppContext>,
    auth: AuthSession,
    ValidJson(params): ValidJson<CancelInvitationRequest>,
) -> AppResult<Json<StatusResource>> {
    let invitation_id = AppError::parse_uuid(&params.invitation_id, "invitationId")?;
    member::Entity::cancel_invitation_tx(&ctx.db, auth.user.id, invitation_id).await?;
    Ok(Json(StatusResource::ok()))
}

/// 移除组织成员
#[utoipa::path(
    post,
    path = "/v1/auth/organization/remove-member",
    summary = "移除组织成员",
    description = "移除组织成员",
    request_body = RemoveMemberRequest,
    responses(
        (status = 200, description = "移除成功", body = StatusResource)
    ),
    security(("bearer_auth" = [])),
    tag = TAG_ORG
)]
#[debug_handler]
pub async fn remove_member(
    State(ctx): State<AppContext>,
    auth: AuthSession,
    ValidJson(params): ValidJson<RemoveMemberRequest>,
) -> AppResult<Json<StatusResource>> {
    let org_id = AppError::parse_uuid(&params.organization_id, "organizationId")?;
    member::Entity::remove_member_tx(&ctx.db, auth.user.id, org_id, &params.member_id_or_email).await?;
    Ok(Json(StatusResource::ok()))
}

/// 更新组织成员角色
#[utoipa::path(
    post,
    path = "/v1/auth/organization/update-member-role",
    summary = "变更成员角色",
    description = "变更成员角色",
    request_body = UpdateMemberRoleRequest,
    responses(
        (status = 200, description = "修改成功", body = MemberResource)
    ),
    security(("bearer_auth" = [])),
    tag = TAG_ORG
)]
#[debug_handler]
pub async fn update_member_role(
    State(ctx): State<AppContext>,
    auth: AuthSession,
    ValidJson(params): ValidJson<UpdateMemberRoleRequest>,
) -> AppResult<Json<MemberResource>> {
    let org_id = AppError::parse_uuid(&params.organization_id, "organizationId")?;
    let m =
        member::Entity::update_member_role_tx(&ctx.db, auth.user.id, org_id, &params.member_id, &params.role).await?;
    Ok(Json(MemberResource::from(m)))
}

/// 主动退出组织
#[utoipa::path(
    post,
    path = "/v1/auth/organization/leave",
    summary = "退出组织",
    description = "退出组织",
    request_body = LeaveOrganizationRequest,
    responses(
        (status = 200, description = "退出成功", body = StatusResource)
    ),
    security(("bearer_auth" = [])),
    tag = TAG_ORG
)]
#[debug_handler]
pub async fn leave_organization(
    State(ctx): State<AppContext>,
    auth: AuthSession,
    ValidJson(params): ValidJson<LeaveOrganizationRequest>,
) -> AppResult<Json<StatusResource>> {
    let org_id = AppError::parse_uuid(&params.organization_id, "organizationId")?;
    member::Entity::leave_organization_tx(&ctx.db, auth.user.id, org_id).await?;
    Ok(Json(StatusResource::ok()))
}
