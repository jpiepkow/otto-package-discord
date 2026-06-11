//! Provider-neutral inbound event normalization for Discord interactions.

use crate::api::{DiscordChannelId, DiscordMessageId, DiscordThreadId};
use std::collections::BTreeMap;
use thiserror::Error;

const APPROVAL_CUSTOM_ID_PREFIX: &str = "otto:approval:";
const ASK_HUMAN_CUSTOM_ID_PREFIX: &str = "otto:ask_human:";
const BUTTON_APPROVE: &str = "approve";
const BUTTON_DENY: &str = "deny";
const MAX_SUMMARY_CHARS: usize = 240;

/// Provider-neutral inbound event emitted by the Discord channel provider.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ChannelInboundEvent {
    Command {
        command_name: String,
        user_id: String,
        channel_id: String,
        thread_id: Option<String>,
        options: BTreeMap<String, String>,
        correlation_id: Option<String>,
    },
    Approval {
        correlation_id: String,
        approved: bool,
        user_id: String,
    },
    AskHumanReply {
        correlation_id: String,
        user_id: String,
        message_ref: String,
        answer_summary: String,
    },
    Message {
        channel_id: String,
        thread_id: Option<String>,
        message_ref: String,
        author_id: String,
        content_summary: String,
    },
}

/// Provider-owned synthetic slash command input used by tests and adapters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyntheticCommandInteraction {
    pub command_name: String,
    pub user_id: String,
    pub channel_id: DiscordChannelId,
    pub thread_id: Option<DiscordThreadId>,
    pub options: BTreeMap<String, String>,
    pub correlation_id: Option<String>,
}

/// Provider-owned synthetic button input used by tests and adapters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyntheticButtonInteraction {
    pub custom_id: String,
    pub user_id: String,
}

/// Provider-owned synthetic modal input used by tests and adapters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyntheticModalInteraction {
    pub custom_id: String,
    pub user_id: String,
    pub message_id: DiscordMessageId,
    pub answer_summary: String,
}

/// Provider-owned synthetic message input used by tests and adapters.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SyntheticMessageEvent {
    pub channel_id: DiscordChannelId,
    pub thread_id: Option<DiscordThreadId>,
    pub message_id: DiscordMessageId,
    pub author_id: String,
    pub content_summary: String,
}

/// Event normalization failures.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum DiscordEventError {
    #[error("discord custom id is invalid")]
    InvalidCustomId,
    #[error("discord interaction is unsupported")]
    UnsupportedInteraction,
}

#[must_use]
pub fn approval_custom_id(correlation_id: &str, approved: bool) -> String {
    let decision = if approved {
        BUTTON_APPROVE
    } else {
        BUTTON_DENY
    };
    format!("{APPROVAL_CUSTOM_ID_PREFIX}{correlation_id}:{decision}")
}

#[must_use]
pub fn ask_human_custom_id(correlation_id: &str) -> String {
    format!("{ASK_HUMAN_CUSTOM_ID_PREFIX}{correlation_id}")
}

#[must_use]
pub fn normalize_command_interaction(
    interaction: SyntheticCommandInteraction,
) -> ChannelInboundEvent {
    ChannelInboundEvent::Command {
        command_name: interaction.command_name,
        user_id: interaction.user_id,
        channel_id: interaction.channel_id.to_string(),
        thread_id: interaction.thread_id.map(|thread_id| thread_id.to_string()),
        options: interaction.options,
        correlation_id: interaction.correlation_id,
    }
}

/// Converts a Discord button interaction into an Otto channel event.
///
/// # Errors
///
/// Returns an error when the custom ID is not an Otto approval component ID.
pub fn normalize_button_interaction(
    interaction: SyntheticButtonInteraction,
) -> Result<ChannelInboundEvent, DiscordEventError> {
    let Some(rest) = interaction
        .custom_id
        .strip_prefix(APPROVAL_CUSTOM_ID_PREFIX)
    else {
        return Err(DiscordEventError::UnsupportedInteraction);
    };
    let Some((correlation_id, decision)) = rest.rsplit_once(':') else {
        return Err(DiscordEventError::InvalidCustomId);
    };
    let approved = match decision {
        BUTTON_APPROVE => true,
        BUTTON_DENY => false,
        _ => return Err(DiscordEventError::InvalidCustomId),
    };
    if correlation_id.trim().is_empty() {
        return Err(DiscordEventError::InvalidCustomId);
    }

    Ok(ChannelInboundEvent::Approval {
        correlation_id: correlation_id.to_owned(),
        approved,
        user_id: interaction.user_id,
    })
}

/// Converts a Discord modal interaction into an Otto ask-human reply event.
///
/// # Errors
///
/// Returns an error when the custom ID is not an Otto ask-human modal ID.
pub fn normalize_modal_interaction(
    interaction: SyntheticModalInteraction,
) -> Result<ChannelInboundEvent, DiscordEventError> {
    let Some(correlation_id) = interaction
        .custom_id
        .strip_prefix(ASK_HUMAN_CUSTOM_ID_PREFIX)
    else {
        return Err(DiscordEventError::UnsupportedInteraction);
    };
    if correlation_id.trim().is_empty() {
        return Err(DiscordEventError::InvalidCustomId);
    }

    Ok(ChannelInboundEvent::AskHumanReply {
        correlation_id: correlation_id.to_owned(),
        user_id: interaction.user_id,
        message_ref: interaction.message_id.to_string(),
        answer_summary: bounded_summary(&interaction.answer_summary),
    })
}

#[must_use]
pub fn normalize_message_event(message: SyntheticMessageEvent) -> ChannelInboundEvent {
    ChannelInboundEvent::Message {
        channel_id: message.channel_id.to_string(),
        thread_id: message.thread_id.map(|thread_id| thread_id.to_string()),
        message_ref: message.message_id.to_string(),
        author_id: message.author_id,
        content_summary: bounded_summary(&message.content_summary),
    }
}

#[must_use]
pub fn bounded_summary(value: &str) -> String {
    if value.len() <= MAX_SUMMARY_CHARS {
        return value.to_owned();
    }

    let mut output = String::new();
    for character in value.chars() {
        if output.len() + character.len_utf8() > MAX_SUMMARY_CHARS.saturating_sub(3) {
            break;
        }
        output.push(character);
    }
    output.push_str("...");
    output
}
