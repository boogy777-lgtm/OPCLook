use super::{
    BackendMsg, BrowseNode, DataValue, EndpointSpec, ItemInfo, ItemKey, Operation, Origin, Owner,
    ScanId, ServerEntry, UaEndpointInfo, UaNetworkInfo, UaServerInfo,
};
use serde::{Deserialize, Serialize};

/// App-side state of an OPC UA push subscription.
///
/// Only `Active` suppresses the periodic `Read`; `Inactive` (never created /
/// torn down) and `Failed` (creation or monitoring failed) both fall back to
/// polling so values keep flowing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum SubscriptionState {
    #[default]
    Inactive,
    Active,
    Failed,
}

#[derive(Clone, Debug)]
pub struct Event {
    /// Correlation with a tracked command, or an unsolicited update.
    pub origin: Origin,
    pub owner: Owner,
    pub kind: EventKind,
}

/// Current SDK attribute facts for an existing registration. Missing access
/// means unknown, not read-only; the raw UA UserAccessLevel byte is retained.
#[derive(Clone, Debug)]
pub struct UaItemMetadata {
    pub key: ItemKey,
    pub data_type: Option<String>,
    pub type_id: Option<u16>,
    pub user_access_level: Option<u8>,
    pub diagnostic: Option<BackendMsg>,
}

/// Evidence from an SDK notification stream; sequence uncertainty does not
/// claim a number of lost values and is not repaired by a later snapshot.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UaNotificationEvidence {
    SequenceGap { previous: u32, current: u32 },
    SequenceUncertain { previous: u32, current: u32 },
    DataOverflow { key: ItemKey, status: u32 },
}

/// Requested and server-revised parameters for one monitored UA item.
#[derive(Clone, Debug, PartialEq)]
pub struct UaMonitoredParameters {
    pub key: ItemKey,
    pub requested_sampling_ms: f64,
    pub requested_queue_size: u32,
    /// Server result retained verbatim by the SDK; -1 is a default sentinel.
    pub revised_sampling_ms: f64,
    pub revised_queue_size: usize,
}

/// Snapshot of the SDK's negotiated subscription state. Missing revised state
/// means that the SDK no longer has this subscription; it is never guessed.
#[derive(Clone, Debug, PartialEq)]
pub struct UaSubscriptionParameters {
    pub subscription_id: u32,
    pub requested_publishing_ms: u64,
    pub requested_lifetime: u32,
    pub requested_keepalive: u32,
    pub revised: Option<UaRevisedSubscription>,
    pub items: Vec<UaMonitoredParameters>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UaRevisedSubscription {
    pub publishing_ms: u64,
    pub lifetime: u32,
    pub keepalive: u32,
    /// False when the SDK value is outside OPCLook's bounded scheduling
    /// range or the lifetime ratio is invalid; this is not a protocol limit.
    pub valid: bool,
}

impl UaRevisedSubscription {
    /// Validate the SDK-normalized values without overflowing the UA ratio.
    pub fn from_sdk(publishing_ms: u64, lifetime: u32, keepalive: u32) -> Self {
        let valid = (super::ACQUISITION_INTERVAL_MIN_MS..=super::ACQUISITION_INTERVAL_MAX_MS)
            .contains(&publishing_ms)
            && keepalive > 0
            && keepalive
                .checked_mul(3)
                .is_some_and(|minimum| lifetime >= minimum);
        Self {
            publishing_ms,
            lifetime,
            keepalive,
            valid,
        }
    }
}

/// A logical need coalesced into one read attempt.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ReadNeed {
    Initial,
    Poll,
    ExplicitRefresh,
    WriteReadback,
    RecoverySnapshot,
    Direct,
}

/// Why a pending or in-flight read need was cancelled.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ReadCancelReason {
    Removed,
    Disconnected,
    EpochChanged,
    Cancelled,
}

/// Terminal status for one requested key; received values keep their complete
/// quality, timestamp and backend reason, including Bad/Uncertain results.
#[derive(Clone, Debug)]
pub enum ReadTerminalStatus {
    /// A delivered value, whose quality and reason still determine usability.
    Received(DataValue),
    /// Metadata-only consumer projection; the full value is in the original
    /// event. Engine never constructs this variant as a native result.
    ReceivedMetadata {
        quality: super::Quality,
        timestamp: Option<chrono::DateTime<chrono::Utc>>,
        times: super::ValueTimes,
        reason: Option<BackendMsg>,
    },
    /// A subscription update completed the initial need before a Read was sent.
    /// The value itself is delivered by the original push event; retain only
    /// status metadata while AddItems is awaiting its correlated result.
    InitialPush {
        quality: super::Quality,
        timestamp: Option<chrono::DateTime<chrono::Utc>>,
        times: super::ValueTimes,
        reason: Option<BackendMsg>,
    },
    MissingResult,
    ServiceError(BackendMsg),
    Timeout {
        seconds: u64,
    },
    Cancelled(ReadCancelReason),
    DispatchFailed(super::SendError),
    Unavailable,
    UnexpectedReply,
}

#[derive(Clone, Debug)]
pub struct ReadTerminal {
    pub request_id: Option<super::RequestId>,
    pub key: ItemKey,
    pub needs: Vec<ReadNeed>,
    pub status: ReadTerminalStatus,
}

/// Terminal outcome of a subnet scan. Partial discoveries are reported separately.
#[derive(Debug, Clone, PartialEq)]
pub enum ScanEnd {
    Completed,
    Cancelled,
    Failed(BackendMsg),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UaRecoveryMode {
    ReactivatedSession,
    NewSession,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UaRecoveryState {
    ConnectionLost {
        status: u32,
    },
    Reconnected {
        mode: UaRecoveryMode,
    },
    /// SDK-state reconciliation only; this does not establish history completeness.
    Reconciled {
        missing: Vec<ItemKey>,
        ambiguous: bool,
    },
    /// Current-session item types read from the server; no history claim.
    TypeMetadata {
        known: usize,
        total: usize,
    },
    Stopped {
        status: u32,
    },
}

/// Facts observed while opening the group or testing the same connection.
#[derive(Clone, Debug)]
pub struct DaSnapshot {
    pub requested_ms: u32,
    pub revised_ms: u32,
    pub subscribed: bool,
    pub state: u32,
    pub vendor: String,
    pub version: (u16, u16, u16),
    pub group_count: u32,
    pub started: Option<chrono::DateTime<chrono::Utc>>,
    pub captured: chrono::DateTime<chrono::Utc>,
}

#[derive(Clone, Debug)]
pub struct DaProperty {
    pub id: u32,
    pub description: String,
    pub value: Result<String, BackendMsg>,
    pub related: Result<String, BackendMsg>,
}

#[derive(Clone, Debug)]
pub enum EventKind {
    Servers {
        host: String,
        servers: Vec<ServerEntry>,
    },
    UaServersFound {
        host: String,
        port: u16,
        servers: Vec<UaServerInfo>,
    },
    /// Nonterminal host, LDS or mDNS discoveries. The request travels in the payload
    /// so Origin::Unsolicited cannot consume the search's only reply slot.
    UaDiscoveryProgress {
        request: super::RequestId,
        servers: Vec<UaServerInfo>,
    },
    /// Complete, merged network search result, including earlier progress.
    UaNetworkFound {
        servers: Vec<UaNetworkInfo>,
    },
    /// Live progress of a running N+1 subnet scan (streaming, `Origin::Unsolicited`).
    UaScanProgress {
        scan_id: ScanId,
        total: usize,
        checked: usize,
        found: usize,
    },
    /// Newly discovered servers from a running subnet scan (one or more batches).
    UaScanFound {
        scan_id: ScanId,
        servers: Vec<UaServerInfo>,
    },
    /// Terminal event of a subnet scan; `found` includes partial results.
    UaScanFinished {
        scan_id: ScanId,
        found: usize,
        end: ScanEnd,
    },
    UaEndpointsFound {
        url: String,
        endpoints: Vec<UaEndpointInfo>,
    },
    Connected {
        endpoint: EndpointSpec,
        info: BackendMsg,
    },
    AddItems {
        results: Vec<(ItemKey, Result<ItemInfo, BackendMsg>)>,
    },
    DaSnapshot {
        snapshot: DaSnapshot,
    },
    DaProperties {
        key: ItemKey,
        properties: Vec<DaProperty>,
    },
    DaRemoved {
        results: Vec<(ItemKey, Result<(), BackendMsg>)>,
    },
    DaValidated {
        results: Vec<(usize, Result<(u16, u32), BackendMsg>)>,
    },
    DaActive {
        active: bool,
        results: Vec<(ItemKey, Result<(), BackendMsg>)>,
    },
    Removed {
        keys: Vec<ItemKey>,
    },
    Browse {
        node_id: String,
        children: Vec<BrowseNode>,
    },
    Views {
        children: Vec<BrowseNode>,
    },
    PathResolved {
        targets: Vec<String>,
    },
    Values {
        values: Vec<(ItemKey, DataValue)>,
    },
    /// P1 (UA): these items are registered but no subscription takes them
    /// (server limits), so the app must keep reading them by polling.
    PollOnly {
        keys: Vec<ItemKey>,
    },
    /// UA-only: current push-subscription state. `Active` stops the periodic
    /// Read for that UA session (values arrive via DataChange push); `Inactive`
    /// and `Failed` both keep polling.
    SubscriptionState {
        state: SubscriptionState,
    },
    /// Complete SDK snapshot for this connection epoch.
    UaSubscriptionParameters {
        subscriptions: Vec<UaSubscriptionParameters>,
    },
    /// Metadata in the Origin's UA SDK revision; not an AddItems acknowledgement.
    UaItemMetadata {
        facts: Vec<UaItemMetadata>,
    },
    /// Notification evidence scoped by the Origin and callback generation.
    UaNotificationFacts {
        subscription_generation: u64,
        evidence: UaNotificationEvidence,
    },
    /// SDK recovery activity in the existing local Connect epoch.
    UaRecovery {
        state: UaRecoveryState,
    },
    Wrote {
        key: ItemKey,
        /// `Err` means validation or routing failed before the native Write was submitted.
        result: Result<super::WriteOutcome, BackendMsg>,
    },
    Disconnected {
        reason: BackendMsg,
    },
    Log {
        message: BackendMsg,
    },
    Error {
        operation: Operation,
        message: BackendMsg,
    },
}
