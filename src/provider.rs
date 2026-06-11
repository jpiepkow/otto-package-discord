//! Discord channel provider operations.

use crate::api::{
    DiscordApi, DiscordApiError, DiscordApprovalRequest, DiscordChannelId,
    DiscordCommandRegistration, DiscordCreateThread, DiscordNotification, DiscordSendMessage,
    DiscordThreadId,
};
use crate::correlation::{CorrelationKind, CorrelationRecord, CorrelationStore};
use otto_extension_sdk::channel::{
    AskHumanAwaitParams, AskHumanAwaitResult, ChannelApprovalRequestParams,
    ChannelApprovalRequestResult, ChannelCommandRegisterParams, ChannelCommandRegisterResult,
    ChannelSendParams, ChannelSendResult, ChannelTarget, ChannelThreadParams, ChannelThreadResult,
};
use otto_extension_sdk::ids::ProviderBindingId;
use otto_provider_runtime::errors::{ProviderRuntimeError, ProviderRuntimeResult};
use time::{Duration, OffsetDateTime};

const PROVIDER_NAME: &str = "discord_channel";

/// Host-side configuration for the Discord channel provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscordChannelConfig {
    pub provider_binding_id: ProviderBindingId,
    pub default_correlation_ttl_seconds: u64,
    pub bot_configured: bool,
    pub gateway_configured: bool,
    pub setup_check_channel_id: Option<DiscordChannelId>,
}

/// Discord channel provider generic over fakeable API and correlation storage.
#[derive(Debug, Clone)]
pub struct DiscordChannelProvider<A, C> {
    api: A,
    correlations: C,
    config: DiscordChannelConfig,
}

impl<A, C> DiscordChannelProvider<A, C>
where
    A: DiscordApi,
    C: CorrelationStore,
{
    #[must_use]
    pub fn new(api: A, correlations: C, config: DiscordChannelConfig) -> Self {
        Self {
            api,
            correlations,
            config,
        }
    }

    #[must_use]
    pub const fn api(&self) -> &A {
        &self.api
    }

    #[must_use]
    pub const fn correlations(&self) -> &C {
        &self.correlations
    }

    #[must_use]
    pub const fn config(&self) -> &DiscordChannelConfig {
        &self.config
    }

    /// Sends a Discord channel message.
    ///
    /// # Errors
    ///
    /// Returns a provider-runtime error when the binding is wrong, the request
    /// is invalid, or Discord rejects the API call.
    pub async fn send(
        &self,
        params: ChannelSendParams,
    ) -> ProviderRuntimeResult<ChannelSendResult> {
        self.ensure_target_binding(&params.target)?;
        validate_non_empty("channel reference", &params.target.channel_ref)?;
        validate_non_empty("message body", &params.message.body)?;
        validate_non_empty("correlation id", &params.correlation_id)?;
        let thread_ref = params.target.thread_ref.clone();
        let message_id = self
            .api
            .send_message(DiscordSendMessage {
                channel_id: DiscordChannelId::new(params.target.channel_ref),
                thread_id: thread_ref.clone().map(DiscordThreadId::new),
                body: params.message.body,
                correlation_id: params.correlation_id.clone(),
                metadata: params.message.metadata,
            })
            .await
            .map_err(map_api_error)?;

        Ok(ChannelSendResult {
            message_ref: message_id.to_string(),
            thread_ref,
            correlation_id: params.correlation_id,
        })
    }

    /// Creates or locates a Discord thread.
    ///
    /// # Errors
    ///
    /// Returns a provider-runtime error when the binding is wrong, the request
    /// is invalid, or Discord rejects the API call.
    pub async fn thread(
        &self,
        params: ChannelThreadParams,
    ) -> ProviderRuntimeResult<ChannelThreadResult> {
        self.ensure_target_binding(&params.target)?;
        validate_non_empty("channel reference", &params.target.channel_ref)?;
        validate_non_empty("thread title", &params.title)?;
        validate_non_empty("correlation id", &params.correlation_id)?;
        let thread_id = self
            .api
            .create_thread(DiscordCreateThread {
                channel_id: DiscordChannelId::new(params.target.channel_ref),
                title: params.title,
                correlation_id: params.correlation_id.clone(),
            })
            .await
            .map_err(map_api_error)?;

        Ok(ChannelThreadResult {
            thread_ref: thread_id.to_string(),
            correlation_id: params.correlation_id,
        })
    }

    /// Sends an approval request and stores its correlation record.
    ///
    /// # Errors
    ///
    /// Returns a provider-runtime error when the binding is wrong, the request
    /// is invalid, Discord rejects the API call, or correlation storage fails.
    pub async fn request_approval(
        &self,
        params: ChannelApprovalRequestParams,
    ) -> ProviderRuntimeResult<ChannelApprovalRequestResult> {
        self.ensure_target_binding(&params.target)?;
        validate_non_empty("channel reference", &params.target.channel_ref)?;
        validate_non_empty("approval prompt", &params.prompt.body)?;
        validate_non_empty("approval correlation id", &params.correlation_id)?;
        let thread_ref = params.target.thread_ref.clone();
        let request_ref = self
            .api
            .request_approval_components(DiscordApprovalRequest {
                channel_id: DiscordChannelId::new(params.target.channel_ref),
                thread_id: thread_ref.clone().map(DiscordThreadId::new),
                prompt: params.prompt.body,
                approve_label: params.approve_label,
                deny_label: params.deny_label,
                correlation_id: params.correlation_id.clone(),
            })
            .await
            .map_err(map_api_error)?;
        self.correlations.insert(record(
            params.correlation_id.clone(),
            params.run_id,
            thread_ref,
            Some(request_ref.to_string()),
            CorrelationKind::Approval,
            self.config.default_correlation_ttl_seconds,
        ))?;

        Ok(ChannelApprovalRequestResult {
            request_ref: request_ref.to_string(),
            correlation_id: params.correlation_id,
        })
    }

    /// Registers a structured Discord command.
    ///
    /// # Errors
    ///
    /// Returns a provider-runtime error when the binding is wrong, command
    /// metadata is invalid, or Discord rejects the API call.
    pub async fn register_command(
        &self,
        params: ChannelCommandRegisterParams,
    ) -> ProviderRuntimeResult<ChannelCommandRegisterResult> {
        self.ensure_provider_binding(params.provider_binding_id)?;
        self.ensure_target_binding(&params.target)?;
        validate_non_empty("command name", &params.command_name)?;
        validate_non_empty("command description", &params.description)?;
        let command_ref = self
            .api
            .register_command(DiscordCommandRegistration {
                name: params.command_name,
                description: params.description,
                channel_id: DiscordChannelId::new(params.target.channel_ref),
            })
            .await
            .map_err(map_api_error)?;

        Ok(ChannelCommandRegisterResult {
            command_ref,
            registered: true,
        })
    }

    /// Starts an ask-human request and stores correlation metadata for replies.
    ///
    /// # Errors
    ///
    /// Returns a provider-runtime error when the binding is wrong, the request
    /// is invalid, Discord rejects the send, or correlation storage fails.
    pub async fn await_ask_human(
        &self,
        params: AskHumanAwaitParams,
    ) -> ProviderRuntimeResult<AskHumanAwaitResult> {
        self.ensure_target_binding(&params.target)?;
        validate_non_empty("channel reference", &params.target.channel_ref)?;
        validate_non_empty("ask human prompt", &params.prompt.body)?;
        validate_non_empty("ask human correlation id", &params.correlation_id)?;
        let thread_ref = params.target.thread_ref.clone();
        let message_id = self
            .api
            .send_message(DiscordSendMessage {
                channel_id: DiscordChannelId::new(params.target.channel_ref),
                thread_id: thread_ref.clone().map(DiscordThreadId::new),
                body: params.prompt.body,
                correlation_id: params.correlation_id.clone(),
                metadata: params.prompt.metadata,
            })
            .await
            .map_err(map_api_error)?;
        self.correlations.insert(record(
            params.correlation_id.clone(),
            params.run_id,
            thread_ref,
            Some(message_id.to_string()),
            CorrelationKind::AskHuman,
            params
                .timeout_seconds
                .unwrap_or(self.config.default_correlation_ttl_seconds),
        ))?;

        Ok(AskHumanAwaitResult {
            response_message: None,
            correlation_id: params.correlation_id,
            timed_out: false,
        })
    }

    /// Sends a notification through Discord.
    ///
    /// # Errors
    ///
    /// Returns a provider-runtime error when the binding is wrong, the request
    /// is invalid, or Discord rejects the notification.
    pub async fn notify(
        &self,
        params: ChannelSendParams,
    ) -> ProviderRuntimeResult<ChannelSendResult> {
        self.ensure_target_binding(&params.target)?;
        validate_non_empty("channel reference", &params.target.channel_ref)?;
        validate_non_empty("notification body", &params.message.body)?;
        validate_non_empty("correlation id", &params.correlation_id)?;
        let thread_ref = params.target.thread_ref.clone();
        let message_id = self
            .api
            .send_notification(DiscordNotification {
                channel_id: DiscordChannelId::new(params.target.channel_ref),
                thread_id: thread_ref.clone().map(DiscordThreadId::new),
                body: params.message.body,
                correlation_id: params.correlation_id.clone(),
                metadata: params.message.metadata,
            })
            .await
            .map_err(map_api_error)?;

        Ok(ChannelSendResult {
            message_ref: message_id.to_string(),
            thread_ref,
            correlation_id: params.correlation_id,
        })
    }

    fn ensure_provider_binding(
        &self,
        provider_binding_id: ProviderBindingId,
    ) -> ProviderRuntimeResult<()> {
        if provider_binding_id == self.config.provider_binding_id {
            return Ok(());
        }

        Err(ProviderRuntimeError::Denied {
            reason: "discord channel provider binding mismatch".to_owned(),
        })
    }

    fn ensure_target_binding(&self, target: &ChannelTarget) -> ProviderRuntimeResult<()> {
        self.ensure_provider_binding(target.provider_binding_id)
    }
}

fn record(
    correlation_id: String,
    run_id: otto_extension_sdk::ids::RunId,
    thread_id: Option<String>,
    message_id: Option<String>,
    kind: CorrelationKind,
    ttl_seconds: u64,
) -> CorrelationRecord {
    let created_at = OffsetDateTime::now_utc();
    let ttl = i64::try_from(ttl_seconds).unwrap_or(i64::MAX);
    CorrelationRecord {
        correlation_id,
        run_id,
        thread_id,
        message_id,
        kind,
        created_at,
        expires_at: created_at + Duration::seconds(ttl),
    }
}

fn validate_non_empty(field: &str, value: &str) -> ProviderRuntimeResult<()> {
    if value.trim().is_empty() {
        return Err(ProviderRuntimeError::Denied {
            reason: format!("{field} must not be empty"),
        });
    }

    Ok(())
}

fn map_api_error(error: DiscordApiError) -> ProviderRuntimeError {
    match error {
        DiscordApiError::PermissionDenied { summary } => {
            ProviderRuntimeError::Denied { reason: summary }
        }
        DiscordApiError::IntentMissing { summary } | DiscordApiError::Unavailable { summary } => {
            ProviderRuntimeError::ProviderUnavailable {
                provider: format!("{PROVIDER_NAME}: {summary}"),
            }
        }
        DiscordApiError::InvalidResponse { summary } => {
            ProviderRuntimeError::InvalidProviderResponse { summary }
        }
        DiscordApiError::ExternalIo { summary } => ProviderRuntimeError::ExternalIo { summary },
    }
}
