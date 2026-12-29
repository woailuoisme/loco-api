use loco_rs::prelude::*;

use crate::{
    common::consts::openapi::TAG_ORG,
    controllers::extractors::AuthSession,
    dtos::{
        auth::*,
        common::{ValidJson, ValidQuery},
    },
    errors::{AppError, AppResult},
    models::{member, organization},
};

/// 创建新组织
#[utoipa::path(
    post,
    path = "/v1/auth/organization/create",
    summary = "创建新组织",
    description = "创建组织并激活",
    request_body = CreateOrganizationRequest,
    responses(
        (status = 200, description = "创建成功", body = OrganizationResource)
    ),
    security(("bearer_auth" = [])),
    tag = TAG_ORG
)]
#[debug_handler]
pub async fn create_organization(
    State(ctx): State<AppContext>,
    auth: AuthSession,
    ValidJson(params): ValidJson<CreateOrganizationRequest>,
) -> AppResult<Json<OrganizationResource>> {
    let org = organization::Entity::create_with_owner(
        &ctx.db,
        &auth.user,
        &auth.session,
        &params.name,
        &params.slug,
        params.logo,
        params.metadata,
    )
    .await?;
    Ok(Json(OrganizationResource::from(org)))
}

/// 更新组织信息
#[utoipa::path(
    post,
    path = "/v1/auth/organization/update",
    summary = "更新组织资料",
    description = "更新组织资料",
    request_body = UpdateOrganizationRequest,
    responses(
        (status = 200, description = "更新成功", body = OrganizationResource)
    ),
    security(("bearer_auth" = [])),
    tag = TAG_ORG
)]
#[debug_handler]
pub async fn update_organization(
    State(ctx): State<AppContext>,
    auth: AuthSession,
    ValidJson(params): ValidJson<UpdateOrganizationRequest>,
) -> AppResult<Json<OrganizationResource>> {
    let org_id = AppError::parse_uuid(&params.organization_id, "organizationId")?;
    let (name, slug, logo, metadata) = match params.data {
        Some(data) => (
            data.name.or(params.name),
            data.slug.or(params.slug),
            data.logo.or(params.logo).map(Some),
            data.metadata.or(params.metadata).map(Some),
        ),
        None => (
            params.name,
            params.slug,
            params.logo.map(Some),
            params.metadata.map(Some),
        ),
    };
    let org = organization::Entity::update_with_auth(&ctx.db, auth.user.id, org_id, name, slug, logo, metadata).await?;
    Ok(Json(OrganizationResource::from(org)))
}

/// 删除组织
#[utoipa::path(
    post,
    path = "/v1/auth/organization/delete",
    summary = "删除组织",
    description = "删除组织及其关联",
    request_body = DeleteOrganizationRequest,
    responses(
        (status = 200, description = "删除成功", body = StatusResource)
    ),
    security(("bearer_auth" = [])),
    tag = TAG_ORG
)]
#[debug_handler]
pub async fn delete_organization(
    State(ctx): State<AppContext>,
    auth: AuthSession,
    ValidJson(params): ValidJson<DeleteOrganizationRequest>,
) -> AppResult<Json<StatusResource>> {
    let org_id = AppError::parse_uuid(&params.organization_id, "organizationId")?;
    organization::Entity::delete_with_auth(&ctx.db, auth.user.id, org_id).await?;
    Ok(Json(StatusResource::ok()))
}

/// 获取组织详情与成员列表
#[utoipa::path(
    get,
    path = "/v1/auth/organization/get-full-organization",
    summary = "组织详情",
    description = "组织详情与成员列表",
    params(
        ("organizationId" = Option<String>, Query, description = "组织 ID"),
        ("organizationSlug" = Option<String>, Query, description = "组织 Slug 缩写")
    ),
    responses(
        (status = 200, description = "获取成功", body = FullOrganizationResource)
    ),
    security(("bearer_auth" = [])),
    tag = TAG_ORG
)]
#[debug_handler]
pub async fn get_full_organization(
    State(ctx): State<AppContext>,
    auth: AuthSession,
    ValidQuery(query): ValidQuery<GetFullOrganizationQuery>,
) -> AppResult<Json<FullOrganizationResource>> {
    let res = organization::Entity::get_full_with_auth(
        &ctx.db,
        auth.user.id,
        &auth.session,
        query.organization_id.as_deref(),
        query.organization_slug.as_deref(),
    )
    .await?;
    Ok(Json(res))
}

/// 获取当前用户所属的所有组织
#[utoipa::path(
    get,
    path = "/v1/auth/organization/list",
    summary = "获取用户所属组织列表",
    description = "查询当前用户所属组织列表",
    responses(
        (status = 200, description = "获取成功", body = Vec<OrganizationResource>)
    ),
    security(("bearer_auth" = [])),
    tag = TAG_ORG
)]
#[debug_handler]
pub async fn list_organizations(
    State(ctx): State<AppContext>,
    auth: AuthSession,
) -> AppResult<Json<Vec<OrganizationResource>>> {
    let orgs = organization::Entity::find_user_organizations(&ctx.db, auth.user.id).await?;
    Ok(Json(orgs.into_iter().map(OrganizationResource::from).collect()))
}

/// 切换或清空当前会话活跃组织
#[utoipa::path(
    post,
    path = "/v1/auth/organization/set-active",
    summary = "设置当前活跃组织",
    description = "切换当前活跃组织",
    request_body = SetActiveOrganizationRequest,
    responses(
        (status = 200, description = "设置成功", body = Option<OrganizationResource>)
    ),
    security(("bearer_auth" = [])),
    tag = TAG_ORG
)]
#[debug_handler]
pub async fn set_active_organization(
    State(ctx): State<AppContext>,
    auth: AuthSession,
    ValidJson(params): ValidJson<SetActiveOrganizationRequest>,
) -> AppResult<Json<Option<OrganizationResource>>> {
    let org = organization::Entity::set_active_with_auth(
        &ctx.db,
        auth.user.id,
        &auth.session,
        params.organization_id.as_deref(),
    )
    .await?;
    Ok(Json(org.map(OrganizationResource::from)))
}

/// 获取当前会话活跃组织的成员档案
#[utoipa::path(
    get,
    path = "/v1/auth/organization/get-active-member",
    summary = "活跃成员档案",
    description = "当前活跃成员身份",
    responses(
        (status = 200, description = "获取成功", body = MemberResource)
    ),
    security(("bearer_auth" = [])),
    tag = TAG_ORG
)]
#[debug_handler]
pub async fn get_active_member(State(ctx): State<AppContext>, auth: AuthSession) -> AppResult<Json<MemberResource>> {
    let active_org_id = auth
        .session
        .active_organization_id
        .ok_or_else(|| AppError::bad_request("No active organization selected in current session"))?;
    let m = member::Entity::find_by_org_and_user(&ctx.db, active_org_id, auth.user.id)
        .await?
        .ok_or_else(|| AppError::forbidden("You are not a member of the active organization"))?;
    let mut res = MemberResource::from(m);
    res.user = Some(UserResource::from(auth.user));
    Ok(Json(res))
}
