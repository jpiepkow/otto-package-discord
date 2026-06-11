use futures_util::future::{BoxFuture, FutureExt};
use otto_channel_discord::api::{
    DiscordApi, DiscordApiError, DiscordApprovalRequest, DiscordChannelId,
    DiscordCommandRegistration, DiscordCreateThread, DiscordInteractionId, DiscordMessageId,
    DiscordNotification, DiscordPermissionSet, DiscordSendMessage, DiscordThreadId,
};
use otto_channel_discord::correlation::InMemoryCorrelationStore;
use otto_channel_discord::provider::{DiscordChannelConfig, DiscordChannelProvider};
use otto_channel_discord::setup_check::run_discord_setup_check;
use otto_extension_sdk::channel::{
    AskHumanAwaitParams, ChannelApprovalRequestParams, ChannelCommandRegisterParams,
    ChannelSendParams, ChannelThreadParams, METHOD_CHANNEL_APPROVAL_REQUEST,
    METHOD_CHANNEL_ASK_HUMAN_AWAIT, METHOD_CHANNEL_COMMAND_REGISTER, METHOD_CHANNEL_SEND,
    METHOD_CHANNEL_THREAD,
};
use otto_extension_sdk::extension_ids::{CapabilityId, RoleId, SetupCheckId};
use otto_extension_sdk::ids::ProviderBindingId;
use otto_extension_sdk::protocol::{
    HandshakeParams, HandshakeResult, HealthResult, METHOD_HANDSHAKE, METHOD_HEALTH,
    METHOD_REGISTRATIONS_GET, METHOD_SETUP_CALL, METHOD_SETUP_CHECKS_RUN,
    METHOD_SETUP_FORM_CONFIGURATION, METHOD_SHUTDOWN, RegistrationsResult, SetupCallParams,
    SetupCallResult, SetupCallSpec, SetupCheckRunParams, SetupFormConfigurationParams,
    SetupFormConfigurationResult, ShutdownResult,
};
use otto_extension_sdk::roles::{
    CapabilityDeclaration, ExtensionRegistrations, ExtensionRoleKind, RoleRegistration,
    SetupCheckRegistration,
};
use otto_extension_sdk::rpc::framing::{read_rpc_frame, write_rpc_frame};
use otto_provider_runtime::errors::{ProviderRuntimeError, ProviderRuntimeResult};
use serde::Deserialize;
use serde_json::{Value, json};
use std::str::FromStr;
use tokio::io::{AsyncWrite, AsyncWriteExt};

const PACKAGE_ID: &str = "com.otto.discord";
const ROLE_ID: &str = "role.default.channel.discord";
const SETUP_CHECK_ID: &str = "setup.default.channel.discord.ready";
const CAPABILITY_ID: &str = "cap.default.channel.discord";
const PROVIDER_BINDING_ID: &str = "00000000-0000-0000-0000-000000000031";

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct JsonRpcRequest {
    jsonrpc: String,
    id: Value,
    method: String,
    #[serde(default)]
    params: Option<Value>,
}

#[derive(Debug, Clone, Default)]
struct FakeDiscordApi;

impl DiscordApi for FakeDiscordApi {
    fn send_message(
        &self,
        _request: DiscordSendMessage,
    ) -> BoxFuture<'_, Result<DiscordMessageId, DiscordApiError>> {
        async { Ok(DiscordMessageId::new("fake-message-1")) }.boxed()
    }

    fn create_thread(
        &self,
        _request: DiscordCreateThread,
    ) -> BoxFuture<'_, Result<DiscordThreadId, DiscordApiError>> {
        async { Ok(DiscordThreadId::new("fake-thread-1")) }.boxed()
    }

    fn request_approval_components(
        &self,
        _request: DiscordApprovalRequest,
    ) -> BoxFuture<'_, Result<DiscordInteractionId, DiscordApiError>> {
        async { Ok(DiscordInteractionId::new("fake-interaction-1")) }.boxed()
    }

    fn register_command(
        &self,
        _request: DiscordCommandRegistration,
    ) -> BoxFuture<'_, Result<String, DiscordApiError>> {
        async { Ok("fake-command-1".to_owned()) }.boxed()
    }

    fn send_notification(
        &self,
        _request: DiscordNotification,
    ) -> BoxFuture<'_, Result<DiscordMessageId, DiscordApiError>> {
        async { Ok(DiscordMessageId::new("fake-notification-1")) }.boxed()
    }

    fn fetch_permissions(
        &self,
        _channel_id: DiscordChannelId,
    ) -> BoxFuture<'_, Result<DiscordPermissionSet, DiscordApiError>> {
        async {
            Ok(DiscordPermissionSet {
                slash_commands: true,
                components: true,
                threads: true,
                gateway: true,
            })
        }
        .boxed()
    }
}

type FakeProvider = DiscordChannelProvider<FakeDiscordApi, InMemoryCorrelationStore>;

#[tokio::main]
async fn main() -> std::process::ExitCode {
    match run().await {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("otto-channel-discord error: {error}");
            std::process::ExitCode::from(1)
        }
    }
}

async fn run() -> ProviderRuntimeResult<()> {
    let _fake_mode = fake_mode_enabled();
    let provider = fake_provider()?;
    let mut stdin = tokio::io::stdin();
    let mut stdout = tokio::io::stdout();
    loop {
        let frame = read_rpc_frame(&mut stdin, 64 * 1024).await.map_err(|_| {
            ProviderRuntimeError::ExternalIo {
                summary: "provider JSON-RPC frame read failed".to_owned(),
            }
        })?;
        let request = serde_json::from_value::<JsonRpcRequest>(frame).map_err(|_| {
            ProviderRuntimeError::InvalidProviderResponse {
                summary: "provider JSON-RPC request was malformed".to_owned(),
            }
        })?;
        if request.jsonrpc != "2.0" {
            let response = response(
                request.id,
                Err(ProviderRuntimeError::Denied {
                    reason: "unsupported JSON-RPC version".to_owned(),
                }),
            );
            write_response(&mut stdout, &response).await?;
            continue;
        }
        let should_shutdown = request.method == METHOD_SHUTDOWN;
        let response = handle_request(&provider, request).await;
        write_response(&mut stdout, &response).await?;
        if should_shutdown {
            break;
        }
    }
    Ok(())
}

async fn handle_request(provider: &FakeProvider, request: JsonRpcRequest) -> Value {
    let result = match request.method.as_str() {
        METHOD_HANDSHAKE => handshake(request.params),
        METHOD_HEALTH => Ok(json!(HealthResult {
            healthy: true,
            status: "ok".to_owned(),
            reason: None,
        })),
        METHOD_SETUP_CHECKS_RUN => match decode_params::<SetupCheckRunParams>(request.params) {
            Ok(params) => Ok(json!(
                run_discord_setup_check(params.setup_check_id, provider).await
            )),
            Err(error) => Err(error),
        },
        METHOD_SETUP_FORM_CONFIGURATION => setup_form_configuration(request.params),
        METHOD_SETUP_CALL => setup_call(provider, request.params).await,
        METHOD_REGISTRATIONS_GET => Ok(json!(RegistrationsResult {
            registrations: registrations(),
        })),
        METHOD_CHANNEL_SEND => match decode_params::<ChannelSendParams>(request.params) {
            Ok(params) => provider.send(params).await.map(|result| json!(result)),
            Err(error) => Err(error),
        },
        METHOD_CHANNEL_THREAD => match decode_params::<ChannelThreadParams>(request.params) {
            Ok(params) => provider.thread(params).await.map(|result| json!(result)),
            Err(error) => Err(error),
        },
        METHOD_CHANNEL_APPROVAL_REQUEST => {
            match decode_params::<ChannelApprovalRequestParams>(request.params) {
                Ok(params) => provider
                    .request_approval(params)
                    .await
                    .map(|result| json!(result)),
                Err(error) => Err(error),
            }
        }
        METHOD_CHANNEL_COMMAND_REGISTER => {
            match decode_params::<ChannelCommandRegisterParams>(request.params) {
                Ok(params) => provider
                    .register_command(params)
                    .await
                    .map(|result| json!(result)),
                Err(error) => Err(error),
            }
        }
        METHOD_CHANNEL_ASK_HUMAN_AWAIT => {
            match decode_params::<AskHumanAwaitParams>(request.params) {
                Ok(params) => provider
                    .await_ask_human(params)
                    .await
                    .map(|result| json!(result)),
                Err(error) => Err(error),
            }
        }
        METHOD_SHUTDOWN => Ok(json!(ShutdownResult { accepted: true })),
        _ => Err(ProviderRuntimeError::Denied {
            reason: "unknown provider method".to_owned(),
        }),
    };
    response(request.id, result)
}

fn fake_provider() -> ProviderRuntimeResult<FakeProvider> {
    let provider_binding_id = ProviderBindingId::from_str(PROVIDER_BINDING_ID).map_err(|_| {
        ProviderRuntimeError::SetupCheckFailed {
            summary: "fixed discord provider binding is invalid".to_owned(),
        }
    })?;
    Ok(DiscordChannelProvider::new(
        FakeDiscordApi,
        InMemoryCorrelationStore::default(),
        DiscordChannelConfig {
            provider_binding_id,
            default_correlation_ttl_seconds: 60,
            bot_configured: true,
            gateway_configured: true,
            setup_check_channel_id: Some(DiscordChannelId::new("fake-setup-channel")),
        },
    ))
}

fn handshake(params: Option<Value>) -> ProviderRuntimeResult<Value> {
    let params = decode_params::<HandshakeParams>(params)?;
    if params.package_id.as_str() != PACKAGE_ID {
        return Err(ProviderRuntimeError::Denied {
            reason: "handshake package id mismatch".to_owned(),
        });
    }
    Ok(json!(HandshakeResult {
        protocol_version: params.protocol_version,
        package_id: params.package_id,
        display_name: "Default Discord Channel".to_owned(),
    }))
}

fn setup_form_configuration(params: Option<Value>) -> ProviderRuntimeResult<Value> {
    let _params = decode_params::<SetupFormConfigurationParams>(params)?;
    let form = json!({
        "form_id": "discord_channel_setup",
        "title": "Discord channel",
        "description": "Configure the Discord channel provider used for human-facing messages and approvals.",
        "fields": [
            {
                "name": "provider_binding_id",
                "label": "Provider binding ID",
                "kind": "text",
                "required": true,
                "readonly": true,
                "default": PROVIDER_BINDING_ID,
                "description": "Stable channel provider binding Otto uses internally."
            },
            {
                "name": "bot_token",
                "label": "Bot token",
                "kind": "password",
                "required": false,
                "x-otto-credential-target": "bot_token_ref",
                "description": "Discord bot token used by a real Discord channel provider."
            },
            {
                "name": "setup_check_channel_id",
                "label": "Setup check channel ID",
                "kind": "text",
                "required": false,
                "default": "fake-setup-channel",
                "description": "Channel used for setup diagnostics and test messages."
            }
        ],
        "fixture": {
            "provider_binding_id": PROVIDER_BINDING_ID,
            "setup_check_channel_id": "fake-setup-channel"
        }
    });
    Ok(json!(SetupFormConfigurationResult {
        form,
        calls: vec![SetupCallSpec {
            id: "check_ready".to_owned(),
            kind: "check".to_owned(),
            display_name: "Check Discord channel".to_owned(),
            description: Some(
                "Runs package setup checks for the Discord channel provider.".to_owned()
            ),
            input_schema: None,
            output_schema: None,
            blocks_continue: false,
        }],
    }))
}

async fn setup_call(
    provider: &FakeProvider,
    params: Option<Value>,
) -> ProviderRuntimeResult<Value> {
    let params = decode_params::<SetupCallParams>(params)?;
    match params.call_id.as_str() {
        "check_ready" => {
            let result = run_discord_setup_check(
                SetupCheckId::new(SETUP_CHECK_ID).expect("valid setup check id"),
                provider,
            )
            .await;
            Ok(json!(SetupCallResult {
                status: if result.ok {
                    "ok".to_owned()
                } else {
                    "invalid".to_owned()
                },
                message: result.message,
                output: result.details,
            }))
        }
        _ => Err(ProviderRuntimeError::Denied {
            reason: "unknown setup call".to_owned(),
        }),
    }
}

fn registrations() -> ExtensionRegistrations {
    let capability = CapabilityId::new(CAPABILITY_ID).expect("valid capability id");
    ExtensionRegistrations {
        roles: vec![RoleRegistration {
            id: RoleId::new(ROLE_ID).expect("valid role id"),
            kind: ExtensionRoleKind::ChannelProvider,
            display_name: "Default Discord channel".to_owned(),
            capabilities: vec![capability.clone()],
        }],
        setup_checks: vec![SetupCheckRegistration {
            id: SetupCheckId::new(SETUP_CHECK_ID).expect("valid setup check id"),
            display_name: "Discord channel ready".to_owned(),
            output_schema: None,
            required_capabilities: vec![capability.clone()],
        }],
        capabilities: vec![CapabilityDeclaration {
            id: capability,
            mode: otto_extension_sdk::grants::CapabilityMode::Read,
            description: "Use the default Discord channel provider".to_owned(),
        }],
        schemas: Vec::new(),
        tools: Vec::new(),
        triggers: Vec::new(),
        ui_forms: Vec::new(),
        migrations: Vec::new(),
        redaction: Vec::new(),
    }
}

fn decode_params<T>(params: Option<Value>) -> ProviderRuntimeResult<T>
where
    T: serde::de::DeserializeOwned,
{
    serde_json::from_value(params.unwrap_or(Value::Null)).map_err(|_| {
        ProviderRuntimeError::InvalidProviderResponse {
            summary: "provider request params did not match method".to_owned(),
        }
    })
}

#[allow(clippy::needless_pass_by_value)]
fn response(id: Value, result: ProviderRuntimeResult<Value>) -> Value {
    match result {
        Ok(result) => json!({ "jsonrpc": "2.0", "id": id, "result": result }),
        Err(error) => json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": {
                "code": -32000,
                "message": error.code()
            }
        }),
    }
}

async fn write_response<W>(writer: &mut W, response: &Value) -> ProviderRuntimeResult<()>
where
    W: AsyncWrite + Unpin,
{
    write_rpc_frame(writer, response)
        .await
        .map_err(|_| ProviderRuntimeError::ExternalIo {
            summary: "provider JSON-RPC frame write failed".to_owned(),
        })?;
    writer
        .flush()
        .await
        .map_err(|_| ProviderRuntimeError::ExternalIo {
            summary: "provider JSON-RPC flush failed".to_owned(),
        })
}

fn fake_mode_enabled() -> bool {
    std::env::var("OTTO_PROVIDER_FAKE").is_ok_and(|value| value == "1")
        || std::env::args().any(|arg| arg == "--fake")
}
