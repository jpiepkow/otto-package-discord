use futures_util::future::{BoxFuture, FutureExt};
use otto_channel_discord::api::{
    DiscordApi, DiscordApiError, DiscordApprovalRequest, DiscordChannelId,
    DiscordCommandRegistration, DiscordCreateThread, DiscordInteractionId, DiscordMessageId,
    DiscordNotification, DiscordPermissionSet, DiscordSendMessage, DiscordThreadId,
};
use otto_channel_discord::correlation::{CorrelationKind, InMemoryCorrelationStore};
use otto_channel_discord::events::{
    ChannelInboundEvent, SyntheticButtonInteraction, SyntheticCommandInteraction,
    SyntheticModalInteraction, normalize_button_interaction, normalize_command_interaction,
    normalize_modal_interaction,
};
use otto_channel_discord::provider::{DiscordChannelConfig, DiscordChannelProvider};
use otto_channel_discord::setup_check::run_discord_setup_check;
use otto_extension_sdk::channel::{
    AskHumanAwaitParams, ChannelApprovalRequestParams, ChannelCommandRegisterParams,
    ChannelMessage, ChannelMessageFormat, ChannelSendParams, ChannelTarget, ChannelThreadParams,
};
use otto_extension_sdk::extension_ids::SetupCheckId;
use otto_extension_sdk::ids::{GrantId, ProviderBindingId, RunId};
use serde_json::json;
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};

#[derive(Debug, Clone)]
struct FakeDiscordApi {
    operations: Arc<Mutex<Vec<String>>>,
    permissions: Arc<Mutex<Result<DiscordPermissionSet, DiscordApiError>>>,
}

impl FakeDiscordApi {
    fn with_permissions(permissions: DiscordPermissionSet) -> Self {
        Self {
            permissions: Arc::new(Mutex::new(Ok(permissions))),
            ..Self::default()
        }
    }

    fn operations(&self) -> Vec<String> {
        self.operations
            .lock()
            .expect("fake records are available")
            .clone()
    }

    fn record(&self, operation: impl Into<String>) {
        self.operations
            .lock()
            .expect("fake records are available")
            .push(operation.into());
    }
}

impl DiscordApi for FakeDiscordApi {
    fn send_message(
        &self,
        request: DiscordSendMessage,
    ) -> BoxFuture<'_, Result<DiscordMessageId, DiscordApiError>> {
        self.record(format!("send:{}", request.channel_id));
        async { Ok(DiscordMessageId::new("message-1")) }.boxed()
    }

    fn create_thread(
        &self,
        request: DiscordCreateThread,
    ) -> BoxFuture<'_, Result<DiscordThreadId, DiscordApiError>> {
        self.record(format!("thread:{}", request.channel_id));
        async { Ok(DiscordThreadId::new("thread-1")) }.boxed()
    }

    fn request_approval_components(
        &self,
        request: DiscordApprovalRequest,
    ) -> BoxFuture<'_, Result<DiscordInteractionId, DiscordApiError>> {
        self.record(format!("interaction:{}", request.correlation_id));
        async { Ok(DiscordInteractionId::new("interaction-1")) }.boxed()
    }

    fn register_command(
        &self,
        request: DiscordCommandRegistration,
    ) -> BoxFuture<'_, Result<String, DiscordApiError>> {
        self.record(format!("command:{}", request.name));
        async { Ok("command-ref-1".to_owned()) }.boxed()
    }

    fn send_notification(
        &self,
        request: DiscordNotification,
    ) -> BoxFuture<'_, Result<DiscordMessageId, DiscordApiError>> {
        self.record(format!("notify:{}", request.channel_id));
        async { Ok(DiscordMessageId::new("notification-1")) }.boxed()
    }

    fn fetch_permissions(
        &self,
        channel_id: DiscordChannelId,
    ) -> BoxFuture<'_, Result<DiscordPermissionSet, DiscordApiError>> {
        self.record(format!("permissions:{channel_id}"));
        let result = self
            .permissions
            .lock()
            .expect("fake permissions are available")
            .clone();
        async move { result }.boxed()
    }
}

impl Default for FakeDiscordApi {
    fn default() -> Self {
        Self {
            operations: Arc::new(Mutex::new(Vec::new())),
            permissions: Arc::new(Mutex::new(Ok(DiscordPermissionSet {
                slash_commands: true,
                components: true,
                threads: true,
                gateway: true,
            }))),
        }
    }
}

#[tokio::test]
async fn api_events_fake_discord_api_records_boundary_calls() {
    let fake = FakeDiscordApi::default();
    let channel_id = DiscordChannelId::new("channel-1");

    fake.send_message(DiscordSendMessage {
        channel_id: channel_id.clone(),
        thread_id: None,
        body: "hello".to_owned(),
        correlation_id: "send-correlation".to_owned(),
        metadata: json!({"source": "test"}),
    })
    .await
    .expect("send succeeds");
    fake.create_thread(DiscordCreateThread {
        channel_id: channel_id.clone(),
        title: "debug thread".to_owned(),
        correlation_id: "thread-correlation".to_owned(),
    })
    .await
    .expect("thread succeeds");
    fake.request_approval_components(DiscordApprovalRequest {
        channel_id: channel_id.clone(),
        thread_id: Some(DiscordThreadId::new("thread-1")),
        prompt: "approve?".to_owned(),
        approve_label: "Approve".to_owned(),
        deny_label: "Deny".to_owned(),
        correlation_id: "approval-correlation".to_owned(),
    })
    .await
    .expect("approval succeeds");
    fake.register_command(DiscordCommandRegistration {
        name: "otto".to_owned(),
        description: "Open Otto command surface".to_owned(),
        channel_id: channel_id.clone(),
    })
    .await
    .expect("command succeeds");
    fake.send_notification(DiscordNotification {
        channel_id: channel_id.clone(),
        thread_id: None,
        body: "done".to_owned(),
        correlation_id: "notify-correlation".to_owned(),
        metadata: json!({"kind": "completion"}),
    })
    .await
    .expect("notification succeeds");
    fake.fetch_permissions(channel_id)
        .await
        .expect("permission fetch succeeds");

    assert_eq!(
        fake.operations(),
        vec![
            "send:channel-1",
            "thread:channel-1",
            "interaction:approval-correlation",
            "command:otto",
            "notify:channel-1",
            "permissions:channel-1",
        ]
    );
}

#[test]
fn api_events_synthetic_interactions_normalize_to_provider_events() {
    let command = normalize_command_interaction(SyntheticCommandInteraction {
        command_name: "otto".to_owned(),
        user_id: "user-1".to_owned(),
        channel_id: DiscordChannelId::new("channel-1"),
        thread_id: Some(DiscordThreadId::new("thread-1")),
        options: BTreeMap::from([("mode".to_owned(), "status".to_owned())]),
        correlation_id: Some("command-correlation".to_owned()),
    });
    assert_eq!(
        command,
        ChannelInboundEvent::Command {
            command_name: "otto".to_owned(),
            user_id: "user-1".to_owned(),
            channel_id: "channel-1".to_owned(),
            thread_id: Some("thread-1".to_owned()),
            options: BTreeMap::from([("mode".to_owned(), "status".to_owned())]),
            correlation_id: Some("command-correlation".to_owned()),
        }
    );

    let approval = normalize_button_interaction(SyntheticButtonInteraction {
        custom_id: "otto:approval:approval-correlation:approve".to_owned(),
        user_id: "user-2".to_owned(),
    })
    .expect("approval button normalizes");
    assert_eq!(
        approval,
        ChannelInboundEvent::Approval {
            correlation_id: "approval-correlation".to_owned(),
            approved: true,
            user_id: "user-2".to_owned(),
        }
    );

    let reply = normalize_modal_interaction(SyntheticModalInteraction {
        custom_id: "otto:ask_human:ask-correlation".to_owned(),
        user_id: "user-3".to_owned(),
        message_id: DiscordMessageId::new("message-2"),
        answer_summary: "bounded answer summary".to_owned(),
    })
    .expect("ask human modal normalizes");
    assert_eq!(
        reply,
        ChannelInboundEvent::AskHumanReply {
            correlation_id: "ask-correlation".to_owned(),
            user_id: "user-3".to_owned(),
            message_ref: "message-2".to_owned(),
            answer_summary: "bounded answer summary".to_owned(),
        }
    );
}

#[test]
fn api_events_required_tests_use_only_synthetic_inputs() {
    let command = SyntheticCommandInteraction {
        command_name: "otto".to_owned(),
        user_id: "user-1".to_owned(),
        channel_id: DiscordChannelId::new("channel-1"),
        thread_id: None,
        options: BTreeMap::new(),
        correlation_id: None,
    };

    let event = normalize_command_interaction(command);

    assert!(matches!(event, ChannelInboundEvent::Command { .. }));
}

fn message(body: &str) -> ChannelMessage {
    ChannelMessage {
        format: ChannelMessageFormat::Markdown,
        body: body.to_owned(),
        metadata: json!({"test": true}),
    }
}

fn target(provider_binding_id: ProviderBindingId, thread_ref: Option<&str>) -> ChannelTarget {
    ChannelTarget {
        provider_binding_id,
        channel_ref: "channel-1".to_owned(),
        thread_ref: thread_ref.map(str::to_owned),
    }
}

fn provider(
    api: FakeDiscordApi,
    provider_binding_id: ProviderBindingId,
) -> DiscordChannelProvider<FakeDiscordApi, InMemoryCorrelationStore> {
    DiscordChannelProvider::new(
        api,
        InMemoryCorrelationStore::default(),
        DiscordChannelConfig {
            provider_binding_id,
            default_correlation_ttl_seconds: 300,
            bot_configured: true,
            gateway_configured: true,
            setup_check_channel_id: Some(DiscordChannelId::new("channel-1")),
        },
    )
}

#[tokio::test]
async fn provider_operations_send_and_thread_return_provider_neutral_refs() {
    let fake = FakeDiscordApi::default();
    let provider_binding_id = ProviderBindingId::new();
    let provider = provider(fake.clone(), provider_binding_id);
    let run_id = RunId::new();
    let grant_id = GrantId::new();

    let send = provider
        .send(ChannelSendParams {
            run_id,
            grant_id,
            target: target(provider_binding_id, Some("thread-9")),
            message: message("hello discord"),
            correlation_id: "send-correlation".to_owned(),
        })
        .await
        .expect("send succeeds");
    let thread = provider
        .thread(ChannelThreadParams {
            run_id,
            grant_id,
            target: target(provider_binding_id, None),
            title: "debug thread".to_owned(),
            correlation_id: "thread-correlation".to_owned(),
        })
        .await
        .expect("thread succeeds");

    assert_eq!(send.message_ref, "message-1");
    assert_eq!(send.thread_ref.as_deref(), Some("thread-9"));
    assert_eq!(send.correlation_id, "send-correlation");
    assert_eq!(thread.thread_ref, "thread-1");
    assert_eq!(thread.correlation_id, "thread-correlation");
    assert_eq!(
        fake.operations(),
        vec!["send:channel-1", "thread:channel-1"]
    );
}

#[tokio::test]
async fn provider_operations_approval_request_stores_and_resolves_button_choices() {
    let fake = FakeDiscordApi::default();
    let provider_binding_id = ProviderBindingId::new();
    let provider = provider(fake.clone(), provider_binding_id);
    let run_id = RunId::new();

    let result = provider
        .request_approval(ChannelApprovalRequestParams {
            run_id,
            grant_id: GrantId::new(),
            target: target(provider_binding_id, Some("thread-1")),
            prompt: message("approve this action"),
            approve_label: "Approve".to_owned(),
            deny_label: "Deny".to_owned(),
            correlation_id: "approval-correlation".to_owned(),
        })
        .await
        .expect("approval request succeeds");

    let stored = provider
        .correlations()
        .get("approval-correlation")
        .expect("lookup succeeds")
        .expect("approval correlation is stored");
    assert_eq!(result.request_ref, "interaction-1");
    assert_eq!(stored.kind, CorrelationKind::Approval);
    assert_eq!(stored.run_id, run_id);
    assert_eq!(stored.thread_id.as_deref(), Some("thread-1"));

    let approved_event = normalize_button_interaction(SyntheticButtonInteraction {
        custom_id: "otto:approval:approval-correlation:approve".to_owned(),
        user_id: "user-1".to_owned(),
    })
    .expect("button normalizes");
    let approved = provider
        .correlations()
        .resolve_approval_event(&approved_event)
        .expect("approval resolves")
        .expect("approval matches");
    assert!(approved.approved);
    assert_eq!(approved.run_id, run_id);

    provider
        .correlations()
        .insert(stored.with_correlation_id("denial-correlation"))
        .expect("denial correlation stores");
    let denied_event = normalize_button_interaction(SyntheticButtonInteraction {
        custom_id: "otto:approval:denial-correlation:deny".to_owned(),
        user_id: "user-2".to_owned(),
    })
    .expect("button normalizes");
    let denied = provider
        .correlations()
        .resolve_approval_event(&denied_event)
        .expect("denial resolves")
        .expect("denial matches");
    assert!(!denied.approved);
}

#[tokio::test]
async fn provider_operations_ask_human_reply_matches_only_stored_correlation() {
    let fake = FakeDiscordApi::default();
    let provider_binding_id = ProviderBindingId::new();
    let provider = provider(fake, provider_binding_id);
    let run_id = RunId::new();

    let result = provider
        .await_ask_human(AskHumanAwaitParams {
            run_id,
            grant_id: GrantId::new(),
            target: target(provider_binding_id, Some("thread-1")),
            prompt: message("what happened?"),
            correlation_id: "ask-correlation".to_owned(),
            timeout_seconds: Some(60),
        })
        .await
        .expect("ask human request succeeds");

    assert!(!result.timed_out);
    assert!(result.response_message.is_none());
    assert_eq!(result.correlation_id, "ask-correlation");

    let stored = provider
        .correlations()
        .get("ask-correlation")
        .expect("lookup succeeds")
        .expect("ask correlation is stored");
    assert_eq!(stored.kind, CorrelationKind::AskHuman);
    assert_eq!(stored.run_id, run_id);
    assert_eq!(stored.thread_id.as_deref(), Some("thread-1"));
    assert_eq!(stored.message_id.as_deref(), Some("message-1"));

    let missing = normalize_modal_interaction(SyntheticModalInteraction {
        custom_id: "otto:ask_human:other-correlation".to_owned(),
        user_id: "user-2".to_owned(),
        message_id: DiscordMessageId::new("message-2"),
        answer_summary: "not for this run".to_owned(),
    })
    .expect("modal normalizes");
    assert!(
        provider
            .correlations()
            .resolve_ask_human_event(&missing)
            .expect("lookup succeeds")
            .is_none()
    );

    let reply = normalize_modal_interaction(SyntheticModalInteraction {
        custom_id: "otto:ask_human:ask-correlation".to_owned(),
        user_id: "user-1".to_owned(),
        message_id: DiscordMessageId::new("message-1"),
        answer_summary: "investigation complete".to_owned(),
    })
    .expect("modal normalizes");
    let resolved = provider
        .correlations()
        .resolve_ask_human_event(&reply)
        .expect("reply resolves")
        .expect("reply matches");
    assert_eq!(resolved.run_id, run_id);
    assert_eq!(resolved.answer_summary, "investigation complete");
}

#[tokio::test]
async fn provider_operations_registers_commands_and_notifications() {
    let fake = FakeDiscordApi::default();
    let provider_binding_id = ProviderBindingId::new();
    let provider = provider(fake.clone(), provider_binding_id);

    let command = provider
        .register_command(ChannelCommandRegisterParams {
            provider_binding_id,
            command_name: "otto".to_owned(),
            description: "Open Otto command surface".to_owned(),
            target: target(provider_binding_id, None),
        })
        .await
        .expect("command registration succeeds");
    let notification = provider
        .notify(ChannelSendParams {
            run_id: RunId::new(),
            grant_id: GrantId::new(),
            target: target(provider_binding_id, None),
            message: message("run completed"),
            correlation_id: "notify-correlation".to_owned(),
        })
        .await
        .expect("notification succeeds");

    assert!(command.registered);
    assert_eq!(command.command_ref, "command-ref-1");
    assert_eq!(notification.message_ref, "notification-1");
    assert_eq!(fake.operations(), vec!["command:otto", "notify:channel-1"]);
}

#[tokio::test]
async fn setup_check_healthy_fake_reports_ok_with_permission_details() {
    let fake = FakeDiscordApi::default();
    let provider_binding_id = ProviderBindingId::new();
    let provider = provider(fake.clone(), provider_binding_id);
    let setup_check_id = SetupCheckId::new("discord-channel").expect("valid setup check id");

    let result = run_discord_setup_check(setup_check_id.clone(), &provider).await;

    assert!(result.ok);
    assert_eq!(result.setup_check_id, setup_check_id);
    assert_eq!(result.details["status"], "ok");
    assert_eq!(result.details["bot_configured"], true);
    assert_eq!(result.details["gateway_configured"], true);
    assert_eq!(result.details["slash_commands_available"], true);
    assert_eq!(result.details["components_available"], true);
    assert_eq!(result.details["thread_permissions"], true);
    assert_eq!(result.details["message_content_required"], false);
    assert_eq!(fake.operations(), vec!["permissions:channel-1"]);
}

#[tokio::test]
async fn setup_check_missing_config_reports_token_absent_without_permission_probe() {
    let fake = FakeDiscordApi::default();
    let provider_binding_id = ProviderBindingId::new();
    let provider = DiscordChannelProvider::new(
        fake.clone(),
        InMemoryCorrelationStore::default(),
        DiscordChannelConfig {
            provider_binding_id,
            default_correlation_ttl_seconds: 300,
            bot_configured: false,
            gateway_configured: true,
            setup_check_channel_id: Some(DiscordChannelId::new("channel-1")),
        },
    );
    let setup_check_id = SetupCheckId::new("discord-channel").expect("valid setup check id");

    let result = run_discord_setup_check(setup_check_id, &provider).await;

    assert!(!result.ok);
    assert_eq!(result.details["status"], "token_absent");
    assert_eq!(result.details["bot_configured"], false);
    assert_eq!(result.details["message_content_required"], false);
    assert!(fake.operations().is_empty());
}

#[tokio::test]
async fn setup_check_missing_command_or_component_permissions_reports_denied() {
    let fake = FakeDiscordApi::with_permissions(DiscordPermissionSet {
        slash_commands: false,
        components: false,
        threads: true,
        gateway: true,
    });
    let provider_binding_id = ProviderBindingId::new();
    let provider = provider(fake, provider_binding_id);
    let setup_check_id = SetupCheckId::new("discord-channel").expect("valid setup check id");

    let result = run_discord_setup_check(setup_check_id, &provider).await;

    assert!(!result.ok);
    assert_eq!(result.details["status"], "permission_denied");
    assert_eq!(result.details["slash_commands_available"], false);
    assert_eq!(result.details["components_available"], false);
    assert_eq!(result.details["thread_permissions"], true);
    assert_eq!(result.details["message_content_required"], false);
}
