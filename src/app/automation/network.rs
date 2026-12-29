//! No global adapter selection by a CLI. Capture one validated binding per connection.
use super::{App, Outcome};
use crate::bff::{
    model::{EndpointSpec, Protocol, SessionId, UaUrl},
    net::NetworkBinding,
};
use crate::net::{AdapterId, AdapterInfo, AdapterSelection, NetError, inventory_adapters};
use opclook_control::Operation;
use serde_json::json;
use std::net::IpAddr;

const MAX_ADAPTERS: usize = 64;
const MAX_IPS_PER_ADAPTER: usize = 32;
const ADAPTER_NAME_BYTES: usize = 128;

type Inventory = Result<Vec<AdapterInfo>, &'static str>;

pub(super) fn read(op: &Operation) -> Inventory {
    match op {
        Operation::Network { .. } => (),
        Operation::Connect { url, .. } => {
            if url
                .parse::<UaUrl>()
                .map_err(|_| "invalid_url")?
                .is_loopback()
            {
                return Ok(Vec::new());
            }
        }
        _ => return Ok(Vec::new()),
    }
    inventory_adapters().map_err(|e| match e {
        NetError::UnsupportedPlatform => "inventory_unsupported",
        _ => "refresh_failed",
    })
}

fn resolve(
    adapters: &[AdapterInfo],
    id: AdapterId,
    ip: Option<IpAddr>,
) -> Result<NetworkBinding, &'static str> {
    if id.is_unspecified() {
        return Err("invalid_adapter");
    }
    let mut matching = adapters.iter().filter(|a| a.id == id && !a.is_loopback);
    let card = matching.next().ok_or("adapter_missing")?;
    if matching.next().is_some() {
        return Err("ambiguous_adapter");
    }
    if !card.is_up() {
        return Err("adapter_down");
    }
    let mut selected = card.addresses.iter().filter(|a| {
        !a.ip.is_loopback() && !a.ip.is_unspecified() && ip.is_none_or(|ip| a.ip == ip)
    });
    let address = selected.next().ok_or("address_missing")?;
    if selected.next().is_some() {
        return Err("ambiguous_address");
    }
    let binding = card.network_binding_for(*address);
    if binding.interface_index_for(address.ip).is_none() {
        return Err("missing_interface_index");
    }
    Ok(binding)
}

pub(super) fn refresh(
    app: &mut App,
    inventory: Inventory,
    adapter: Option<String>,
    ip: Option<IpAddr>,
) -> Outcome {
    let cards = inventory?;
    let binding = adapter
        .as_deref()
        .map(|name| {
            let id = AdapterId::parse(name).map_err(|_| "invalid_adapter")?;
            resolve(&cards, id, ip)
        })
        .transpose();
    // Refresh the shared in-memory list even when the requested NIC vanished.
    // Only the operator can reconcile preferences to a replacement address.
    let saved = app.settings.adapter_selection();
    let ip = app.settings.selected_local_ip();
    let valid = saved
        .adapter_id()
        .zip(ip)
        .is_some_and(|(id, ip)| resolve(&cards, id, Some(ip)).is_ok());
    app.replace_inventory(cards);
    if valid {
        app.network.resolve(saved, ip);
    } else {
        app.network.resolve(AdapterSelection::None, None);
    }
    let binding = binding?;
    let selected = app.network.lease.as_ref().map(|lease| lease.adapter.id);
    let mut usable = app
        .network
        .adapters
        .iter()
        .filter(|c| c.is_usable() && !c.id.is_unspecified() && !c.is_loopback);
    let list: Vec<_> = usable
        .by_ref()
        .take(MAX_ADAPTERS)
        .map(|c| {
            let addresses: Vec<_> = c
                .addresses
                .iter()
                .take(MAX_IPS_PER_ADAPTER)
                .map(|a| a.ip)
                .collect();
            json!({
                "id": c.id, "name": super::short(&c.name, ADAPTER_NAME_BYTES),
                "more_ips": c.addresses.len() > addresses.len(), "ips": addresses,
                "selected": selected == Some(c.id),
                "ipv4_index": c.if_index, "ipv6_index": c.ipv6_if_index
            })
        })
        .collect();
    let truncated = usable.next().is_some();
    let mut result = json!({"truncated":truncated,
        "resolved":binding.map(|b|json!({"adapter":adapter,"ip":b.local_ip,"index":b.interface_index_for(b.local_ip)}))});
    if let Some(fields) = result.as_object_mut() {
        fields.insert("adapters".into(), serde_json::Value::Array(list));
    }
    Ok(result)
}

fn binding(
    app: &App,
    target: &UaUrl,
    cards: &[AdapterInfo],
    adapter: Option<String>,
    ip: Option<IpAddr>,
) -> Result<NetworkBinding, &'static str> {
    if target.is_loopback() {
        if adapter.is_some() || ip.is_some() {
            return Err("binding_conflict");
        }
        return Ok(target
            .host()
            .parse::<IpAddr>()
            .map_or_else(|_| NetworkBinding::loopback(), NetworkBinding::loopback_for));
    }
    let (id, ip) = match (adapter, ip) {
        (Some(id), Some(ip)) => (AdapterId::parse(&id).map_err(|_| "invalid_adapter")?, ip),
        (None, None) => {
            let lease = app.network.lease.as_ref().ok_or("adapter_required")?;
            (lease.adapter.id, lease.local_ip())
        }
        _ => return Err("adapter_required"),
    };
    if target
        .host()
        .parse::<IpAddr>()
        .is_ok_and(|remote| remote.is_ipv4() != ip.is_ipv4())
    {
        return Err("address_family_mismatch");
    }
    resolve(cards, id, Some(ip))
}

pub(super) fn connect(
    app: &mut App,
    inventory: Inventory,
    url: String,
    adapter: Option<String>,
    ip: Option<IpAddr>,
) -> Result<SessionId, &'static str> {
    let target = url.parse::<UaUrl>().map_err(|_| "invalid_url")?;
    let source = binding(app, &target, &inventory?, adapter, ip)?;
    let identity = target.identity();
    let mut existing = app.sessions.iter().filter(|s| {
        s.protocol() == Protocol::OpcUa
            && s.endpoint()
                .address
                .parse::<UaUrl>()
                .is_ok_and(|u| u.identity() == identity)
    });
    if let Some(view) = existing.next() {
        if existing.next().is_some() {
            return Err("ambiguous_session");
        }
        if view.endpoint().ua_bind.as_ref() != Some(&source) {
            return Err("binding_conflict");
        }
        // Never re-authenticate, replace a profile or reset the operator's active tab.
        if view.state == super::SessionState::Disconnected {
            return Err("session_disconnected");
        }
        if !view.visible {
            return Err("session_hidden");
        }
        return Ok(view.id);
    }
    if app.dialogs.any_open() || app.csv_import.is_some() {
        return Err("operator_busy");
    }
    let mut endpoint = EndpointSpec::ua(url);
    endpoint.ua_bind = Some(source);
    endpoint.acquisition = Some(opclook_engine::recommended_acquisition(Protocol::OpcUa));
    if !app.connect_endpoint(endpoint) {
        return Err("connect_failed");
    }
    app.active_session.ok_or("connect_failed")
}
