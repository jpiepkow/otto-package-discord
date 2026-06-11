//! Correlation state for Discord approval and ask-human replies.

use crate::events::ChannelInboundEvent;
use otto_extension_sdk::ids::RunId;
use otto_provider_runtime::errors::{ProviderRuntimeError, ProviderRuntimeResult};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex};
use time::OffsetDateTime;

/// Correlation kind stored by the Discord provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CorrelationKind {
    Approval,
    AskHuman,
}

/// Stored opaque correlation metadata.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CorrelationRecord {
    pub correlation_id: String,
    pub run_id: RunId,
    pub thread_id: Option<String>,
    pub message_id: Option<String>,
    pub kind: CorrelationKind,
    pub created_at: OffsetDateTime,
    pub expires_at: OffsetDateTime,
}

impl CorrelationRecord {
    #[must_use]
    pub fn with_correlation_id(&self, correlation_id: impl Into<String>) -> Self {
        Self {
            correlation_id: correlation_id.into(),
            run_id: self.run_id,
            thread_id: self.thread_id.clone(),
            message_id: self.message_id.clone(),
            kind: self.kind,
            created_at: self.created_at,
            expires_at: self.expires_at,
        }
    }
}

/// Stored ask-human correlation details.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AskHumanCorrelation {
    pub correlation_id: String,
    pub run_id: RunId,
    pub thread_id: Option<String>,
    pub message_id: String,
    pub created_at: OffsetDateTime,
    pub expires_at: OffsetDateTime,
}

/// Resolved approval decision with its run identity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ApprovalResolution {
    pub correlation_id: String,
    pub run_id: RunId,
    pub approved: bool,
    pub user_id: String,
}

/// Resolved ask-human reply with its run identity.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AskHumanReplyResolution {
    pub correlation_id: String,
    pub run_id: RunId,
    pub user_id: String,
    pub message_ref: String,
    pub answer_summary: String,
}

/// Storage boundary for correlation records.
pub trait CorrelationStore: Send + Sync {
    /// Stores or replaces one correlation record.
    ///
    /// # Errors
    ///
    /// Returns a provider-runtime error when the backing store is unavailable.
    fn insert(&self, record: CorrelationRecord) -> ProviderRuntimeResult<()>;

    /// Looks up a correlation record by id.
    ///
    /// # Errors
    ///
    /// Returns a provider-runtime error when the backing store is unavailable.
    fn get(&self, correlation_id: &str) -> ProviderRuntimeResult<Option<CorrelationRecord>>;

    /// Resolves an inbound approval event against stored correlation state.
    ///
    /// # Errors
    ///
    /// Returns a provider-runtime error when the backing store is unavailable.
    fn resolve_approval_event(
        &self,
        event: &ChannelInboundEvent,
    ) -> ProviderRuntimeResult<Option<ApprovalResolution>>;

    /// Resolves an inbound ask-human event against stored correlation state.
    ///
    /// # Errors
    ///
    /// Returns a provider-runtime error when the backing store is unavailable.
    fn resolve_ask_human_event(
        &self,
        event: &ChannelInboundEvent,
    ) -> ProviderRuntimeResult<Option<AskHumanReplyResolution>>;
}

/// In-memory Phase 4 correlation store.
#[derive(Debug, Clone, Default)]
pub struct InMemoryCorrelationStore {
    records: Arc<Mutex<BTreeMap<String, CorrelationRecord>>>,
}

impl InMemoryCorrelationStore {
    /// Stores or replaces one correlation record.
    ///
    /// # Errors
    ///
    /// Returns a provider-runtime error if the in-memory store lock is poisoned.
    pub fn insert(&self, record: CorrelationRecord) -> ProviderRuntimeResult<()> {
        let mut records = self.lock_records()?;
        records.insert(record.correlation_id.clone(), record);
        Ok(())
    }

    /// Looks up one correlation by opaque ID.
    ///
    /// # Errors
    ///
    /// Returns a provider-runtime error if the in-memory store lock is poisoned.
    pub fn get(&self, correlation_id: &str) -> ProviderRuntimeResult<Option<CorrelationRecord>> {
        let records = self.lock_records()?;
        Ok(records.get(correlation_id).cloned())
    }

    /// Resolves an approval event when the correlation is known and unexpired.
    ///
    /// # Errors
    ///
    /// Returns a provider-runtime error if the in-memory store lock is poisoned.
    pub fn resolve_approval_event(
        &self,
        event: &ChannelInboundEvent,
    ) -> ProviderRuntimeResult<Option<ApprovalResolution>> {
        let ChannelInboundEvent::Approval {
            correlation_id,
            approved,
            user_id,
        } = event
        else {
            return Ok(None);
        };
        let Some(record) = self.get(correlation_id)? else {
            return Ok(None);
        };
        if record.kind != CorrelationKind::Approval || is_expired(&record) {
            return Ok(None);
        }

        Ok(Some(ApprovalResolution {
            correlation_id: correlation_id.clone(),
            run_id: record.run_id,
            approved: *approved,
            user_id: user_id.clone(),
        }))
    }

    /// Resolves an ask-human event when correlation and message reference match.
    ///
    /// # Errors
    ///
    /// Returns a provider-runtime error if the in-memory store lock is poisoned.
    pub fn resolve_ask_human_event(
        &self,
        event: &ChannelInboundEvent,
    ) -> ProviderRuntimeResult<Option<AskHumanReplyResolution>> {
        let ChannelInboundEvent::AskHumanReply {
            correlation_id,
            user_id,
            message_ref,
            answer_summary,
        } = event
        else {
            return Ok(None);
        };
        let Some(record) = self.get(correlation_id)? else {
            return Ok(None);
        };
        if record.kind != CorrelationKind::AskHuman || is_expired(&record) {
            return Ok(None);
        }
        if record
            .message_id
            .as_ref()
            .is_some_and(|stored_message| stored_message != message_ref)
        {
            return Ok(None);
        }

        Ok(Some(AskHumanReplyResolution {
            correlation_id: correlation_id.clone(),
            run_id: record.run_id,
            user_id: user_id.clone(),
            message_ref: message_ref.clone(),
            answer_summary: answer_summary.clone(),
        }))
    }

    fn lock_records(
        &self,
    ) -> ProviderRuntimeResult<std::sync::MutexGuard<'_, BTreeMap<String, CorrelationRecord>>> {
        self.records
            .lock()
            .map_err(|_| ProviderRuntimeError::ExternalIo {
                summary: "discord correlation store lock poisoned".to_owned(),
            })
    }
}

impl CorrelationStore for InMemoryCorrelationStore {
    fn insert(&self, record: CorrelationRecord) -> ProviderRuntimeResult<()> {
        Self::insert(self, record)
    }

    fn get(&self, correlation_id: &str) -> ProviderRuntimeResult<Option<CorrelationRecord>> {
        Self::get(self, correlation_id)
    }

    fn resolve_approval_event(
        &self,
        event: &ChannelInboundEvent,
    ) -> ProviderRuntimeResult<Option<ApprovalResolution>> {
        Self::resolve_approval_event(self, event)
    }

    fn resolve_ask_human_event(
        &self,
        event: &ChannelInboundEvent,
    ) -> ProviderRuntimeResult<Option<AskHumanReplyResolution>> {
        Self::resolve_ask_human_event(self, event)
    }
}

#[must_use]
pub fn ask_human_from_record(record: &CorrelationRecord) -> Option<AskHumanCorrelation> {
    if record.kind != CorrelationKind::AskHuman {
        return None;
    }
    Some(AskHumanCorrelation {
        correlation_id: record.correlation_id.clone(),
        run_id: record.run_id,
        thread_id: record.thread_id.clone(),
        message_id: record.message_id.clone()?,
        created_at: record.created_at,
        expires_at: record.expires_at,
    })
}

fn is_expired(record: &CorrelationRecord) -> bool {
    OffsetDateTime::now_utc() > record.expires_at
}
