//! # 异步通知队列后台 Worker (NotificationWorker)
//!
//! 使用 tagged enum [`NotificationPayload`] 使非法消息组合在编译期不可表达，
//! 涵盖 Email、Telegram、Realtime 以及认证 OTP 异步投递（替代请求线程同步发信）。

use loco_rs::prelude::*;
use serde::{Deserialize, Serialize};

use crate::common::notifications::{
    channels::{EmailChannel, RealtimeChannel, TelegramChannel},
    messages::{MailMessage, TelegramMessage},
    notifiable::Notifiable,
    notification::{ChannelDispatch, Notification, resolve_dispatches},
};
use crate::common::realtime::RealtimeMessage;
use crate::mailers::AuthMailer;

/// 通知处理后台 Worker
pub struct NotificationWorker {
    pub ctx: AppContext,
}

/// 强类型通知作业载荷（消除 `channel` 与多个 `Option` 字段错配）
#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum NotificationPayload {
    Email {
        recipient: String,
        message: MailMessage,
    },
    Telegram {
        recipient: String,
        message: TelegramMessage,
    },
    Realtime {
        recipient: String,
        message: RealtimeMessage,
    },
    /// 认证 OTP 异步验证码邮件（通过 `AuthMailer` 模板渲染）
    AuthOtp {
        email: String,
        name: String,
        code: String,
    },
}

/// 队列作业参数对象
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct NotificationJobArgs {
    pub payload: NotificationPayload,
}

impl NotificationWorker {
    /// 将 `Notification` 按目标渠道拆分为强类型任务并异步入列
    pub async fn enqueue<N, T>(ctx: &AppContext, notifiable: &N, notification: &T) -> Result<()>
    where
        N: Notifiable + ?Sized,
        T: Notification + ?Sized,
    {
        for dispatch in resolve_dispatches(notifiable, notification) {
            let payload = match dispatch {
                ChannelDispatch::Email { message, recipient } => NotificationPayload::Email { recipient, message },
                ChannelDispatch::Telegram { message, recipient } => {
                    NotificationPayload::Telegram { recipient, message }
                }
                ChannelDispatch::Realtime { message, recipient } => {
                    NotificationPayload::Realtime { recipient, message }
                }
            };
            Self::perform_later(ctx, NotificationJobArgs { payload }).await?;
        }
        Ok(())
    }

    /// 异步投递认证 OTP 邮件
    pub async fn enqueue_auth_otp(ctx: &AppContext, email: String, name: String, code: String) -> Result<()> {
        Self::perform_later(
            ctx,
            NotificationJobArgs {
                payload: NotificationPayload::AuthOtp { email, name, code },
            },
        )
        .await?;
        Ok(())
    }
}

#[async_trait]
impl BackgroundWorker<NotificationJobArgs> for NotificationWorker {
    fn build(ctx: &AppContext) -> Self {
        Self { ctx: ctx.clone() }
    }

    async fn perform(&self, args: NotificationJobArgs) -> Result<()> {
        match args.payload {
            NotificationPayload::Email { recipient, message } => {
                EmailChannel::send(&self.ctx, &recipient, &message).await
            }
            NotificationPayload::Telegram { recipient, message } => {
                TelegramChannel::send(&self.ctx, &recipient, &message).await
            }
            NotificationPayload::Realtime { recipient, message } => {
                RealtimeChannel::send(&self.ctx, &recipient, &message).await
            }
            NotificationPayload::AuthOtp { email, name, code } => {
                AuthMailer::send_otp_to_email(&self.ctx, &email, &name, &code).await
            }
        }
    }
}
