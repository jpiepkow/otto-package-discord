//! Fakeable Discord API boundary for channel operations.

use futures_util::future::BoxFuture;
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::fmt;
use thiserror::Error;

macro_rules! discord_id {
    ($name:ident) => {
        #[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
        #[serde(transparent)]
        pub struct $name(String);

        impl $name {
            #[must_use]
            pub fn new(value: impl Into<String>) -> Self {
                Self(value.into())
            }

            #[must_use]
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }

        impl fmt::Display for $name {
            fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
                formatter.write_str(&self.0)
            }
        }
    };
}

discord_id!(DiscordChannelId);
discord_id!(DiscordMessageId);
discord_id!(DiscordThreadId);
discord_id!(DiscordInteractionId);

/// Async boundary over Discord REST/Gateway operations.
pub trait DiscordApi: Send + Sync {
    fn send_message(
        &self,
        request: DiscordSendMessage,
    ) -> BoxFuture<'_, Result<DiscordMessageId, DiscordApiError>>;

    fn create_thread(
        &self,
        request: DiscordCreateThread,
    ) -> BoxFuture<'_, Result<DiscordThreadId, DiscordApiError>>;

    fn request_approval_components(
        &self,
        request: DiscordApprovalRequest,
    ) -> BoxFuture<'_, Result<DiscordInteractionId, DiscordApiError>>;

    fn register_command(
        &self,
        request: DiscordCommandRegistration,
    ) -> BoxFuture<'_, Result<String, DiscordApiError>>;

    fn send_notification(
        &self,
        request: DiscordNotification,
    ) -> BoxFuture<'_, Result<DiscordMessageId, DiscordApiError>>;

    fn fetch_permissions(
        &self,
        channel_id: DiscordChannelId,
    ) -> BoxFuture<'_, Result<DiscordPermissionSet, DiscordApiError>>;
}

/// Normalized Discord message send request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct DiscordSendMessage {
    pub channel_id: DiscordChannelId,
    pub thread_id: Option<DiscordThreadId>,
    pub body: String,
    pub correlation_id: String,
    pub metadata: Value,
}

/// Normalized Discord thread create request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct DiscordCreateThread {
    pub channel_id: DiscordChannelId,
    pub title: String,
    pub correlation_id: String,
}

/// Normalized approval component request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct DiscordApprovalRequest {
    pub channel_id: DiscordChannelId,
    pub thread_id: Option<DiscordThreadId>,
    pub prompt: String,
    pub approve_label: String,
    pub deny_label: String,
    pub correlation_id: String,
}

/// Normalized slash-command registration request.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct DiscordCommandRegistration {
    pub name: String,
    pub description: String,
    pub channel_id: DiscordChannelId,
}

/// Normalized Discord notification request.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub struct DiscordNotification {
    pub channel_id: DiscordChannelId,
    pub thread_id: Option<DiscordThreadId>,
    pub body: String,
    pub correlation_id: String,
    pub metadata: Value,
}

/// Permission and intent summary needed by setup checks and provider gates.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
#[allow(clippy::struct_excessive_bools)]
pub struct DiscordPermissionSet {
    pub slash_commands: bool,
    pub components: bool,
    pub threads: bool,
    pub gateway: bool,
}

/// Discord API failures mapped at the provider boundary.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum DiscordApiError {
    #[error("discord permission denied: {summary}")]
    PermissionDenied { summary: String },
    #[error("discord gateway intent missing: {summary}")]
    IntentMissing { summary: String },
    #[error("discord unavailable: {summary}")]
    Unavailable { summary: String },
    #[error("discord response invalid: {summary}")]
    InvalidResponse { summary: String },
    #[error("discord external I/O failed: {summary}")]
    ExternalIo { summary: String },
}
