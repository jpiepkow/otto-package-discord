//! Discord channel setup-check result builder.

use crate::api::{DiscordApi, DiscordApiError, DiscordPermissionSet};
use crate::correlation::CorrelationStore;
use crate::provider::DiscordChannelProvider;
use otto_extension_sdk::extension_ids::SetupCheckId;
use otto_extension_sdk::protocol::SetupCheckRunResult;
use serde_json::{Value, json};

const STATUS_INTENT_MISSING: &str = "intent_missing";
const STATUS_OK: &str = "ok";
const STATUS_PERMISSION_DENIED: &str = "permission_denied";
const STATUS_TOKEN_ABSENT: &str = "token_absent";
const STATUS_UNAVAILABLE: &str = "unavailable";

/// Runs Discord setup diagnostics through the provider's fakeable API boundary.
pub async fn run_discord_setup_check<A, C>(
    setup_check_id: SetupCheckId,
    provider: &DiscordChannelProvider<A, C>,
) -> SetupCheckRunResult
where
    A: DiscordApi,
    C: CorrelationStore,
{
    let mut details = base_details(
        provider.config().bot_configured,
        provider.config().gateway_configured,
    );
    if !provider.config().bot_configured {
        details["status"] = json!(STATUS_TOKEN_ABSENT);
        return setup_result(
            setup_check_id,
            false,
            Some("discord channel bot is not configured".to_owned()),
            details,
        );
    }
    if !provider.config().gateway_configured {
        details["status"] = json!(STATUS_INTENT_MISSING);
        return setup_result(
            setup_check_id,
            false,
            Some("discord gateway configuration is incomplete".to_owned()),
            details,
        );
    }
    let Some(channel_id) = provider.config().setup_check_channel_id.clone() else {
        details["status"] = json!(STATUS_UNAVAILABLE);
        return setup_result(
            setup_check_id,
            false,
            Some("discord setup check channel is not configured".to_owned()),
            details,
        );
    };

    match provider.api().fetch_permissions(channel_id).await {
        Ok(permissions) => setup_from_permissions(setup_check_id, details, permissions),
        Err(error) => setup_from_error(setup_check_id, details, &error),
    }
}

fn setup_from_permissions(
    setup_check_id: SetupCheckId,
    mut details: Value,
    permissions: DiscordPermissionSet,
) -> SetupCheckRunResult {
    details["slash_commands_available"] = json!(permissions.slash_commands);
    details["components_available"] = json!(permissions.components);
    details["thread_permissions"] = json!(permissions.threads);
    if !permissions.gateway {
        details["gateway_configured"] = json!(false);
        details["status"] = json!(STATUS_INTENT_MISSING);
        return setup_result(
            setup_check_id,
            false,
            Some("discord gateway intent is unavailable".to_owned()),
            details,
        );
    }
    if !permissions.slash_commands || !permissions.components || !permissions.threads {
        details["status"] = json!(STATUS_PERMISSION_DENIED);
        return setup_result(
            setup_check_id,
            false,
            Some("discord channel permissions are incomplete".to_owned()),
            details,
        );
    }

    details["status"] = json!(STATUS_OK);
    setup_result(
        setup_check_id,
        true,
        Some("discord channel provider ready".to_owned()),
        details,
    )
}

fn setup_from_error(
    setup_check_id: SetupCheckId,
    mut details: Value,
    error: &DiscordApiError,
) -> SetupCheckRunResult {
    let status = match error {
        DiscordApiError::PermissionDenied { .. } => STATUS_PERMISSION_DENIED,
        DiscordApiError::IntentMissing { .. } => STATUS_INTENT_MISSING,
        DiscordApiError::Unavailable { .. }
        | DiscordApiError::InvalidResponse { .. }
        | DiscordApiError::ExternalIo { .. } => STATUS_UNAVAILABLE,
    };
    details["status"] = json!(status);
    setup_result(
        setup_check_id,
        false,
        Some("discord channel provider unavailable".to_owned()),
        details,
    )
}

fn base_details(bot_configured: bool, gateway_configured: bool) -> Value {
    json!({
        "provider": "discord_channel",
        "status": STATUS_UNAVAILABLE,
        "bot_configured": bot_configured,
        "gateway_configured": gateway_configured,
        "slash_commands_available": false,
        "components_available": false,
        "thread_permissions": false,
        "message_content_required": false,
    })
}

fn setup_result(
    setup_check_id: SetupCheckId,
    ok: bool,
    message: Option<String>,
    details: Value,
) -> SetupCheckRunResult {
    SetupCheckRunResult {
        setup_check_id,
        ok,
        message,
        details,
    }
}
