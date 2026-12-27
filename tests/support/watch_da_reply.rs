//! Reply shape and semantics for the current DA adapter.
use opclook::bff::model::{BackendMsg, EventKind, ItemInfo, ItemKey, VarType};

pub const EXPECTS_ACK: bool = true;

pub fn registered() -> ItemInfo {
    ItemInfo {
        da_access_rights: Some(3),
        ua_binding: None,
        data_type: Some("VT_R8".into()),
        type_id: Some(VarType::R8.0),
        writable: true,
    }
}

pub fn removed(keys: Vec<ItemKey>, rejected: Option<ItemKey>) -> EventKind {
    EventKind::DaRemoved {
        results: keys
            .into_iter()
            .map(|key| {
                let result = if Some(key) == rejected {
                    Err(BackendMsg::Raw("fixture refusal".into()))
                } else {
                    Ok(())
                };
                (key, result)
            })
            .collect(),
    }
}
