//! # 路由列表打印任务
//!
//! 提供 `cargo loco task route:list` 命令行任务，格式化输出控制器注册的 HTTP 路由表。
//! 注：由 `Initializer::after_routes` 挂载的文档端点（`/docs`、`/redoc`、`/api-docs/openapi.json`）不在此列。

use loco_rs::{app::Hooks, prelude::*};

use crate::app::App;

/// 路由列表打印任务
pub struct RouteList;

#[async_trait]
impl Task for RouteList {
    fn task(&self) -> TaskInfo {
        TaskInfo {
            name: "route:list".to_string(),
            detail: "以表格样式打印控制器注册的 HTTP API 路由（不含 Initializer 挂载的文档路由）".to_string(),
        }
    }

    async fn run(&self, app_context: &AppContext, _vars: &task::Vars) -> Result<()> {
        let routes = App::routes(app_context).collect();

        let mut max_method_len = 10;
        let mut max_uri_len = 55;

        let mut route_entries = Vec::with_capacity(routes.len());
        for route in routes {
            let methods = route
                .actions
                .iter()
                .map(axum::http::Method::as_str)
                .collect::<Vec<_>>()
                .join("|");
            max_method_len = max_method_len.max(methods.len());
            max_uri_len = max_uri_len.max(route.uri.len());
            route_entries.push((methods, route.uri));
        }

        let border = format!("+-{}-+-{}-+", "-".repeat(max_method_len), "-".repeat(max_uri_len));
        println!("{border}");
        println!(
            "| {:<width_m$} | {:<width_u$} |",
            "Method",
            "URI",
            width_m = max_method_len,
            width_u = max_uri_len
        );
        println!("{border}");
        for (methods, uri) in route_entries {
            println!("| {methods:<max_method_len$} | {uri:<max_uri_len$} |");
        }
        println!("{border}");
        Ok(())
    }
}
