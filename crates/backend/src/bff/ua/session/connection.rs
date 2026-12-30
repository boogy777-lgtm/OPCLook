use super::{
    BackendMsg, BoundConnectionSource, BoundConnectorBuilder, CONNECT_TIMEOUT, CancellationToken,
    ClientBuilder, DISCOVERY_GUARD_TIMEOUT, EndpointDescription, EndpointSpec,
    GRACEFUL_CLOSE_TIMEOUT, HashMap, HashSet, IdentityToken, JoinHandle, NetworkBinding, Password,
    PathBuf, Session, SessionId, StatusCode, UaEndpointInfo, UaSecurityPolicy, UaSession,
    UserTokenType, auto_chose_unprotected_over_secure, build_discovery_client, purge_stale,
    security_error, security_summary, trust_for_session,
};
use super::{Event, EventKind, READ_MAX_ITEMS_PER_CALL, Sender};
use crate::bff::model::{AdvertisedPolicy, UaSecurityMode};
use crate::bff::ua::security::{AdvertisedEndpoint, security_candidates};
use futures_util::StreamExt;
use opclook_contract::ua_url::UaUrl;
use opcua::types::{MessageSecurityMode, UserTokenPolicy};

pub(in crate::bff::ua) fn describe_connect_error(
    url: &str,
    pki: &std::path::Path,
    error: opcua::types::Error,
) -> BackendMsg {
    let msg = error.to_string();
    if certification_error(&msg) {
        BackendMsg::UaCertUntrusted {
            url: url.to_string(),
            detail: msg,
            pki: pki.display().to_string(),
        }
    } else {
        BackendMsg::UaConnectFailed {
            url: url.to_string(),
            detail: msg,
        }
    }
}

/// Spawn the session event loop and wait for the session to activate. `build()`
/// itself does not open a connection, so this is the first network step after
/// the endpoint description has been selected. A cancelled attempt closes the
/// channel gracefully like a failed one.
async fn activate_ua_session<C>(
    session: &std::sync::Arc<Session>,
    event_loop: opcua::client::SessionEventLoop<C>,
    url: &str,
    cancel: &CancellationToken,
    session_id: SessionId,
    connection_id: Option<crate::bff::model::RequestId>,
    event_tx: Sender<Event>,
    recovery: tokio::sync::watch::Sender<(u64, super::RecoveryNotice)>,
    callback_types: std::sync::Arc<
        std::sync::RwLock<Option<std::sync::Arc<opcua::types::custom::DataTypeTree>>>,
    >,
    push_keys: std::sync::Arc<std::sync::Mutex<HashSet<crate::bff::model::ItemKey>>>,
    identity_gate: std::sync::Arc<std::sync::atomic::AtomicBool>,
) -> Result<JoinHandle<StatusCode>, BackendMsg>
where
    C: opcua::client::transport::Connector + Send + Sync + 'static,
{
    let sdk_session = session.clone();
    let mut event_loop = tokio::spawn(async move {
        use crate::bff::model::{UaRecoveryMode, UaRecoveryState};
        use opcua::client::{SessionConnectMode, SessionPollResult};
        let stream = event_loop.enter();
        tokio::pin!(stream);
        let mut established = false;
        while let Some(event) = stream.next().await {
            match event {
                #[cfg(test)]
                Ok(SessionPollResult::Subscription(activity)) => {
                    if std::env::var_os("OPCLOOK_UA_RECOVERY_TRACE").is_some() {
                        eprintln!("UA recovery SDK subscription activity: {activity:?}");
                    }
                }
                // Until activation there is no session to recover. Let the caller
                // try the next pair instead of retrying the same rejected one.
                Ok(SessionPollResult::ReconnectFailed(status)) | Err(status) if !established => {
                    return status;
                }
                Ok(SessionPollResult::ConnectionLost(status)) => {
                    {
                        let mut keys = push_keys
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        identity_gate.store(false, std::sync::atomic::Ordering::SeqCst);
                        keys.clear();
                        recovery.send_modify(|(revision, notice)| {
                            *revision = revision.saturating_add(1);
                            *notice = super::RecoveryNotice::Lost;
                            // Send transition before watch wakes the actor.
                            let _ = event_tx.send(Event {
                                owner: session_id.into(),
                                origin: super::notification::scoped_origin(
                                    connection_id,
                                    *revision,
                                ),
                                kind: EventKind::UaRecovery {
                                    state: UaRecoveryState::ConnectionLost {
                                        status: status.bits(),
                                    },
                                },
                            });
                        });
                    }
                    #[cfg(test)]
                    if std::env::var_os("OPCLOOK_UA_RECOVERY_TRACE").is_some() {
                        eprintln!("UA recovery SDK: lost {status:?}");
                    }
                    *callback_types
                        .write()
                        .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
                    *sdk_session.encoding_context().write().loaders_mut() =
                        opcua::types::TypeLoaderCollection::new();
                }
                Ok(SessionPollResult::Reconnected(mode)) => {
                    if !established {
                        established = true;
                        continue;
                    }
                    #[cfg(test)]
                    if std::env::var_os("OPCLOOK_UA_RECOVERY_TRACE").is_some() {
                        eprintln!("UA recovery SDK: reconnected {mode:?}");
                    }
                    let mode = match mode {
                        SessionConnectMode::NewSession(_) => UaRecoveryMode::NewSession,
                        SessionConnectMode::ReactivatedSession(_) => {
                            UaRecoveryMode::ReactivatedSession
                        }
                    };
                    {
                        // Serializes revision/event publication with callback and
                        // reconciliation gate opening on the same mutex.
                        let _keys = push_keys
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        recovery.send_modify(|(revision, notice)| {
                            *revision = revision.saturating_add(1);
                            *notice = super::RecoveryNotice::Connected;
                            let _ = event_tx.send(Event {
                                owner: session_id.into(),
                                origin: super::notification::scoped_origin(
                                    connection_id,
                                    *revision,
                                ),
                                kind: EventKind::UaRecovery {
                                    state: UaRecoveryState::Reconnected { mode },
                                },
                            });
                        });
                    }
                    sdk_session.trigger_publish_now();
                }
                Err(status) => {
                    {
                        let mut keys = push_keys
                            .lock()
                            .unwrap_or_else(std::sync::PoisonError::into_inner);
                        identity_gate.store(false, std::sync::atomic::Ordering::SeqCst);
                        keys.clear();
                        recovery.send_modify(|(revision, notice)| {
                            *revision = revision.saturating_add(1);
                            *notice = super::RecoveryNotice::Stopped;
                            // Send transition before watch wakes the actor.
                            let _ = event_tx.send(Event {
                                owner: session_id.into(),
                                origin: super::notification::scoped_origin(
                                    connection_id,
                                    *revision,
                                ),
                                kind: EventKind::UaRecovery {
                                    state: UaRecoveryState::Stopped {
                                        status: status.bits(),
                                    },
                                },
                            });
                        });
                    }
                    *callback_types
                        .write()
                        .unwrap_or_else(std::sync::PoisonError::into_inner) = None;
                    *sdk_session.encoding_context().write().loaders_mut() =
                        opcua::types::TypeLoaderCollection::new();
                    return status;
                }
                _ => {}
            }
        }
        StatusCode::Good
    });
    // wait_for_connection alone can hang after the SDK stream has ended.
    let failure = tokio::select! {
        biased;
        _ = cancel.cancelled() => BackendMsg::ConnectCancelled,
        result = &mut event_loop => {
            return Err(match result {
                Ok(status) if status.is_bad() => describe_connect_error(
                    url, &pki_dir(), opcua::types::Error::new(status, "ActivateSession"),
                ),
                _ => BackendMsg::UaSessionClosedOnConnect { url: url.to_string() },
            });
        }
        connected = tokio::time::timeout(CONNECT_TIMEOUT, session.wait_for_connection()) => {
            match connected {
                Ok(true) => return Ok(event_loop),
                Ok(false) => BackendMsg::UaSessionClosedOnConnect { url: url.to_string() },
                Err(_) => BackendMsg::TimeoutActivateSession,
            }
        }
    };
    let _ = tokio::time::timeout(GRACEFUL_CLOSE_TIMEOUT, session.disconnect()).await;
    if tokio::time::timeout(GRACEFUL_CLOSE_TIMEOUT, &mut event_loop)
        .await
        .is_err()
    {
        event_loop.abort();
        let _ = event_loop.await;
    }
    Err(failure)
}

struct Candidate {
    description: EndpointDescription,
    pair: AdvertisedEndpoint,
    secure_available: bool,
}

pub(in crate::bff::ua) async fn connect(
    session_id: SessionId,
    connection_id: Option<crate::bff::model::RequestId>,
    endpoint: EndpointSpec,
    cancel: &CancellationToken,
    event_tx: &Sender<Event>,
) -> Result<UaSession, BackendMsg> {
    let url = endpoint.address.trim();
    let target = url.parse::<UaUrl>().map_err(|_| BackendMsg::UaUrlScheme)?;
    if cancel.is_cancelled() {
        return Err(BackendMsg::ConnectCancelled);
    }
    let pki = pki_dir();
    purge_stale(&pki);
    let mut builder = ClientBuilder::new()
        .application_name("OPCLook")
        .application_uri("urn:opclook")
        .product_uri("urn:opclook")
        .create_sample_keypair(true)
        // The library's own "trust unknown certificates" switch would store the
        // server certificate in `trusted` FOREVER. "Trust" in the connect dialog
        // means this session only, which `TrustLease` provides (see trust.rs).
        .trust_server_certs(false)
        // A trusted server is also exempt from the validity period, host name and
        // application URI checks (industrial devices often fail them); the key
        // length and the identity of the certificate are still checked.
        .verify_server_certs(!endpoint.ua_trust_server_cert)
        .pki_dir(pki.clone())
        .session_retry_limit(3);

    // Session timeout (optional; the crate accepts a requested value and the
    //    server revises it, but the revised value is not exposed — see docs).
    if let Some(timeout_ms) = endpoint.ua_session_timeout {
        builder = builder.session_timeout(timeout_ms);
    }

    let client = build_client(builder)?;

    let policy = endpoint.ua_security_policy;
    let mode = endpoint.ua_security_mode;
    let plain = (UaSecurityPolicy::None, UaSecurityMode::None);
    let direct = policy == UaSecurityPolicy::Auto
        && mode == UaSecurityMode::Auto
        && endpoint.ua_last_security.is_none_or(|last| last == plain)
        && endpoint.user.trim().is_empty()
        && !endpoint.ua_use_certificate;

    let attempt = |candidate| {
        open_candidate(
            session_id,
            connection_id,
            &endpoint,
            cancel,
            event_tx,
            &client,
            &pki,
            candidate,
        )
    };
    let mut last_error = None;
    // Anonymous None needs no server key. A password or certificate must
    // use the actual token policy advertised by this server.
    if direct {
        let mut description = EndpointDescription::from(target.as_str());
        description.user_identity_tokens = Some(vec![UserTokenPolicy::anonymous()]);
        match attempt(Candidate {
            description,
            pair: AdvertisedEndpoint {
                policy: plain.0,
                mode: plain.1,
            },
            secure_available: false,
        })
        .await
        {
            Ok(mut session) => {
                report_secure_alternative(&mut session, &target, cancel).await;
                return Ok(session);
            }
            Err(BackendMsg::ConnectCancelled) => return Err(BackendMsg::ConnectCancelled),
            Err(error) => last_error = Some(error),
        }
    }

    let server_endpoints = tokio::select! {
        biased;
        _ = cancel.cancelled() => return Err(BackendMsg::ConnectCancelled),
        found = discover_endpoints(url, endpoint.ua_bind.as_ref()) => found?,
    };
    let candidates = endpoint_descriptions_for(
        server_endpoints,
        &target,
        policy,
        mode,
        endpoint.ua_last_security,
        |message| {
            let _ = event_tx.send(Event {
                origin: crate::bff::model::Origin::Unsolicited,
                owner: session_id.into(),
                kind: EventKind::Log { message },
            });
        },
    )?;
    for candidate in candidates {
        if cancel.is_cancelled() {
            return Err(BackendMsg::ConnectCancelled);
        }
        // Some servers (e.g. CODESYS) require a case-sensitive anonymous ID.
        // Retry plain only if discovery supplied a different token policy.
        if direct
            && candidate.pair.policy == UaSecurityPolicy::None
            && candidate
                .description
                .find_policy(UserTokenType::Anonymous)
                .is_none_or(|token| token == &UserTokenPolicy::anonymous())
        {
            continue;
        }
        match attempt(candidate).await {
            Ok(session) => return Ok(session),
            Err(BackendMsg::ConnectCancelled) => return Err(BackendMsg::ConnectCancelled),
            Err(error) => last_error = Some(error),
        }
    }
    Err(last_error.unwrap_or_else(|| security_error("no matching endpoint description")))
}

// The direct anonymous path needs no discovery to open a session. Preserve
// the existing unencrypted-channel warning using only the already open
// channel. A server may disable discovery without disabling normal reads.
async fn report_secure_alternative(
    session: &mut UaSession,
    target: &UaUrl,
    cancel: &CancellationToken,
) {
    use opcua::core::ResponseMessage;
    use opcua::types::{DateTime, GetEndpointsRequest, NodeId, RequestHeader};
    let timeout = std::time::Duration::from_secs(1);
    let request = GetEndpointsRequest {
        request_header: RequestHeader::new(
            &NodeId::null(),
            &DateTime::now(),
            session.session.request_handle(),
        ),
        endpoint_url: target.as_str().into(),
        ..Default::default()
    };
    let response = tokio::select! {
        biased;
        _ = cancel.cancelled() => return,
        response = session.session.channel().send(request, timeout) => response,
    };
    if let Ok(ResponseMessage::GetEndpoints(reply)) = response
        && reply.response_header.service_result.is_good()
        && let Ok(candidates) = endpoint_descriptions_for(
            reply.endpoints.unwrap_or_default(),
            target,
            UaSecurityPolicy::Auto,
            UaSecurityMode::Auto,
            None,
            |_| {},
        )
        && let BackendMsg::UaConnected {
            secure_available, ..
        } = &mut session.info
    {
        *secure_available = candidates
            .iter()
            .any(|c| c.pair.mode != UaSecurityMode::None);
    }
}

async fn open_candidate(
    session_id: SessionId,
    connection_id: Option<crate::bff::model::RequestId>,
    endpoint: &EndpointSpec,
    cancel: &CancellationToken,
    event_tx: &Sender<Event>,
    client: &opcua::client::Client,
    pki: &std::path::Path,
    candidate: Candidate,
) -> Result<UaSession, BackendMsg> {
    let url = endpoint.address.trim();
    let binding = endpoint.ua_bind.clone();
    let Candidate {
        description,
        pair,
        secure_available,
    } = candidate;
    let mode = description.security_mode;
    // The lease belongs to this attempt and moves into the live session only on success.
    let trust = if endpoint.ua_trust_server_cert {
        trust_for_session(pki, &description.server_certificate)?
    } else {
        None
    };

    // Validate identity against the selected endpoint, not a guessed
    //    correlation between message security and certificate support.
    let identity = resolve_identity_token(endpoint, &description)?;

    // Build the session (no network I/O), then start its event loop and wait
    //    for activation. The binding captured on the EndpointSpec is reused on
    //    every reconnect so a session never silently moves to another card.
    let callback_types = std::sync::Arc::new(std::sync::RwLock::new(None));
    let push_keys = std::sync::Arc::new(std::sync::Mutex::new(HashSet::new()));
    let identity_gate = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let (recovery_tx, recovery) =
        tokio::sync::watch::channel((0u64, super::RecoveryNotice::Connected));
    let (session, event_loop) = if let Some(binding) = binding {
        let (session, event_loop) = client
            .session_builder()
            .with_connector(BoundConnectionSource::new(binding))
            .connect_to_endpoint_directly(description)
            .map_err(|error| describe_connect_error(url, pki, error))?
            .user_identity_token(identity)
            .build(client.certificate_store().clone())
            .map_err(|error| describe_connect_error(url, pki, error))?;
        let event_loop = activate_ua_session(
            &session,
            event_loop,
            url,
            cancel,
            session_id,
            connection_id,
            event_tx.clone(),
            recovery_tx,
            callback_types.clone(),
            push_keys.clone(),
            identity_gate.clone(),
        )
        .await?;
        (session, event_loop)
    } else {
        let (session, event_loop) = client
            .session_builder()
            .connect_to_endpoint_directly(description)
            .map_err(|error| describe_connect_error(url, pki, error))?
            .user_identity_token(identity)
            .build(client.certificate_store().clone())
            .map_err(|error| describe_connect_error(url, pki, error))?;
        let event_loop = activate_ua_session(
            &session,
            event_loop,
            url,
            cancel,
            session_id,
            connection_id,
            event_tx.clone(),
            recovery_tx,
            callback_types.clone(),
            push_keys.clone(),
            identity_gate.clone(),
        )
        .await?;
        (session, event_loop)
    };

    Ok(UaSession {
        poll_mode: endpoint
            .acquisition
            .as_ref()
            .is_some_and(|c| c.update_mode == crate::bff::model::UpdateMode::Poll),
        explicit_acquisition: endpoint.acquisition.is_some(),
        session,
        event_loop,
        recovery,
        push_keys,
        identity_gate,
        bindings: HashMap::new(),
        write_allowed: HashSet::new(),
        namespace_revision: None,
        namespaces: HashMap::new(),
        namespace_pool: super::recovery::NamespacePool::default(),
        identity_blocked: HashSet::new(),
        items: HashMap::new(),
        node_types: HashMap::new(),
        info: security_summary(url, pair.policy.as_str(), mode, secure_available),
        selected_security: (endpoint.ua_security_policy == UaSecurityPolicy::Auto
            || endpoint.ua_security_mode == UaSecurityMode::Auto)
            .then_some((pair.policy, pair.mode)),
        session_id,
        connection_id,
        subscriptions: Vec::new(),
        notification_generation: 0,
        publishing_interval_ms: endpoint.acquisition.as_ref().map_or(0, |c| c.interval_ms),
        deadband: 0.0,
        last_requested_interval_ms: 0,
        requested_intervals_ms: HashMap::new(),
        applied_deadband: 0.0,
        monitored: HashMap::new(),
        poll_only: HashSet::new(),
        monitor_chunk: READ_MAX_ITEMS_PER_CALL,
        read_chunk: None,
        unfiltered: HashSet::new(),
        timed_out: false,
        identity_quarantined: None,
        trust,
        types: None,
        decoder_issue: None,
        callback_types,
    })
}

/// GetEndpoints can return several applications or paths. Choose the address
/// before resolving even Auto security, so a different URL cannot supply the
/// policy, certificate or token IDs. Keep a single advertised alias usable for
/// hosts reached by IP or through a port forward.
fn endpoint_descriptions_for(
    server_endpoints: Vec<EndpointDescription>,
    target: &UaUrl,
    policy: UaSecurityPolicy,
    mode: UaSecurityMode,
    last: Option<(UaSecurityPolicy, UaSecurityMode)>,
    mut report: impl FnMut(BackendMsg),
) -> Result<Vec<Candidate>, BackendMsg> {
    let mut by_url: HashMap<_, Vec<_>> = HashMap::new();
    for description in server_endpoints {
        let Ok(url) = description.endpoint_url.as_ref().parse::<UaUrl>() else {
            report(BackendMsg::InvalidDiscoveredUaUrl);
            continue;
        };
        let group = by_url.entry(url.identity()).or_default();
        let info = UaEndpointInfo {
            url,
            security_policy: AdvertisedPolicy::from_wire(description.security_policy_uri.as_ref()),
            security_mode: crate::bff::ua::security::advertised_mode(description.security_mode),
        };
        group.push((description, info));
    }
    let candidates = match by_url.remove(&target.identity()) {
        Some(exact) => exact,
        None if by_url.len() > 1 => {
            // A direct scan may have substituted the responding IP. Match
            // the advertised resource before resolving security, and reject
            // different hostnames claiming the same path on this port.
            let mut aliases = by_url.into_values().filter(|group| {
                group
                    .first()
                    .and_then(|(_, info)| info.url.direct_ip_alias(target))
                    .is_some_and(|alias| alias.same_endpoint(target))
            });
            let alias = aliases.next().ok_or(BackendMsg::UaEndpointAmbiguous)?;
            if aliases.next().is_some() {
                return Err(BackendMsg::UaEndpointAmbiguous);
            }
            alias
        }
        None => by_url.into_values().next().unwrap_or_default(),
    };
    let (mut descriptions, discovered): (Vec<_>, Vec<_>) = candidates.into_iter().unzip();
    let order = security_candidates(policy, mode, &discovered, last).map_err(security_error)?;
    let mut attempts = Vec::with_capacity(order.len());
    for (index, pair) in order {
        let (uri, resolved) = pair.resolve().map_err(security_error)?;
        let mut description = descriptions
            .get_mut(index)
            .map(std::mem::take)
            .ok_or_else(|| security_error("no matching endpoint description"))?;
        description.security_policy_uri = uri.into();
        description.endpoint_url = target.as_str().into();
        attempts.push(Candidate {
            description,
            pair,
            secure_available: auto_chose_unprotected_over_secure(
                policy,
                mode,
                resolved,
                &discovered,
            ),
        });
    }
    Ok(attempts)
}

#[cfg(test)]
pub(in crate::bff::ua) fn endpoint_description_for(
    server_endpoints: Vec<EndpointDescription>,
    target: &UaUrl,
    policy: UaSecurityPolicy,
    mode: UaSecurityMode,
    report: impl FnMut(BackendMsg),
) -> Result<(EndpointDescription, bool), BackendMsg> {
    endpoint_descriptions_for(server_endpoints, target, policy, mode, None, report)?
        .into_iter()
        .next()
        .map(|first| (first.description, first.secure_available))
        .ok_or_else(|| security_error("no matching endpoint description"))
}

/// Determine the OPC UA user identity token for a connect. Supports Anonymous,
/// UserName and (when the endpoint advertises Certificate tokens) X509 reusing
/// the client certificate from the PKI store.
pub(in crate::bff::ua) fn resolve_identity_token(
    endpoint: &EndpointSpec,
    description: &EndpointDescription,
) -> Result<IdentityToken, BackendMsg> {
    if endpoint.ua_use_certificate {
        if description
            .find_policy(UserTokenType::Certificate)
            .is_none()
        {
            return Err(BackendMsg::UaCertLoginUnsupported);
        }
        let pki = pki_dir();
        let cert_path = pki.join("own").join("cert.der");
        let key_path = pki.join("private").join("private.pem");
        if !cert_path.exists() || !key_path.exists() {
            return Err(BackendMsg::UaClientCertMissing {
                cert: cert_path.display().to_string(),
                key: key_path.display().to_string(),
            });
        }
        return IdentityToken::new_x509_path(&cert_path, &key_path).map_err(|e| {
            BackendMsg::UaClientCertLoadFailed {
                detail: e.to_string(),
            }
        });
    }

    if endpoint.user.trim().is_empty() {
        Ok(IdentityToken::Anonymous)
    } else {
        Ok(IdentityToken::UserName(
            endpoint.user.clone(),
            Password(endpoint.password.clone()),
        ))
    }
}

/// Best-effort detection of certificate-related connect failures so we can tell
/// the user to enable trust / import the certificate.
fn certification_error(message: &str) -> bool {
    let m = message.to_ascii_lowercase();
    m.contains("badcertificate") || m.contains("untrusted") || m.contains("certificate")
}

/// Fetches the server's advertised endpoints via `GetEndpoints`. The client is
/// built with a permissive trust setting so discovery works even when the
/// server cert is not yet trusted (GetEndpoints runs over an anonymous channel).
/// The full descriptions are returned so the connect description can reuse the
/// server's own user-token policies.
async fn discover_endpoints(
    url: &str,
    binding: Option<&NetworkBinding>,
) -> Result<Vec<EndpointDescription>, BackendMsg> {
    let client = build_discovery_client()?;
    let request = if let Some(binding) = binding {
        let connector = BoundConnectorBuilder::new(url, binding.clone());
        tokio::time::timeout(
            DISCOVERY_GUARD_TIMEOUT,
            client.get_server_endpoints_from_url(connector),
        )
        .await
    } else {
        tokio::time::timeout(
            DISCOVERY_GUARD_TIMEOUT,
            client.get_server_endpoints_from_url(url),
        )
        .await
    };
    let endpoints = request
        .map_err(|_| BackendMsg::TimeoutEndpoints {
            url: url.to_string(),
        })?
        .map_err(|e| BackendMsg::EndpointsFailed {
            url: url.to_string(),
            detail: e.to_string(),
        })?;

    Ok(endpoints)
}

/// Test-only override of the PKI store location (see `live_tests`).
#[cfg(test)]
pub(in crate::bff::ua) static TEST_PKI_DIR: std::sync::OnceLock<PathBuf> =
    std::sync::OnceLock::new();

pub(in crate::bff::ua) fn pki_dir() -> PathBuf {
    pki_dir_public()
}

/// Builds the client. The library reads the application key pair from the PKI
/// store here and, on the first run, creates it (certificate, then private key,
/// as two files). Two clients built at the same moment (the combined search
/// starts several, tests run many in parallel) could both see "missing", or one
/// could read a half-written pair; the loser then reported an error or failed
/// its first secure connect, and the next attempt (files complete by then)
/// worked. One lock makes the creation happen once, before any other client
/// looks at the files.
pub(in crate::bff::ua) fn build_client(
    builder: opcua::client::ClientBuilder,
) -> Result<opcua::client::Client, BackendMsg> {
    static BUILD: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = BUILD
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    builder
        .client()
        .map_err(|errors| BackendMsg::Raw(errors.join("; ")))
}

/// Process-wide redirect of the PKI store used by headless tests of the
/// application, so that they share neither the real store nor the working
/// directory's `opclook/pki`. The application never sets it.
static PKI_DIR_OVERRIDE: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();

/// Redirect this process's PKI store to a private temporary directory (once;
/// later calls return the same directory).
pub fn use_private_pki_dir() -> PathBuf {
    PKI_DIR_OVERRIDE
        .get_or_init(|| {
            let dir = std::env::temp_dir().join(format!("opclook-test-pki-{}", std::process::id()));
            let _ = std::fs::remove_dir_all(&dir);
            dir
        })
        .clone()
}

/// Public accessor for the PKI store path (the connect dialog / About dialog
/// display it). Path: `%APPDATA%\opclook\pki`.
pub fn pki_dir_public() -> PathBuf {
    // Live tests run many clients in one process: they share one scratch PKI
    // store instead of the user's real one.
    #[cfg(test)]
    if let Some(dir) = TEST_PKI_DIR.get() {
        return dir.clone();
    }
    if let Some(dir) = PKI_DIR_OVERRIDE.get() {
        return dir.clone();
    }
    // Unit tests that build a discovery client before live test setup must not
    // create certificates in the repository or the user's profile.
    #[cfg(test)]
    return use_private_pki_dir();
    #[cfg(not(test))]
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("opclook")
        .join("pki")
}

/// Best-effort read of the client certificate subject from the PKI store.
/// Returns `None` when the cert has not been generated yet (first connect) or
/// cannot be read. Used by the «О программе» dialog.
pub fn client_cert_subject() -> Option<String> {
    let cert_path = pki_dir().join("own").join("cert.der");
    if !cert_path.exists() {
        return None;
    }
    opcua::crypto::CertificateStore::read_cert(&cert_path)
        .ok()
        .map(|cert| cert.subject_name())
        .map(|s| {
            if s.trim().is_empty() {
                "—".to_string()
            } else {
                s
            }
        })
}

#[cfg(test)]
mod build_client_tests {
    #[test]
    fn tests_use_a_temporary_pki_store() {
        assert!(super::pki_dir_public().starts_with(std::env::temp_dir()));
    }

    use super::*;
    use opcua::client::ClientBuilder;
    use opcua::crypto::CertificateStore;
    use std::sync::{Arc, Barrier, Mutex};

    /// Collects the library's error lines (the only place where it reports that
    /// creating or reading the key pair went wrong).
    struct Capture(Mutex<Vec<String>>);

    impl log::Log for Capture {
        fn enabled(&self, metadata: &log::Metadata) -> bool {
            metadata.level() <= log::Level::Error
        }
        fn log(&self, record: &log::Record) {
            if self.enabled(record.metadata()) {
                let mut lines = self.0.lock().unwrap_or_else(|e| e.into_inner());
                lines.push(record.args().to_string());
            }
        }
        fn flush(&self) {}
    }

    /// The first run creates the application key pair; clients built at the same
    /// moment must create it once and all find it complete. Without the lock the
    /// losers tried to create it again ("Certificate creation failed ... already
    /// exists") or read one half written.
    #[test]
    fn clients_built_concurrently_on_a_fresh_store_create_the_key_pair_once() {
        static CAPTURE: Capture = Capture(Mutex::new(Vec::new()));
        // Another test in this process may have installed a logger already; then
        // the lines cannot be observed and only the files are checked.
        let observing = log::set_logger(&CAPTURE).is_ok();
        if observing {
            log::set_max_level(log::LevelFilter::Error);
        }
        let dir = std::env::temp_dir().join(format!("opclook-build-client-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        let threads = 8;
        let barrier = Arc::new(Barrier::new(threads));
        let handles: Vec<_> = (0..threads)
            .map(|_| {
                let dir = dir.clone();
                let barrier = Arc::clone(&barrier);
                std::thread::spawn(move || {
                    barrier.wait();
                    let builder = ClientBuilder::new()
                        .application_name("OPCLook")
                        .application_uri("urn:opclook")
                        .product_uri("urn:opclook")
                        .create_sample_keypair(true)
                        .pki_dir(dir.clone());
                    build_client(builder)
                        .map_err(|e| crate::i18n::backend_text(crate::i18n::Lang::En, &e))?;
                    let store = CertificateStore::new(&dir);
                    store.read_own_cert()?;
                    CertificateStore::read_pkey(&store.own_private_key_path())?;
                    Ok::<(), String>(())
                })
            })
            .collect();
        for handle in handles {
            let result = handle.join().expect("client thread");
            assert!(result.is_ok(), "{result:?}");
        }
        if observing {
            // Other tests of this process log too (connection errors); only the
            // key-pair lines belong here.
            let lines: Vec<String> = CAPTURE
                .0
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .iter()
                .filter(|line| {
                    line.contains("Certificate creation failed")
                        || line.contains("missing its application instance certificate")
                })
                .cloned()
                .collect();
            assert!(lines.is_empty(), "the library reported: {lines:?}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
