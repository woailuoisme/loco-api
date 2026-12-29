//! # 应用核心入口与 Hooks 接口
//!
//! 该模块定义了 Loco 全栈应用的入口结构体 `App`，实现 `Hooks` Trait。
//! 所有具体的路由、中间件、Task、Worker 注册逻辑均已委托给 [`crate::setup`] 子模块办理。

use std::{path::Path, sync::Arc};

use async_trait::async_trait;
use axum::Router as AxumRouter;
use loco_rs::{
    Error, Result,
    app::{AppContext, Hooks, Initializer, serve_router},
    bgworker::Queue,
    boot::{BootResult, ServeParams, StartMode, create_app},
    config::Config,
    controller::AppRoutes,
    db::{self, truncate_table},
    environment::Environment,
    task::Tasks,
};
use migration::Migrator;

use crate::{
    common::{
        media::MediaConfig,
        realtime::{CentrifugoConfig, RealtimeService},
        scout::{MeilisearchConfig, MeilisearchEngine},
    },
    models::_entities::{account, organization, session, user, verification},
    setup,
};

/// Loco 应用主结构体
pub struct App;

#[async_trait]
impl Hooks for App {
    /// 返回当前应用版本号与 Git Hash 标识
    fn app_version() -> String {
        format!(
            "{} ({})",
            env!("CARGO_PKG_VERSION"),
            option_env!("BUILD_SHA").or(option_env!("GITHUB_SHA")).unwrap_or("dev")
        )
    }

    /// 返回应用 Crate 名称
    fn app_name() -> &'static str {
        env!("CARGO_CRATE_NAME")
    }

    /// 初始化系统日志与链路追踪系统（泛型传入 `Self` 解除 `common::telemetry` 反向依赖）
    fn init_logger(ctx: &AppContext) -> Result<bool> {
        crate::common::telemetry::init::<Self>(ctx)
    }

    /// 引导启动底层网络服务与数据库迁移驱动
    async fn boot(mode: StartMode, environment: &Environment, config: Config) -> Result<BootResult> {
        create_app::<Self, Migrator>(mode, environment, config).await
    }

    /// 启动 Axum Web 服务并输出精简结构化启动日志
    async fn serve(app: AxumRouter, ctx: &AppContext, serve_params: &ServeParams) -> Result<()> {
        tracing::info!(
            environment = %ctx.environment,
            logger = %ctx.config.logger.level,
            compilation = if cfg!(debug_assertions) { "debug" } else { "release" },
            listening = %format!("http://{}:{}", serve_params.binding, serve_params.port),
            "Server ready"
        );

        let ctx_clone = ctx.clone();
        serve_router(
            app,
            serve_params,
            Box::pin(async move { Self::on_shutdown(&ctx_clone).await }),
        )
        .await
    }

    /// 在 AppContext 构建完成后装配全局基础设施至 `shared_store`
    async fn after_context(ctx: AppContext) -> Result<AppContext> {
        // 1. 装配 Centrifugo 实时通讯服务（生产环境配置错误/初始化失败直接终止启动）
        match CentrifugoConfig::try_from_ctx(&ctx) {
            Ok(Some(rt_cfg)) if rt_cfg.is_configured() => match RealtimeService::new(rt_cfg) {
                Ok(service) => {
                    ctx.shared_store.insert(Arc::new(service));
                    tracing::info!("Centrifugo RealtimeService initialized and registered to shared_store");
                }
                Err(err) if ctx.environment == Environment::Production => {
                    return Err(Error::string(&format!(
                        "Failed to initialize Centrifugo RealtimeService: {err}"
                    )));
                }
                Err(err) => {
                    tracing::warn!(error = %err, "Failed to initialize Centrifugo RealtimeService");
                }
            },
            Ok(_) => {}
            Err(err) if ctx.environment == Environment::Production => return Err(Error::string(&err)),
            Err(err) => tracing::warn!(error = %err, "Invalid Centrifugo configuration"),
        }

        // 2. 预建并复用 MeilisearchEngine（避免 Worker 每次新建连接）
        if let Some(scout_cfg) = MeilisearchConfig::from_ctx(&ctx) {
            match MeilisearchEngine::new(scout_cfg) {
                Ok(engine) => {
                    ctx.shared_store.insert(Arc::new(engine));
                }
                Err(err) => {
                    tracing::warn!(error = %err, "Failed to initialize MeilisearchEngine");
                }
            }
        }

        // 3. 预建并复用 Media ImageDriver（避免每次生成变体重复解析 imgproxy hex 密钥）
        let media_driver = MediaConfig::from_ctx(&ctx).build_driver();
        ctx.shared_store.insert(media_driver);

        setup::storage::init(ctx).await
    }

    /// 绑定全局 HTTP 中间件与请求日志钩子
    async fn after_routes(router: axum::Router, ctx: &AppContext) -> Result<axum::Router> {
        setup::middleware::register(router, ctx).await
    }

    /// 加载系统 Initializer 插件
    async fn initializers(_ctx: &AppContext) -> Result<Vec<Box<dyn Initializer>>> {
        Ok(vec![
            Box::new(crate::initializers::config_validator::ConfigValidatorInitializer),
            Box::new(crate::initializers::openapi::OpenApiInitializer),
        ])
    }

    /// 绑定并返回全局控制器路由
    fn routes(ctx: &AppContext) -> AppRoutes {
        setup::routes::routes(ctx)
    }

    /// 注册后台异步任务 Worker
    async fn connect_workers(ctx: &AppContext, queue: &Queue) -> Result<()> {
        setup::workers::connect_workers(ctx, queue).await
    }

    /// 注册命令行 Task 列表
    fn register_tasks(tasks: &mut Tasks) {
        setup::tasks::register_tasks(tasks);
    }

    /// 清空数据库数据（包含无指向 `user` FK 的 `verification` 与 `organization`，防止测试脏数据残留）
    async fn truncate(ctx: &AppContext) -> Result<()> {
        truncate_table(&ctx.db, verification::Entity).await?;
        truncate_table(&ctx.db, session::Entity).await?;
        truncate_table(&ctx.db, account::Entity).await?;
        truncate_table(&ctx.db, organization::Entity).await?;
        truncate_table(&ctx.db, user::Entity).await?;
        Ok(())
    }

    /// 执行基础 Seed 种子数据注入
    async fn seed(ctx: &AppContext, base: &Path) -> Result<()> {
        let users_fixture = base.join("users.yaml");
        if users_fixture.exists() {
            db::seed::<user::ActiveModel>(&ctx.db, &users_fixture.display().to_string()).await?;
        }
        Ok(())
    }

    /// 应用关闭停机钩子：冲刷 OpenTelemetry 遥测缓冲
    async fn on_shutdown(_ctx: &AppContext) {
        crate::common::telemetry::shutdown();
    }
}
