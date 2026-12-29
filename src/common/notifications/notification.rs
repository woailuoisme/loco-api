//! # 核心 Notification Trait 与分发管理器 (Notification & NotificationManager)
//!
//! 队列入列由 `crate::workers::notification::NotificationWorker` 提供，保持 `common` 层无反向依赖。

use loco_rs::prelude::*;

use super::{
    channel::Channel,
    channels::{EmailChannel, RealtimeChannel, TelegramChannel},
    messages::{MailMessage, TelegramMessage},
    notifiable::Notifiable,
};
use crate::common::realtime::RealtimeMessage;

/// 通知基类接口 (Notification Trait)
pub trait Notification: Send + Sync {
    /// 定义此通知发送的目标渠道列表
    fn via(&self) -> Vec<Channel>;

    /// 构造 Email 渠道的消息主体 (可选实现)
    fn to_mail(&self) -> Option<MailMessage> {
        None
    }

    /// 构造 Telegram 渠道的消息主体 (可选实现)
    fn to_telegram(&self) -> Option<TelegramMessage> {
        None
    }

    /// 构造 Centrifugo 实时推送渠道的消息主体 (可选实现)
    fn to_realtime(&self) -> Option<RealtimeMessage> {
        None
    }
}

/// 单渠道分发载荷（已解析的消息与收件人目标）
pub enum ChannelDispatch {
    Email {
        message: MailMessage,
        recipient: String,
    },
    Telegram {
        message: TelegramMessage,
        recipient: String,
    },
    Realtime {
        message: RealtimeMessage,
        recipient: String,
    },
}

/// 解析通知各渠道的发送载荷列表（供同步发送与 Worker 异步入列共用）
pub fn resolve_dispatches<N, T>(notifiable: &N, notification: &T) -> Vec<ChannelDispatch>
where
    N: Notifiable + ?Sized,
    T: Notification + ?Sized,
{
    let mut dispatches = Vec::new();
    for channel in notification.via() {
        let dispatch = match channel {
            Channel::Email => {
                let Some(message) = notification.to_mail() else {
                    continue;
                };
                let Some(recipient) = notifiable.route_notification_for_mail() else {
                    tracing::warn!("跳过 Email 通知发送: Notifiable 目标未路由邮箱地址");
                    continue;
                };
                ChannelDispatch::Email { message, recipient }
            }
            Channel::Telegram => {
                let Some(message) = notification.to_telegram() else {
                    continue;
                };
                ChannelDispatch::Telegram {
                    message,
                    recipient: notifiable.route_notification_for_telegram().unwrap_or_default(),
                }
            }
            Channel::Realtime => {
                let Some(message) = notification.to_realtime() else {
                    continue;
                };
                let recipient = notifiable
                    .route_notification_for_realtime()
                    .unwrap_or_else(|| message.channel.clone());
                ChannelDispatch::Realtime { message, recipient }
            }
            Channel::Custom(name) => {
                tracing::info!(channel = %name, "自定义通知渠道暂无处理器");
                continue;
            }
        };
        dispatches.push(dispatch);
    }
    dispatches
}

/// 通知分发调度器 (NotificationManager)
pub struct NotificationManager;

impl NotificationManager {
    /// 立即分发通知给指定的 `Notifiable` 目标（逐渠道执行，收集全部失败后再返回，避免首个失败短路其余渠道）
    pub async fn send<N, T>(ctx: &AppContext, notifiable: &N, notification: &T) -> Result<()>
    where
        N: Notifiable + ?Sized,
        T: Notification + ?Sized,
    {
        let mut errors = Vec::new();
        for dispatch in resolve_dispatches(notifiable, notification) {
            let res = match dispatch {
                ChannelDispatch::Email { message, recipient } => EmailChannel::send(ctx, &recipient, &message).await,
                ChannelDispatch::Telegram { message, recipient } => {
                    TelegramChannel::send(ctx, &recipient, &message).await
                }
                ChannelDispatch::Realtime { message, recipient } => {
                    RealtimeChannel::send(ctx, &recipient, &message).await
                }
            };
            if let Err(err) = res {
                errors.push(err.to_string());
            }
        }

        if errors.is_empty() {
            Ok(())
        } else {
            Err(Error::string(&format!(
                "One or more notification channels failed: {}",
                errors.join("; ")
            )))
        }
    }
}
