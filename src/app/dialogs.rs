use crate::bff::model::{
    DaCredentials, ItemKey, Protocol, RequestId, ScanId, ServerEntry, SessionId, UaSecurityMode,
    UaSecurityPolicy, WriteRequest,
};
use crate::i18n::Tr;
use crate::settings::Options;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ConnectPane {
    Da,
    Ua,
    Network { previous: Protocol },
}

impl ConnectPane {
    pub fn protocol(self) -> Protocol {
        match self {
            Self::Da => Protocol::OpcDa,
            Self::Ua => Protocol::OpcUa,
            Self::Network { previous } => previous,
        }
    }

    pub fn for_protocol(protocol: Protocol) -> Self {
        match protocol {
            Protocol::OpcDa => Self::Da,
            Protocol::OpcUa => Self::Ua,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UaIdentity {
    Anonymous,
    UserName,
    Certificate,
}

/// The active UA discovery operation. A combined search always has at least
/// one outstanding request; each request is correlated independently.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum UaSearch {
    Idle,
    SingleHost { request: RequestId },
    Network { request: RequestId },
    Auto { pending: AutoPending },
    ConfirmSubnet { count: u64 },
    Subnet { scan_id: ScanId },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum AutoPending {
    Host(RequestId),
    Network(RequestId),
    Both { host: RequestId, network: RequestId },
}

impl UaSearch {
    pub fn busy(&self) -> bool {
        !matches!(self, Self::Idle)
    }
    pub fn host_searching(&self) -> bool {
        self.host_request().is_some()
    }
    pub fn network_searching(&self) -> bool {
        self.network_request().is_some()
    }
    pub(super) fn host_request(&self) -> Option<RequestId> {
        match self {
            Self::SingleHost { request: host }
            | Self::Auto {
                pending: AutoPending::Host(host) | AutoPending::Both { host, .. },
            } => Some(*host),
            _ => None,
        }
    }
    pub(super) fn network_request(&self) -> Option<RequestId> {
        match self {
            Self::Network { request: network }
            | Self::Auto {
                pending: AutoPending::Network(network) | AutoPending::Both { network, .. },
            } => Some(*network),
            _ => None,
        }
    }
    pub fn scan_id(&self) -> Option<ScanId> {
        match self {
            Self::Subnet { scan_id } => Some(*scan_id),
            _ => None,
        }
    }
    pub fn auto_pending_count(&self) -> usize {
        match self {
            Self::Auto {
                pending: AutoPending::Both { .. },
            } => 2,
            Self::Auto { .. } => 1,
            _ => 0,
        }
    }
    pub fn subnet_active(&self) -> bool {
        matches!(self, Self::Subnet { .. } | Self::ConfirmSubnet { .. })
    }
    pub fn confirmation_count(&self) -> Option<u64> {
        match self {
            Self::ConfirmSubnet { count } => Some(*count),
            _ => None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct DaHit {
    pub server: ServerEntry,
    pub host: String,
}

pub struct ConnectDialog {
    pub ua_acquisition: Option<crate::bff::model::AcquisitionConfig>,
    pub da_acquisition: Option<crate::bff::model::AcquisitionConfig>,
    pub open: bool,
    pub pane: ConnectPane,
    pub da_host: String,
    pub da_explicit: bool,
    pub da_account: String,
    pub da_password: String,
    pub da_servers: Vec<DaHit>,
    pub da_selected: Option<DaHit>,
    pub da_manual: String,
    pub da_pending: bool,
    /// One automatic search per dialog visit, even after an empty result.
    pub(super) da_discovery_started: bool,
    pub ua_url: String,
    pub ua_user: String,
    pub ua_password: String,
    pub error: Option<String>,
    /// OPC UA discovery search state.
    pub ua_search_host: String,
    pub ua_search_port: String,
    /// Optional LDS host (`host[:port]`) for the LDS/mDNS search.
    pub ua_lds_host: String,
    pub ua_search: UaSearch,
    pub(super) ua_search_results: Vec<crate::bff::model::UaServerInfo>,
    /// Changes once at the start of each search, independently of incoming hits.
    pub ua_result_epoch: u64,
    /// Request keyboard focus for the primary field on the next populated frame.
    pub focus_pending: bool,
    /// UA: chosen security policy for this connection.
    pub ua_security_policy: UaSecurityPolicy,
    /// UA: chosen message security mode for this connection.
    pub ua_security_mode: UaSecurityMode,
    /// UA: the endpoints discovered for the current host/port (populated after
    /// «Поиск» or when the host/port combo changes). Drives the two combos.
    pub ua_discovered_endpoints: Vec<crate::bff::model::UaEndpointInfo>,
    /// UA: trust the server certificate without importing it.
    pub ua_trust_server_cert: bool,
    pub ua_identity: UaIdentity,
    /// UA: requested session timeout in milliseconds (range 5000..=3600000).
    pub ua_session_timeout: u32,
    /// Last subnet scan report, retained after completion or cancellation.
    pub ua_scan_checked: usize,
    pub ua_scan_total: usize,
    pub ua_scan_found: usize,
    pub ua_scan_error: Option<String>,
    /// Incoming subnet batch, drained into `ua_search_results` on every hit.
    pub ua_scan_servers: Vec<crate::bff::model::UaServerInfo>,
    /// Outstanding sub-searches of the DA auto-discovery (local + known remote
    /// hosts). When it drops to zero the merged list is complete.
    pub da_auto_pending: usize,
    /// Session whose `Connect` attempt the dialog is waiting for. While `Some`
    /// the dialog stays open with a spinner; `Connected` closes it, `Error`
    /// shows the message inside it and «Отмена» aborts the wait (U9).
    pub connecting: Option<SessionId>,
}

impl ConnectDialog {
    /// Validate on each frame without allocating or copying the password.
    pub(crate) fn validate_da_identity(&self) -> Result<(), Tr> {
        if self.da_explicit {
            if !DaCredentials::remote_host(&self.da_host) {
                return Err(Tr::DaRemoteHostRequired);
            }
            if !DaCredentials::valid(&self.da_account, &self.da_password) {
                return Err(Tr::DaCredentialsRequired);
            }
        }
        Ok(())
    }

    /// Both direct OPCEnum and Connect take their own snapshot. An incomplete
    /// explicit identity must never resolve to the current Windows account.
    pub(crate) fn da_credentials(&self) -> Result<Option<DaCredentials>, Tr> {
        if !self.da_explicit {
            return Ok(None);
        }
        self.validate_da_identity()?;
        DaCredentials::new(&self.da_account, &self.da_password)
            .map(Some)
            .ok_or(Tr::DaCredentialsRequired)
    }

    pub(crate) fn clear_da_identity(&mut self) {
        if self.da_explicit {
            // Only default-identity results can survive closing the dialog.
            self.da_servers.clear();
            self.da_selected = None;
        }
        self.da_explicit = false;
        self.da_account.clear();
        zeroize::Zeroize::zeroize(&mut self.da_password);
    }

    /// Off-screen replies are still journalled and release their resources.
    pub(super) fn show_search_error(&mut self, pane: ConnectPane, message: String) {
        if self.open && self.pane == pane && self.connecting.is_none() {
            self.error = Some(message);
        }
    }

    pub fn ua_search_results(&self) -> &[crate::bff::model::UaServerInfo] {
        &self.ua_search_results
    }
    #[cfg(feature = "test-support")]
    pub fn ua_search_results_mut_for_test(&mut self) -> &mut Vec<crate::bff::model::UaServerInfo> {
        &mut self.ua_search_results
    }
}

impl Default for ConnectDialog {
    fn default() -> Self {
        let ua = crate::settings::UaPrefs::default();
        Self {
            open: false,
            ua_acquisition: Some(crate::bff::model::AcquisitionConfig::ua_default()),
            da_acquisition: Some(crate::bff::model::AcquisitionConfig::da_available()),
            pane: ConnectPane::Ua,
            da_host: String::new(),
            da_explicit: false,
            da_account: String::new(),
            da_password: String::new(),
            da_servers: Vec::new(),
            da_selected: None,
            da_manual: String::new(),
            da_pending: false,
            da_discovery_started: false,
            ua_url: String::new(),
            ua_user: String::new(),
            ua_password: String::new(),
            error: None,
            ua_search_host: String::new(),
            ua_search_port: String::new(),
            ua_lds_host: ua.ua_lds_host,
            ua_search: UaSearch::Idle,
            ua_search_results: Vec::new(),
            ua_result_epoch: 0,
            focus_pending: false,
            ua_security_policy: ua.ua_security_policy,
            ua_security_mode: ua.ua_security_mode,
            ua_discovered_endpoints: Vec::new(),
            ua_trust_server_cert: ua.ua_trust_server_cert,
            ua_identity: UaIdentity::Anonymous,
            ua_session_timeout: ua.ua_session_timeout_ms,
            ua_scan_checked: 0,
            ua_scan_total: 0,
            ua_scan_found: 0,
            ua_scan_error: None,
            ua_scan_servers: Vec::new(),
            da_auto_pending: 0,
            connecting: None,
        }
    }
}

#[derive(Default)]
pub struct AddSignalDialog {
    pub open: bool,
    pub session: Option<SessionId>,
    pub item_id: String,
    pub display_name: String,
    pub error: Option<String>,
    pub focus_pending: bool,
    /// UA «Добавить по имени»: the `(session, request_id)` of the
    /// `ResolveBrowsePath` the dialog is waiting for (U14). While `Some` the
    /// dialog stays open with a spinner; the answer closes it or shows its
    /// error inline.
    pub resolving: Option<(SessionId, RequestId)>,
}

#[derive(Default)]
pub struct WriteDialog {
    pub open: bool,
    pub context_generation: Option<u64>,
    pub epoch: Option<RequestId>,
    pub keys: Vec<ItemKey>,
    pub(crate) mixed: bool,
    pub(crate) review_start: usize,
    pub text: String,
    pub type_index: usize,
    pub error: Option<String>,
    pub focus_pending: bool,
}

impl WriteDialog {
    pub(crate) fn needs_explicit_value(&self) -> bool {
        self.keys.len() > 1 && self.text.trim().is_empty()
    }
}

pub struct ColumnsDialog {
    pub open: bool,
    /// Last column moved by the dialog's «↑»/«↓» buttons and the wall-clock
    /// time (seconds) it was moved, for a brief highlight.
    pub last_moved: Option<(crate::columns::ColumnId, f64)>,
    /// The column that owns the DnD keyboard fallback (Alt/Ctrl+↑/↓). Updated
    /// when the user focuses/clicks a row; `None` falls back to the first row.
    pub focused: Option<crate::columns::ColumnId>,
}

pub struct OptionsDialog {
    pub open: bool,
    pub draft: Options,
    pub focus_pending: bool,
}

#[derive(Default)]
pub struct AboutDialog {
    pub(crate) updates: crate::updates::Updater,
    pub(crate) diagnostics: bool,
    pub(crate) error: Option<String>,
    pub open: bool,
    pub(crate) certificate_subject: Option<Option<String>>,
}

pub struct MessageDialog {
    pub title: String,
    pub text: String,
    pub details: String,
}

/// A set of write requests awaiting explicit user confirmation (confirm_write).
#[derive(Clone, Debug)]
pub struct PendingWrites {
    pub session: SessionId,
    pub context_generation: Option<u64>,
    pub epoch: Option<RequestId>,
    pub protocol: Protocol,
    pub requests: Vec<WriteRequest>,
    pub type_label: String,
}

#[derive(Clone, Debug)]
pub enum ConfirmAction {
    Disconnect(SessionId),
    RemoveSession(SessionId),
    Write(PendingWrites),
}

pub struct ConfirmRequest {
    pub title: String,
    pub text: String,
    pub action: ConfirmAction,
    pub focus_pending: bool,
}

#[derive(Default)]
pub struct PaletteDialog {
    pub open: bool,
    pub query: String,
    pub selected: Option<opclook_contract::actions::ActionId>,
    pub focus_pending: bool,
    pub browse_node: String,
    pub context_session: Option<SessionId>,
    pub context_epoch: Option<RequestId>,
    pub context_generation: Option<u64>,
    pub context_initialized: bool,
}

#[derive(Default)]
pub struct AcquisitionDialog {
    pub open: bool,
    pub session: Option<SessionId>,
    pub epoch: Option<RequestId>,
    pub draft: Option<crate::bff::model::AcquisitionConfig>,
    pub error: Option<String>,
}

pub struct Dialogs {
    pub acquisition: AcquisitionDialog,
    pub palette: PaletteDialog,
    pub connect: ConnectDialog,
    pub add_signal: AddSignalDialog,
    pub write: WriteDialog,
    pub columns: ColumnsDialog,
    pub options: OptionsDialog,
    pub about: AboutDialog,
    pub message: Option<MessageDialog>,
    pub confirm: Option<ConfirmRequest>,
}

impl Default for Dialogs {
    fn default() -> Self {
        Self {
            acquisition: AcquisitionDialog::default(),
            palette: PaletteDialog::default(),
            connect: ConnectDialog::default(),
            add_signal: AddSignalDialog::default(),
            write: WriteDialog::default(),
            columns: ColumnsDialog {
                open: false,
                last_moved: None,
                focused: None,
            },
            options: OptionsDialog {
                open: false,
                draft: Options::default(),
                focus_pending: false,
            },
            about: AboutDialog::default(),
            message: None,
            confirm: None,
        }
    }
}

impl Dialogs {
    /// Whether any modal window is currently open. While a dialog is shown it
    /// owns focus (and hence the keyboard) for the application.
    pub fn any_open(&self) -> bool {
        self.palette.open || self.any_open_except_palette()
    }

    pub fn any_open_except_palette(&self) -> bool {
        self.acquisition.open
            || self.connect.open
            || self.add_signal.open
            || self.write.open
            || self.columns.open
            || self.options.open
            || self.about.open
            || self.message.is_some()
            || self.confirm.is_some()
    }
}
