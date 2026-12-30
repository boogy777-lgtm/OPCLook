//! OPC Classic adapter. The router owns no COM interfaces. Each operation stays
//! in the MTA of its discovery worker or session for its entire lifetime.
//! Ronbb's safe client handles the data plane. Its public COM projection
//! supplies browse and connection points that are absent from the safe facade.
use super::da_clsid::{ClsidLookup, DiscoveredClsids, is_local_host, resolve_clsid};
use super::da_router::{DaHost, SESSION_JOIN_BUDGET, run_router};
use super::model::*;
use crate::constants::{BROWSE_MAX_REFERENCES_PER_NODE, MAX_BROWSE_NODES};
use crate::winutil::OwnedHandle;
use opc_classic_types::{ComObject, Error as ClassicError, ErrorCode, Guid};
use opc_classic_utils::{ComApartment, OwnedPwstr, WideCString};
use opc_comn_bindings::client::ServerListClient;
use opc_da_abi::{
    CATID_OPCDAServer10, CATID_OPCDAServer20, CATID_OPCDAServer30, IOPCBrowseServerAddressSpace,
    OPC_BRANCH, OPC_BROWSE_DOWN, OPC_BROWSE_TO, OPC_FLAT, OPC_LEAF, OPC_NS_FLAT,
    OPC_NS_HIERARCHIAL, tagOPCBROWSETYPE,
};
use opc_da_bindings::client::DaClient;
use std::collections::BTreeMap;
use std::mem::ManuallyDrop;
use std::sync::{Arc, Mutex, OnceLock, mpsc::Sender};
use tokio::sync::mpsc::UnboundedReceiver;
use tokio_util::sync::CancellationToken;
use windows::Win32::Foundation::{E_ACCESSDENIED, HANDLE, HLOCAL, LocalFree};
use windows::Win32::Security::{
    CreateWellKnownSid, GetSecurityDescriptorDacl, GetSecurityDescriptorGroup,
    GetSecurityDescriptorOwner, ImpersonateLoggedOnUser, LOGON32_LOGON_NEW_CREDENTIALS,
    LOGON32_PROVIDER_WINNT50, LogonUserW, PSECURITY_DESCRIPTOR, PSID, RevertToSelf,
    SE_DACL_PRESENT, SECURITY_DESCRIPTOR, SECURITY_MAX_SID_SIZE, WinLocalSystemSid,
};
use windows::Win32::System::Com::{
    CLSCTX_ENABLE_CLOAKING, CLSCTX_LOCAL_SERVER, CLSCTX_REMOTE_SERVER, CLSIDFromProgID,
    COSERVERINFO, CoCreateInstanceEx, CoGetSystemSecurityPermissions, CoInitializeSecurity,
    EOAC_DYNAMIC_CLOAKING, MULTI_QI, RPC_C_AUTHN_LEVEL_PKT_INTEGRITY, RPC_C_IMP_LEVEL_IDENTIFY,
    SD_ACCESSPERMISSIONS,
};
use windows::core::{BOOL, GUID, IUnknown, Interface, PCWSTR, PWSTR};
use zeroize::Zeroizing;

mod session;

// COM creates independent proxies internally (e.g. IOPCItemMgt after AddGroup).
// A blanket on the first IUnknown would not cover these. Enable dynamic
// cloaking once, before Rune marshals anything; the DA workers below are the
// only threads on which we install a different outbound logon session.
static COM_SECURITY: OnceLock<Result<(), BackendMsg>> = OnceLock::new();

/// Call before the GUI starts and keep the SDK's STA guard alive until exit.
/// Default-identity clients still work if another COM host initialized security
/// first. Explicit identities must never silently use that other host's defaults.
#[must_use]
pub fn initialize_com_security() -> Option<ComApartment> {
    let apartment = ComApartment::sta().map_err(sdk_failure);
    COM_SECURITY.get_or_init(|| {
        apartment.as_ref().map_err(Clone::clone)?;
        configure_cloaking()
    });
    apartment.ok()
}

fn windows_failure(error: windows::core::Error) -> BackendMsg {
    BackendMsg::DaHresult {
        code: error.code().0,
        detail: error.message(),
        server: None,
    }
}

fn configure_cloaking() -> Result<(), BackendMsg> {
    // Passing a null pSecDesc would replace the machine callback ACL with
    // unrestricted access. Copy the system's COM access permissions into the
    // absolute SECURITY_DESCRIPTOR required by CoInitializeSecurity instead.
    let mut system = PSECURITY_DESCRIPTOR::default();
    // SAFETY: system receives an allocation owned by this function on success.
    unsafe { CoGetSystemSecurityPermissions(SD_ACCESSPERMISSIONS, &mut system) }
        .map_err(windows_failure)?;
    if system.0.is_null() {
        return Err(BackendMsg::DaAuthenticationFailed);
    }
    let result = (|| {
        let mut absolute = SECURITY_DESCRIPTOR {
            Revision: 1,
            Control: SE_DACL_PRESENT,
            ..Default::default()
        };
        let mut present = BOOL::default();
        let mut defaulted = BOOL::default();
        // SAFETY: getters accept both self-relative and absolute descriptors.
        // All returned SIDs and ACL remain owned by system through the call.
        unsafe {
            GetSecurityDescriptorOwner(system, &mut absolute.Owner, &mut defaulted)?;
            GetSecurityDescriptorGroup(system, &mut absolute.Group, &mut defaulted)?;
            GetSecurityDescriptorDacl(system, &mut present, &mut absolute.Dacl, &mut defaulted)?;
        }
        if !present.as_bool() || absolute.Dacl.is_null() {
            return Err(windows::core::Error::from_hresult(E_ACCESSDENIED));
        }
        // Some policy descriptors contain only a DACL. COM also requires
        // owner and group SIDs; supplying metadata must not add any ACE.
        let mut fallback = [0u32; (SECURITY_MAX_SID_SIZE as usize).div_ceil(4)];
        if absolute.Owner.0.is_null() || absolute.Group.0.is_null() {
            let sid = PSID(fallback.as_mut_ptr().cast());
            let mut size = SECURITY_MAX_SID_SIZE;
            // SAFETY: the DWORD-aligned buffer is large enough for any SID
            // and outlives CoInitializeSecurity.
            unsafe {
                CreateWellKnownSid(WinLocalSystemSid, None, Some(sid), &mut size)?;
            }
            if absolute.Owner.0.is_null() {
                absolute.Owner = sid;
            }
            if absolute.Group.0.is_null() {
                absolute.Group = sid;
            }
        }
        // SAFETY: absolute and its borrowed fields are live and no SACL is
        // supplied. COM selects the Windows authentication services (-1).
        unsafe {
            CoInitializeSecurity(
                Some(PSECURITY_DESCRIPTOR(
                    std::ptr::from_mut(&mut absolute).cast(),
                )),
                -1,
                None,
                None,
                RPC_C_AUTHN_LEVEL_PKT_INTEGRITY,
                RPC_C_IMP_LEVEL_IDENTIFY,
                None,
                EOAC_DYNAMIC_CLOAKING,
                None,
            )
        }
    })();
    // SAFETY: frees exactly the descriptor returned by CoGetSystemSecurityPermissions.
    unsafe {
        let _ = LocalFree(Some(HLOCAL(system.0)));
    }
    result.map_err(windows_failure)
}

/// One dedicated worker per discovery or connection, including teardown.
/// !Send ensures RevertToSelf always runs on that same worker.
struct NetworkIdentity<'a> {
    events: &'a Sender<Event>,
    owner: Owner,
    _thread: std::marker::PhantomData<std::rc::Rc<()>>,
}

impl<'a> NetworkIdentity<'a> {
    fn enter(
        host: &str,
        credentials: Option<&DaCredentials>,
        events: &'a Sender<Event>,
        owner: Owner,
    ) -> Result<Option<Self>, BackendMsg> {
        let Some(auth) = credentials else {
            return Ok(None);
        };
        if !DaCredentials::remote_host(host) {
            return Err(BackendMsg::DaAuthenticationFailed);
        }
        COM_SECURITY
            .get()
            .ok_or(BackendMsg::DaAuthenticationFailed)?
            .clone()?;
        // UPN requires a null domain. A local account on the server uses
        // SERVER\\user and passes SERVER as the domain.
        let (domain, name) = match auth.account().split_once('\\') {
            Some((domain, user)) => (Some(WideCString::new(domain).map_err(diagnostic)?), user),
            None => (None, auth.account()),
        };
        let user = WideCString::new(name).map_err(diagnostic)?;
        let mut password = Zeroizing::new(Vec::with_capacity(auth.password().len() + 1));
        password.extend(auth.password().encode_utf16());
        password.push(0);
        let mut handle = HANDLE::default();
        // SAFETY: all inputs are validated NUL-free, wide and NUL-terminated.
        // NEW_CREDENTIALS affects outbound access only. Windows authenticates
        // when contacting the remote service, not on this local call.
        unsafe {
            LogonUserW(
                PCWSTR(user.as_ptr()),
                domain
                    .as_ref()
                    .map_or(PCWSTR::null(), |d| PCWSTR(d.as_ptr())),
                PCWSTR(password.as_ptr()),
                LOGON32_LOGON_NEW_CREDENTIALS,
                LOGON32_PROVIDER_WINNT50,
                &mut handle,
            )
        }
        .map_err(windows_failure)?;
        // SAFETY: LogonUserW transferred a unique, closeable logon token.
        let token = unsafe { OwnedHandle::from_raw(handle) };
        // SAFETY: Windows takes a reference to the valid token on this
        // dedicated worker only. Closing the handle does not stop impersonation.
        unsafe { ImpersonateLoggedOnUser(token.raw()) }.map_err(windows_failure)?;
        Ok(Some(Self {
            events,
            owner,
            _thread: std::marker::PhantomData,
        }))
    }
}

impl Drop for NetworkIdentity<'_> {
    fn drop(&mut self) {
        // SAFETY: matches one successful impersonation on this worker. The
        // worker exits after this operation and is never reused, even on error.
        if let Err(error) = unsafe { RevertToSelf() } {
            let _ = self.events.send(Event {
                owner: self.owner,
                origin: Origin::Unsolicited,
                kind: EventKind::Log {
                    message: windows_failure(error),
                },
            });
        }
    }
}

fn sdk_failure(error: ClassicError) -> BackendMsg {
    BackendMsg::DaHresult {
        code: error.code().raw(),
        detail: error.message().into(),
        server: None,
    }
}

fn diagnostic(error: impl std::fmt::Display) -> BackendMsg {
    BackendMsg::raw(error.to_string())
}

// CLSID_OPCServerList from the OPC Common specification. All DA category IDs
// are taken from the generated bindings. No vendor CLSIDs are built in.
const OPC_ENUM: GUID = GUID::from_u128(0x13486d51_4821_11d2_a494_3cb306c10000);

fn classic_guid(id: GUID) -> Guid {
    Guid::new(id.data1, id.data2, id.data3, id.data4)
}

fn class_number(id: Guid) -> u128 {
    GUID::from_values(id.data1, id.data2, id.data3, id.data4).to_u128()
}

pub(super) fn unknown(object: ComObject) -> IUnknown {
    // SAFETY: ComObject owns one COM reference, transferred without copying it.
    unsafe { IUnknown::from_raw(object.into_raw()) }
}

fn activate(host: &str, clsid: GUID) -> Result<ComObject, BackendMsg> {
    let name = WideCString::new(host.trim()).map_err(diagnostic)?;
    let remote = COSERVERINFO {
        pwszName: PWSTR(name.as_ptr().cast_mut()),
        ..Default::default()
    };
    let (context, server) = if is_local_host(host) {
        (CLSCTX_LOCAL_SERVER, None)
    } else {
        (
            CLSCTX_REMOTE_SERVER | CLSCTX_ENABLE_CLOAKING,
            Some(&remote as *const COSERVERINFO),
        )
    };
    let mut query = MULTI_QI {
        pIID: &IUnknown::IID,
        ..Default::default()
    };
    // SAFETY: name, server and IID live until activation returns. The server
    // receives the caller's Windows identity under system DCOM policy.
    let result = unsafe {
        CoCreateInstanceEx(
            &clsid,
            None::<&IUnknown>,
            context,
            server,
            std::slice::from_mut(&mut query),
        )
    };
    // SAFETY: null-initialized, taken exactly once even on partial failure.
    let interface = unsafe { ManuallyDrop::take(&mut query.pItf) };
    result
        .and_then(|_| query.hr.ok())
        .map_err(windows_failure)?;
    let interface = interface.ok_or_else(|| BackendMsg::DaEmptyInterface { host: host.into() })?;
    // SAFETY: transfer ownership of the one successful QueryInterface result.
    unsafe { ComObject::from_raw_owned(interface.into_raw()) }.map_err(diagnostic)
}

fn server_list(host: &str) -> Result<ServerListClient, BackendMsg> {
    let object = activate(host, OPC_ENUM).map_err(|error| BackendMsg::DaOpcEnumUnavailable {
        host: host.into(),
        cause: Box::new(error),
    })?;
    ServerListClient::from_object(&object).map_err(|error| server_list_error(host, &error))
}

fn server_list_error(host: &str, error: &ClassicError) -> BackendMsg {
    match error.code() {
        ErrorCode::CLASS_NOT_REGISTERED => BackendMsg::DaServerListClassNotRegistered {
            host: host.into(),
            hresult: error.code().raw(),
        },
        _ => BackendMsg::DaServerListHostUnavailable {
            code: error.code().raw(),
            host: host.into(),
            detail: error.to_string(),
        },
    }
}

#[derive(Default)]
struct NativeHost {
    discovered: Mutex<DiscoveredClsids>,
}

// Resolution never holds the cache mutex across COM calls.
struct Lookup<'a> {
    discovered: &'a Mutex<DiscoveredClsids>,
    account: Option<&'a str>,
}

impl ClsidLookup for Lookup<'_> {
    fn remote_enum(&mut self, host: &str, id: &str) -> Result<u128, BackendMsg> {
        server_list(host)?
            .class_id_from_prog_id(id)
            .map(class_number)
            .map_err(diagnostic)
    }
    fn discovered(&self, host: &str, id: &str) -> Option<u128> {
        self.discovered
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .get(host, id, self.account)
    }
    fn local_registry(&mut self, id: &str) -> Result<u128, BackendMsg> {
        let prog_id = WideCString::new(id).map_err(diagnostic)?;
        // SAFETY: the ProgID is NUL terminated and remains alive for this call.
        unsafe { CLSIDFromProgID(PCWSTR(prog_id.as_ptr())) }
            .map(|id| id.to_u128())
            .map_err(|e| BackendMsg::DaProgIdLookupFailed {
                code: e.code().0,
                prog_id: id.into(),
                detail: e.to_string(),
            })
    }
}

impl NativeHost {
    fn discover(
        &self,
        host: &str,
        credentials: Option<&DaCredentials>,
        cancel: &CancellationToken,
        events: &Sender<Event>,
    ) -> Result<Vec<ServerEntry>, BackendMsg> {
        let _apartment = ComApartment::mta().map_err(diagnostic)?;
        if cancel.is_cancelled() {
            return Ok(Vec::new());
        }
        let _identity = NetworkIdentity::enter(host, credentials, events, Owner::Discovery)?;
        let list = server_list(host)?;
        let mut servers = BTreeMap::new();
        // OPCEnum intersects categories within a single call. Query each DA
        // revision separately, then merge multi-revision registrations.
        for category in [
            CATID_OPCDAServer10::IID,
            CATID_OPCDAServer20::IID,
            CATID_OPCDAServer30::IID,
        ] {
            if cancel.is_cancelled() {
                break;
            }
            let classes = list
                .enum_classes(&[classic_guid(category)], &[])
                .map_err(diagnostic)?;
            let mut scanned = 0;
            while !cancel.is_cancelled() {
                let batch = classes
                    .next_batch(BROWSE_MAX_REFERENCES_PER_NODE as usize)
                    .map_err(diagnostic)?;
                if batch.is_empty() {
                    break;
                }
                scanned += batch.len();
                if scanned > MAX_BROWSE_NODES {
                    return Err(browse_limit());
                }
                for id in batch {
                    if cancel.is_cancelled() {
                        break;
                    }
                    let entry = list.class_details(&id).map_err(diagnostic)?;
                    if cancel.is_cancelled() {
                        break;
                    }
                    let prog_id = if entry.prog_id.is_empty() {
                        entry.version_independent_prog_id
                    } else {
                        entry.prog_id
                    };
                    if prog_id.is_empty() {
                        continue;
                    }
                    self.discovered
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .remember(
                            host,
                            &prog_id,
                            credentials.map(DaCredentials::account),
                            class_number(id),
                        );
                    servers.insert(
                        prog_id.to_lowercase(),
                        ServerEntry {
                            id: prog_id,
                            description: entry.user_type,
                        },
                    );
                }
            }
        }
        Ok(servers.into_values().collect())
    }

    fn client<'a>(
        &self,
        apartment: &'a ComApartment,
        endpoint: &EndpointSpec,
    ) -> Result<DaClient<'a>, BackendMsg> {
        let host = endpoint.host.trim();
        let address = endpoint.address.trim();
        if address.is_empty() {
            return Err(BackendMsg::DaProgIdMissing);
        }
        let raw = address
            .strip_prefix('{')
            .and_then(|s| s.strip_suffix('}'))
            .unwrap_or(address);
        let explicit = GUID::try_from(raw).ok();
        let result = if is_local_host(host) {
            if let Some(id) = explicit {
                DaClient::connect_class_id(
                    apartment,
                    &classic_guid(id),
                    opc_classic_types::ClassContext::ALL,
                )
            } else {
                DaClient::connect_prog_id(apartment, address)
            }
        } else {
            let id = match explicit {
                Some(id) => id,
                None => GUID::from_u128(resolve_clsid(
                    host,
                    address,
                    &mut Lookup {
                        discovered: &self.discovered,
                        account: endpoint.da_auth.as_ref().map(DaCredentials::account),
                    },
                )?),
            };
            let object = activate(host, id)?;
            DaClient::from_object(apartment, &object)
        };
        result.map_err(|error| BackendMsg::DaNoOpcServer {
            code: error.code().raw(),
            detail: error.to_string(),
        })
    }
}

fn browse_limit() -> BackendMsg {
    BackendMsg::raw(format!("DA enumeration exceeds {MAX_BROWSE_NODES} entries"))
}

// Branch IDs use the contract's unit separator, never a guessed vendor
// delimiter. Item IDs are returned by the server, not assembled from names.
const SEPARATOR: char = '\u{1f}';

fn browse(client: &DaClient<'_>, path: &str) -> Result<Vec<BrowseNode>, BackendMsg> {
    let browser: IOPCBrowseServerAddressSpace = unknown(client.object())
        .cast()
        .map_err(|_| BackendMsg::DaNoBrowse)?;
    // SAFETY: browser is a live interface in this session's apartment.
    let organization =
        unsafe { browser.QueryOrganization() }.map_err(|e| BackendMsg::DaNamespaceFailed {
            detail: e.to_string(),
        })?;
    let mut nodes = Vec::new();
    match organization {
        OPC_NS_FLAT if path.is_empty() => enumerate(&browser, path, OPC_FLAT, &mut nodes)?,
        OPC_NS_HIERARCHIAL => {
            // SAFETY: static, NUL-terminated empty path denotes the namespace root.
            unsafe { browser.ChangeBrowsePosition(OPC_BROWSE_TO, windows::core::w!("")) }.map_err(
                |e| BackendMsg::DaBrowseRootFailed {
                    detail: e.to_string(),
                },
            )?;
            if !path.is_empty() {
                for segment in path.split(SEPARATOR) {
                    let name = WideCString::new(segment).map_err(diagnostic)?;
                    // SAFETY: name lives for this call and contains no embedded NUL.
                    unsafe { browser.ChangeBrowsePosition(OPC_BROWSE_DOWN, PCWSTR(name.as_ptr())) }
                        .map_err(|e| BackendMsg::DaBrowseBranchFailed {
                            segment: segment.into(),
                            detail: e.to_string(),
                        })?;
                }
            }
            enumerate(&browser, path, OPC_BRANCH, &mut nodes)?;
            enumerate(&browser, path, OPC_LEAF, &mut nodes)?;
        }
        _ => return Err(BackendMsg::DaNoBrowse),
    }
    Ok(nodes)
}

fn enumerate(
    browser: &IOPCBrowseServerAddressSpace,
    path: &str,
    filter: tagOPCBROWSETYPE,
    nodes: &mut Vec<BrowseNode>,
) -> Result<(), BackendMsg> {
    // SAFETY: no type or access filter, valid empty string as name filter.
    let enumerator = match unsafe {
        browser.BrowseOPCItemIDs(filter, windows::core::w!(""), VarType::EMPTY.0, 0)
    } {
        Ok(value) => value,
        // DA permits S_FALSE with a null enumerator for an empty branch.
        Err(e) if e.code().is_ok() => return Ok(()),
        Err(e) => return Err(diagnostic(e)),
    };
    loop {
        let mut names = [PWSTR::null(); BROWSE_MAX_REFERENCES_PER_NODE as usize];
        let mut fetched = 0;
        // SAFETY: Next receives a zeroed, correctly sized output buffer.
        let status = unsafe { enumerator.Next(&mut names, Some(&mut fetched)) };
        // SAFETY: adopt all CoTaskMem strings before processing partial results.
        let names = names.map(|name| unsafe { OwnedPwstr::from_raw(name.0) });
        status.ok().map_err(diagnostic)?;
        if fetched == 0 {
            break;
        }
        if fetched as usize > names.len() {
            return Err(BackendMsg::DaReadPayloadInvalid);
        }
        if nodes.len() + fetched as usize > MAX_BROWSE_NODES {
            return Err(browse_limit());
        }
        for name in names.iter().take(fetched as usize) {
            if name.is_null() {
                return Err(BackendMsg::DaEmptyResult);
            }
            let text = name
                .to_os_string()
                .into_string()
                .map_err(|_| BackendMsg::DaReadPayloadInvalid)?;
            if text.is_empty() {
                return Err(BackendMsg::DaEmptyResult);
            }
            let branch = filter == OPC_BRANCH;
            let node_id = if branch {
                if text.contains(SEPARATOR) {
                    return Err(BackendMsg::DaReadPayloadInvalid);
                }
                if path.is_empty() {
                    text.clone()
                } else {
                    format!("{path}{SEPARATOR}{text}")
                }
            } else if filter == OPC_FLAT {
                text.clone()
            } else {
                // SAFETY: the borrowed input remains alive during GetItemID.
                let id = unsafe { browser.GetItemID(PCWSTR(name.as_ptr())) }.map_err(diagnostic)?;
                // SAFETY: GetItemID transfers a task-allocated PWSTR.
                let id = unsafe { OwnedPwstr::from_raw(id.0) };
                let id = id
                    .to_os_string()
                    .into_string()
                    .map_err(|_| BackendMsg::DaReadPayloadInvalid)?;
                if id.is_empty() {
                    return Err(BackendMsg::DaEmptyResult);
                }
                id
            };
            nodes.push(BrowseNode {
                node_id,
                name: text,
                kind: if branch {
                    NodeKind::Branch
                } else {
                    NodeKind::Item
                },
                has_children: branch,
            });
        }
    }
    Ok(())
}

fn reply(events: &Sender<Event>, command: &Command, result: Result<EventKind, BackendMsg>) {
    let kind = result.unwrap_or_else(|message| EventKind::Error {
        operation: command.kind.operation(),
        message,
    });
    let _ = events.send(Event {
        owner: command.owner,
        origin: command.request_id.into(),
        kind,
    });
}

impl DaHost for NativeHost {
    fn run_discovery(&self, command: Command, events: &Sender<Event>, cancel: &CancellationToken) {
        if let CommandKind::Discover { host, da_auth } = &command.kind {
            let result = self.discover(host, da_auth.as_ref(), cancel, events);
            if cancel.is_cancelled() {
                return;
            }
            reply(
                events,
                &command,
                result.map(|servers| EventKind::Servers {
                    host: host.clone(),
                    servers,
                }),
            );
        }
    }

    fn run_session(
        &self,
        id: SessionId,
        commands: &mut UnboundedReceiver<Command>,
        events: &Sender<Event>,
    ) {
        let Some(command) = commands.blocking_recv() else {
            return;
        };
        let CommandKind::Connect { endpoint } = &command.kind else {
            return;
        };
        if !endpoint.da_auth_valid() {
            reply(events, &command, Err(BackendMsg::DaAuthenticationFailed));
            return;
        }
        let apartment = ComApartment::mta().map_err(diagnostic);
        let _identity = match NetworkIdentity::enter(
            &endpoint.host,
            endpoint.da_auth.as_ref(),
            events,
            id.into(),
        ) {
            Ok(guard) => guard,
            Err(error) => {
                reply(events, &command, Err(error));
                return;
            }
        };
        let result = apartment.as_ref().map_err(Clone::clone).and_then(|apt| {
            session::Session::open(self, apt, endpoint, id, command.request_id, events)
        });
        let (mut session, info, snapshot) = match result {
            Ok(open) => open,
            Err(error) => {
                reply(events, &command, Err(error));
                return;
            }
        };
        reply(
            events,
            &command,
            Ok(EventKind::Connected {
                endpoint: endpoint.clone(),
                info,
            }),
        );
        session.announce(id, snapshot, events);
        while let Some(next) = commands.blocking_recv() {
            if matches!(next.kind, CommandKind::Disconnect) {
                let reason = session
                    .close()
                    .err()
                    .unwrap_or(BackendMsg::ConnectionClosed);
                reply(events, &next, Ok(EventKind::Disconnected { reason }));
                return;
            }
            session.run(&next, events);
        }
        if let Err(message) = session.close() {
            let _ = events.send(Event {
                owner: id.into(),
                origin: Origin::Unsolicited,
                kind: EventKind::Log { message },
            });
        }
    }
}

pub(crate) fn spawn(events: Sender<Event>) -> super::WorkerHandle {
    let (tx, rx) = tokio::sync::mpsc::unbounded_channel();
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    let join = std::thread::Builder::new()
        .name("opc-da".into())
        .spawn(move || {
            let outcome = run_router(
                Arc::new(NativeHost::default()),
                rx,
                events,
                SESSION_JOIN_BUDGET,
            );
            let _ = done_tx.send(());
            outcome
        });
    match join {
        Ok(join) => super::WorkerHandle::new(tx, join, done_rx),
        Err(_) => super::WorkerHandle::closed(done_rx),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Test the actual outbound tokens with no network contact. NEW_CREDENTIALS
    /// does not validate these synthetic names until remote authentication.
    #[test]
    fn outbound_logons_are_thread_local_and_reverted() {
        use windows::Win32::Foundation::{ERROR_NO_TOKEN, LUID};
        use windows::Win32::Security::{
            GetTokenInformation, TOKEN_QUERY, TOKEN_STATISTICS, TokenStatistics,
        };
        use windows::Win32::System::Threading::{GetCurrentThread, OpenThreadToken};

        fn thread_logon() -> Option<LUID> {
            let mut handle = HANDLE::default();
            // SAFETY: pseudo-handle names the current thread. Output is writable.
            if let Err(error) =
                unsafe { OpenThreadToken(GetCurrentThread(), TOKEN_QUERY, true, &mut handle) }
            {
                assert_eq!(
                    error.code(),
                    windows::core::HRESULT::from_win32(ERROR_NO_TOKEN.0)
                );
                return None;
            }
            // SAFETY: OpenThreadToken returned a unique closeable handle.
            let token = unsafe { OwnedHandle::from_raw(handle) };
            let mut info = TOKEN_STATISTICS::default();
            let mut len = 0;
            // SAFETY: the buffer matches the TokenStatistics class exactly.
            unsafe {
                GetTokenInformation(
                    token.raw(),
                    TokenStatistics,
                    Some(std::ptr::from_mut(&mut info).cast()),
                    size_of::<TOKEN_STATISTICS>() as u32,
                    &mut len,
                )
            }
            .unwrap();
            Some(info.AuthenticationId)
        }

        // COM startup is process-wide. Other Windows tests may have already
        // marshalled interfaces, so exercise startup in a fresh test process.
        const CHILD: &str = "OPCLOOK_TEST_DA_CLOAKING";
        if std::env::var_os(CHILD).is_none() {
            let status = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "outbound_logons_are_thread_local_and_reverted",
                    "--nocapture",
                ])
                .env(CHILD, "1")
                .status()
                .unwrap();
            assert!(status.success());
            return;
        }

        let _sta = initialize_com_security().unwrap();
        assert_eq!(COM_SECURITY.get(), Some(&Ok(())));
        let (events, receiver) = std::sync::mpsc::channel();
        let auth = DaCredentials::new(r"TEST-PC\reader", "synthetic").unwrap();
        assert!(
            NetworkIdentity::enter("localhost", Some(&auth), &events, Owner::Discovery).is_err()
        );
        assert!(
            NetworkIdentity::enter("host", None, &events, Owner::Discovery)
                .unwrap()
                .is_none()
        );
        assert!(thread_logon().is_none());
        let search = NetworkIdentity::enter("host", Some(&auth), &events, Owner::Discovery)
            .unwrap()
            .unwrap();
        let first = thread_logon().unwrap();
        std::thread::scope(|scope| {
            scope.spawn(|| {
                let _mta = ComApartment::mta().unwrap();
                assert!(thread_logon().is_none());
                let other = DaCredentials::new(r"TEST-PC\observer", "synthetic").unwrap();
                let open = || {
                    NetworkIdentity::enter("host", Some(&other), &events, SessionId::FIRST.into())
                        .unwrap()
                        .unwrap()
                };
                let guard = open();
                let second = thread_logon().unwrap();
                assert_ne!(first, second);
                drop(guard);
                assert!(thread_logon().is_none());
                let _reconnect = open();
                let third = thread_logon().unwrap();
                assert_ne!(second, third);
                assert_ne!(first, third);
            });
        });
        assert_eq!(thread_logon(), Some(first));
        drop(search);
        assert!(thread_logon().is_none());
        assert!(receiver.try_recv().is_err());
    }

    #[test]
    fn server_list_diagnosis_uses_the_native_code_and_preserves_other_errors() {
        let code = ErrorCode::CLASS_NOT_REGISTERED;
        assert_eq!(
            server_list_error("", &ClassicError::from_code(code)),
            BackendMsg::DaServerListClassNotRegistered {
                host: String::new(),
                hresult: code.raw(),
            }
        );
        let other = ClassicError::from_code(ErrorCode::NO_INTERFACE).with_message(code.to_string());
        assert_eq!(
            server_list_error("remote", &other),
            BackendMsg::DaServerListHostUnavailable {
                code: other.code().raw(),
                host: "remote".into(),
                detail: other.to_string(),
            }
        );
    }
}
