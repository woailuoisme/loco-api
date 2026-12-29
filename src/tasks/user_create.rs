//! # 管理员用户创建任务
//!
//! 提供 `cargo loco task user:create` 命令行任务，用于通过命令行直接创建新用户与密码凭据
//! （不产生无主 CLI Session；也不自动发信）。

use loco_rs::prelude::*;

use crate::{dtos::auth::SignUpEmailRequest, models::user};

/// 用户创建管理员任务
pub struct UserCreate;

#[async_trait]
impl Task for UserCreate {
    /// 定义 Task 的 CLI 名称、用法与参数说明
    fn task(&self) -> TaskInfo {
        TaskInfo {
            name: "user:create".to_string(),
            detail: "通过命令行创建新用户，写入密码哈希与账户记录。\n用法:\ncargo loco task user:create email:user@example.com name:\"John Doe\" password:\"securepassword\"".to_string(),
        }
    }

    /// 执行用户创建流程
    async fn run(&self, app_context: &AppContext, vars: &task::Vars) -> Result<()> {
        let email = match vars.cli_arg("email") {
            Ok(val) => val.to_string(),
            Err(_) => inquire::Text::new("请输入新用户的电子邮箱 (Email):")
                .with_validator(inquire::required!("电子邮箱不能为空"))
                .prompt()
                .map_err(|e| Error::string(&format!("取消或输入失败: {e}")))?,
        };

        let name = match vars.cli_arg("name") {
            Ok(val) => val.to_string(),
            Err(_) => inquire::Text::new("请输入新用户的真实姓名/昵称 (Name):")
                .with_validator(inquire::required!("姓名不能为空"))
                .prompt()
                .map_err(|e| Error::string(&format!("取消或输入失败: {e}")))?,
        };

        let password = match vars.cli_arg("password") {
            Ok(val) => val.to_string(),
            Err(_) => inquire::Password::new("请输入新用户的初始密码 (Password):")
                .with_display_mode(inquire::PasswordDisplayMode::Masked)
                .with_validator(inquire::required!("密码不能为空"))
                .prompt()
                .map_err(|e| Error::string(&format!("取消或输入失败: {e}")))?,
        };

        let sign_up_req = SignUpEmailRequest {
            email: email.clone(),
            password: secrecy::SecretString::from(password),
            name,
            image: None,
        };
        validator::Validate::validate(&sign_up_req).map_err(|e| Error::BadRequest(format!("用户参数校验失败: {e}")))?;

        use secrecy::ExposeSecret;
        let created = app_context
            .db
            .transaction_async({
                let email = sign_up_req.email.trim().to_lowercase();
                let name = sign_up_req.name.trim().to_string();
                let password = sign_up_req.password.expose_secret().to_string();
                async move |txn| {
                    if user::Entity::find_by_email(txn, &email).await?.is_some() {
                        return Err(crate::errors::AppError::email_exists(
                            "An account with this email already exists",
                        ));
                    }
                    let u = user::Entity::create_user(txn, &email, &name, None, None).await?;
                    crate::models::account::Entity::create_credential(txn, u.id, &email, &password).await?;
                    Ok::<_, crate::errors::AppError>(u)
                }
            })
            .await
            .map_err(|e| Error::string(&format!("创建用户失败: {e}")))?;

        tracing::info!(
            user_id = %created.id,
            email = %created.email,
            name = %created.name,
            "用户创建成功"
        );
        Ok(())
    }
}
