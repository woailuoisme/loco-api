use loco_rs::prelude::*;

use crate::{
    common::consts::{app::APP_NAME, openapi::TAG_HOME},
    dtos::auth::HomeResource,
};

/// 根路由信息
#[utoipa::path(
    get,
    path = "/",
    summary = "获取根路由信息",
    description = "应用根路由状态",
    responses(
        (status = 200, description = "获取成功", body = HomeResource)
    ),
    tag = TAG_HOME
)]
#[debug_handler]
pub async fn index() -> Json<HomeResource> {
    Json(HomeResource {
        app: APP_NAME.to_string(),
        version: env!("CARGO_PKG_VERSION").to_string(),
        status: "ok".to_string(),
        docs: "/docs".to_string(),
    })
}

#[debug_handler]
pub async fn favicon() -> impl IntoResponse {
    (
        axum::http::StatusCode::NO_CONTENT,
        [(
            axum::http::header::CACHE_CONTROL,
            axum::http::HeaderValue::from_static("public, max-age=86400, immutable"),
        )],
    )
}

pub fn routes() -> Routes {
    Routes::new().add("/", get(index)).add("/favicon.ico", get(favicon))
}
