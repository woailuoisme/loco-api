//! # Centrifugo 实时推送控制器 (Realtime Controller)
//!
//! 提供客户端连接凭据与频道订阅凭据的获取接口。

use std::sync::Arc;

use loco_rs::prelude::*;

use crate::{
    common::{
        consts::{api::API_PREFIX, openapi::TAG_REALTIME},
        realtime::{RealtimeChannel, RealtimeService},
    },
    controllers::extractors::AuthSession,
    dtos::{
        common::ValidJson,
        realtime::{ChannelSubscriptionRequest, ChannelSubscriptionResource, RealtimeTokenResource},
    },
    errors::{AppError, AppResult},
    models::{member, user},
};

fn require_realtime_service(ctx: &AppContext) -> AppResult<Arc<RealtimeService>> {
    ctx.shared_store
        .get::<Arc<RealtimeService>>()
        .ok_or_else(|| AppError::service_unavailable("Realtime service is not configured or disabled"))
}

async fn can_subscribe(channel: &RealtimeChannel, user: &user::Model, db: &DatabaseConnection) -> AppResult<bool> {
    if user.is_admin() {
        return Ok(true);
    }
    match channel {
        RealtimeChannel::User(uid) => Ok(uid == &user.id.to_string()),
        RealtimeChannel::Organization(org_id_raw) => {
            let Ok(org_id) = uuid::Uuid::parse_str(org_id_raw) else {
                return Ok(false);
            };
            Ok(member::Entity::find_by_org_and_user(db, org_id, user.id)
                .await?
                .is_some())
        }
        RealtimeChannel::Public(_) => Ok(true),
    }
}

/// 获取 Centrifugo WebSocket 客户端连接凭证
#[utoipa::path(
    get,
    path = "/v1/realtime/token",
    summary = "获取实时连接凭据",
    description = "生成实时连接 JWT 凭证",
    responses(
        (status = 200, description = "获取成功", body = RealtimeTokenResource)
    ),
    security(("bearer_auth" = [])),
    tag = TAG_REALTIME
)]
#[debug_handler]
pub async fn get_connection_token(
    auth: AuthSession,
    State(ctx): State<AppContext>,
) -> AppResult<Json<RealtimeTokenResource>> {
    let realtime = require_realtime_service(&ctx)?;
    let user_id = auth.user.id.to_string();
    let token = realtime.generate_connection_token(&user_id, None)?;
    let expires_in = realtime.config().token_ttl_secs;
    let ws_url = realtime.config().ws_url.clone();

    Ok(Json(RealtimeTokenResource {
        token,
        ws_url,
        expires_in,
        user_id,
    }))
}

/// 获取指定频道的订阅凭证 (Subscription Token)
#[utoipa::path(
    post,
    path = "/v1/realtime/subscription-token",
    summary = "获取频道订阅凭据",
    description = "生成频道订阅 JWT 凭证",
    request_body = ChannelSubscriptionRequest,
    responses(
        (status = 200, description = "获取成功", body = ChannelSubscriptionResource)
    ),
    security(("bearer_auth" = [])),
    tag = TAG_REALTIME
)]
#[debug_handler]
pub async fn get_subscription_token(
    auth: AuthSession,
    State(ctx): State<AppContext>,
    ValidJson(req): ValidJson<ChannelSubscriptionRequest>,
) -> AppResult<Json<ChannelSubscriptionResource>> {
    let realtime = require_realtime_service(&ctx)?;
    let channel = RealtimeChannel::parse(&req.channel)
        .ok_or_else(|| AppError::forbidden("Unsupported or unauthorized channel prefix"))?;

    if !can_subscribe(&channel, &auth.user, &ctx.db).await? {
        return Err(AppError::forbidden("Access denied to the requested channel"));
    }

    let token = realtime.generate_subscription_token(auth.user.id.to_string(), &req.channel, None)?;
    let expires_in = realtime.config().token_ttl_secs;

    Ok(Json(ChannelSubscriptionResource {
        token,
        channel: req.channel,
        expires_in,
    }))
}

pub fn routes(trust_proxy: bool) -> Routes {
    Routes::new()
        .prefix(&format!("{API_PREFIX}/realtime"))
        .add("/token", get(get_connection_token))
        .add("/subscription-token", post(get_subscription_token))
        .layer(crate::setup::middleware::rate_limit::api_rate_limit_layer(trust_proxy))
}
