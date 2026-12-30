use crate::bff::model::{
    AdvertisedMode, BackendMsg, UaEndpointInfo, UaProtection, UaSecurityMode, UaSecurityPolicy,
    validate_security_pair,
};
use opcua::types::MessageSecurityMode;

/// Canonical typed selections. These aliases exist so tests and callers can name
/// the values without importing the model enum twice.
pub const SECURITY_POLICY_AUTO: UaSecurityPolicy = UaSecurityPolicy::Auto;
pub const SECURITY_POLICY_NONE: UaSecurityPolicy = UaSecurityPolicy::None;
pub const SECURITY_POLICY_BASIC256_SHA256: UaSecurityPolicy = UaSecurityPolicy::Basic256Sha256;

pub const SECURITY_MODE_AUTO: UaSecurityMode = UaSecurityMode::Auto;
pub const SECURITY_MODE_NONE: UaSecurityMode = UaSecurityMode::None;
pub const SECURITY_MODE_SIGN: UaSecurityMode = UaSecurityMode::Sign;
pub const SECURITY_MODE_SIGN_AND_ENCRYPT: UaSecurityMode = UaSecurityMode::SignAndEncrypt;

/// A security-resolution failure for transport through `EventKind::Error`: the
/// application wraps the (English, technical) detail in its localized sentence.
pub fn security_error(detail: impl Into<String>) -> BackendMsg {
    BackendMsg::SecurityResolveFailed {
        detail: detail.into(),
    }
}

/// One advertised endpoint normalized to the typed selections.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct AdvertisedEndpoint {
    pub(super) policy: UaSecurityPolicy,
    pub(super) mode: UaSecurityMode,
}

impl AdvertisedEndpoint {
    /// Normalize an advertised endpoint. Unknown policy/mode values return
    /// `None` so they are reported, not silently coerced.
    fn parse(endpoint: &UaEndpointInfo) -> Option<Self> {
        let policy = endpoint.security_policy.known()?;
        let mode = endpoint.security_mode.known()?;
        if policy == UaSecurityPolicy::Auto || mode == UaSecurityMode::Auto {
            return None;
        }
        Some(Self { policy, mode })
    }

    pub(super) fn resolve(self) -> Result<(String, MessageSecurityMode), String> {
        let uri = self
            .policy
            .as_uri()
            .ok_or_else(|| format!("advertised security policy {} has no wire URI", self.policy))?;
        let mode = message_security_mode(self.mode)
            .ok_or_else(|| format!("advertised security mode {} is not a wire mode", self.mode))?;
        Ok((uri.to_string(), mode))
    }
}

/// Map a concrete selection to the library wire enum. `Auto` has no wire mode.
fn message_security_mode(mode: UaSecurityMode) -> Option<MessageSecurityMode> {
    match mode {
        UaSecurityMode::Auto => None,
        UaSecurityMode::None => Some(MessageSecurityMode::None),
        UaSecurityMode::Sign => Some(MessageSecurityMode::Sign),
        UaSecurityMode::SignAndEncrypt => Some(MessageSecurityMode::SignAndEncrypt),
    }
}

/// Translate the SDK enum directly; invalid wire modes remain unknown.
pub(super) fn advertised_mode(mode: MessageSecurityMode) -> AdvertisedMode {
    match mode {
        MessageSecurityMode::None => AdvertisedMode::Known(UaSecurityMode::None),
        MessageSecurityMode::Sign => AdvertisedMode::Known(UaSecurityMode::Sign),
        MessageSecurityMode::SignAndEncrypt => {
            AdvertisedMode::Known(UaSecurityMode::SignAndEncrypt)
        }
        MessageSecurityMode::Invalid => AdvertisedMode::Unknown("Invalid".to_string()),
    }
}

/// Human/technical summary of what the server offers, used in errors.
fn advertised_summary(endpoints: &[UaEndpointInfo]) -> String {
    if endpoints.is_empty() {
        return "<no endpoints>".to_string();
    }
    endpoints
        .iter()
        .map(|e| {
            let policy = &e.security_policy;
            let mode = &e.security_mode;
            format!("{policy}/{mode}")
        })
        .collect::<Vec<_>>()
        .join(", ")
}

/// One entry per usable pair. Keep the index so activation uses the exact
/// server certificate and user-token policies supplied for this description.
/// The number of attempts is bounded by the two typed enums, even if a
/// server repeats a description many times.
pub(super) fn security_candidates(
    policy: UaSecurityPolicy,
    mode: UaSecurityMode,
    endpoints: &[UaEndpointInfo],
    last: Option<(UaSecurityPolicy, UaSecurityMode)>,
) -> Result<Vec<(usize, AdvertisedEndpoint)>, String> {
    validate_security_pair(policy, mode).map_err(|err| err.to_string())?;
    if endpoints.is_empty() {
        return Err("the server advertised no security endpoints".to_string());
    }

    let mut candidates = Vec::new();
    for (index, endpoint) in endpoints.iter().enumerate() {
        let Some(pair) = AdvertisedEndpoint::parse(endpoint) else {
            continue;
        };
        if (policy != UaSecurityPolicy::Auto && policy != pair.policy)
            || (mode != UaSecurityMode::Auto && mode != pair.mode)
            || validate_security_pair(pair.policy, pair.mode).is_err()
            || candidates.iter().any(|(_, seen)| *seen == pair)
        {
            continue;
        }
        if pair.policy == UaSecurityPolicy::None && pair.mode == UaSecurityMode::None {
            candidates.insert(0, (index, pair));
        } else {
            candidates.push((index, pair));
        }
    }
    if candidates.is_empty() {
        let reason = match (policy, mode) {
            (UaSecurityPolicy::Auto, UaSecurityMode::Auto) => {
                "none of the advertised endpoints uses a recognized security policy/mode".to_owned()
            }
            (UaSecurityPolicy::Auto, _) => {
                format!("security mode {mode} is not offered by the server")
            }
            (_, UaSecurityMode::Auto) => {
                format!("security policy {policy} is not offered by the server")
            }
            _ => format!("security policy {policy} / mode {mode} is not offered by the server"),
        };
        return Err(format!(
            "{reason} (advertised: {})",
            advertised_summary(endpoints)
        ));
    }
    // A previous success only changes the order, never the set of allowed pairs.
    if let Some(pos) = candidates
        .iter()
        .position(|(_, pair)| Some((pair.policy, pair.mode)) == last)
    {
        let preferred = candidates.remove(pos);
        candidates.insert(0, preferred);
    }
    Ok(candidates)
}

/// Preview the first candidate for validation. Only ActivateSession can
/// establish which candidate actually works.
pub fn resolve_security(
    policy: UaSecurityPolicy,
    mode: UaSecurityMode,
    endpoints: &[UaEndpointInfo],
) -> Result<(String, MessageSecurityMode), String> {
    let (_, first) = security_candidates(policy, mode, endpoints, None)?
        .into_iter()
        .next()
        .ok_or("no matching endpoint description")?;
    first.resolve()
}

/// True when `Auto`/`Auto` was requested, the connection ended up without any
/// protection and the server also offers a secure endpoint the user could have
/// asked for.
pub fn auto_chose_unprotected_over_secure(
    requested_policy: UaSecurityPolicy,
    requested_mode: UaSecurityMode,
    resolved_mode: MessageSecurityMode,
    endpoints: &[UaEndpointInfo],
) -> bool {
    if requested_policy != UaSecurityPolicy::Auto
        || requested_mode != UaSecurityMode::Auto
        || resolved_mode != MessageSecurityMode::None
    {
        return false;
    }
    endpoints
        .iter()
        .filter_map(AdvertisedEndpoint::parse)
        .any(|e| {
            e.policy != UaSecurityPolicy::None
                && matches!(
                    e.mode,
                    UaSecurityMode::Sign | UaSecurityMode::SignAndEncrypt
                )
                && validate_security_pair(e.policy, e.mode).is_ok()
        })
}

/// The session info line shown to the user and written to the journal: where it
/// is connected and, in plain words, how the channel is protected.
pub fn security_summary(
    url: &str,
    policy: &str,
    mode: MessageSecurityMode,
    secure_was_available: bool,
) -> BackendMsg {
    let protection = match mode {
        MessageSecurityMode::None => UaProtection::None,
        MessageSecurityMode::Sign => UaProtection::Sign,
        MessageSecurityMode::SignAndEncrypt => UaProtection::SignAndEncrypt,
        MessageSecurityMode::Invalid => UaProtection::Unknown,
    };
    BackendMsg::UaConnected {
        url: url.to_string(),
        policy: policy.to_string(),
        mode: format!("{mode:?}"),
        protection,
        secure_available: secure_was_available,
    }
}
