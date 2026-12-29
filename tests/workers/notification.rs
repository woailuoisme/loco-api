//! NotificationWorker 单元测试：验证后台通知任务的强类型 tagged enum 投递行为。
//!
//! 测试使用 test.yaml 中的 stub mailer（内存投递），通过 `ctx.mailer.deliveries()`
//! 断言邮件投递计数，避免依赖真实 SMTP 服务。

use loco_rs::bgworker::BackgroundWorker;
use loco_rs::testing::prelude::*;
use locos::{
    app::App,
    common::notifications::MailMessage,
    workers::notification::{NotificationJobArgs, NotificationPayload, NotificationWorker},
};
use serial_test::serial;

/// Email 载荷应通过 stub mailer 成功投递一封邮件
#[tokio::test]
#[serial]
async fn test_notification_worker_email_delivers() {
    let boot = boot_test::<App>().await.unwrap();
    let worker = NotificationWorker::build(&boot.app_context);

    let args = NotificationJobArgs {
        payload: NotificationPayload::Email {
            recipient: "alice@example.com".to_string(),
            message: MailMessage::new().subject("测试邮件").body("正文内容"),
        },
    };

    let res = worker.perform(args).await;
    assert!(res.is_ok(), "NotificationWorker email perform should succeed");

    let deliveries = boot.app_context.mailer.unwrap().deliveries();
    assert_eq!(deliveries.count, 1, "应投递一封邮件");
    assert!(
        deliveries.messages.iter().any(|m| m.contains("alice@example.com")),
        "投递内容应包含收件人地址"
    );
}

/// AuthOtp 载荷应通过 AuthMailer 模板异步投递验证码邮件
#[tokio::test]
#[serial]
async fn test_notification_worker_auth_otp_delivers() {
    let boot = boot_test::<App>().await.unwrap();
    let worker = NotificationWorker::build(&boot.app_context);

    let args = NotificationJobArgs {
        payload: NotificationPayload::AuthOtp {
            email: "otp@example.com".to_string(),
            name: "OTP User".to_string(),
            code: "123456".to_string(),
        },
    };

    let res = worker.perform(args).await;
    assert!(res.is_ok(), "NotificationWorker AuthOtp perform should succeed");

    let deliveries = boot.app_context.mailer.unwrap().deliveries();
    assert_eq!(deliveries.count, 1, "应投递一封 OTP 邮件");
    assert!(
        deliveries.messages.iter().any(|m| m.contains("123456")),
        "投递内容应包含 OTP 验证码"
    );
}
