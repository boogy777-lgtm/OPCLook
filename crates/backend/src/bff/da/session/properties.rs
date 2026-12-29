//! On-demand reads on the existing session thread. The UI owns the result cache.
use super::{
    BackendMsg, DaClient, DaProperty, ItemError, MAX_TEXT_BYTES, VarType, da_convert, item_error,
    sdk_failure, truncate_diagnostic,
};
use opc_classic_types::{ErrorCode, Result as NativeResult, Value as Native};
use opc_da_bindings::client::{PropertyDescription, PropertyValue};

const IDS: [u32; 13] = [
    6, 100, 101, 103, 102, 105, 104, 106, 107, 307, 308, 309, 310,
];
const MAX_AVAILABLE: usize = 4096;
const MAX_ERROR_LOOKUPS: usize = 4;

fn scalar(vt: u16) -> bool {
    use VarType as T;
    matches!(
        VarType(vt),
        T::EMPTY
            | T::NULL
            | T::I1
            | T::I2
            | T::I4
            | T::I8
            | T::INT
            | T::UI1
            | T::UI2
            | T::UI4
            | T::UI8
            | T::UINT
            | T::R4
            | T::R8
            | T::CY
            | T::DATE
            | T::BOOL
            | T::BSTR
            | T::ERROR
    )
}

fn bounded(text: String) -> Result<String, BackendMsg> {
    if text.len() > MAX_TEXT_BYTES {
        return Err(BackendMsg::DaPropertyLimit);
    }
    Ok(text)
}

fn display(value: Native) -> Result<String, BackendMsg> {
    match value {
        Native::String(text) => bounded(text),
        Native::Empty => Ok("VT_EMPTY".into()),
        Native::Error(code) => Err(item_error(ItemError { code })),
        Native::Bytes(_) | Native::Array(_) => Err(BackendMsg::DaReadPayloadInvalid),
        other => Ok(da_convert::decode(other)?.to_string()),
    }
}

// One bounded negative/positive lookup cache per explicit request and LCID.
// No GetErrorString on data-change, polling, or bulk-registration paths.
fn explanations(
    mut lookup: impl FnMut(ErrorCode) -> NativeResult<String>,
) -> impl FnMut(BackendMsg) -> BackendMsg {
    let mut cache = Vec::<(i32, Option<String>)>::new();
    move |mut msg| {
        if let BackendMsg::DaHresult {
            code,
            detail,
            server,
        } = &mut msg
        {
            truncate_diagnostic(detail);
            if let Some((_, text)) = cache.iter().find(|(seen, _)| *seen == *code) {
                *server = text.clone();
            } else if cache.len() < MAX_ERROR_LOOKUPS {
                *server = lookup(ErrorCode::from_raw(*code))
                    .ok()
                    .filter(|s| !s.trim().is_empty() && s.len() <= MAX_TEXT_BYTES);
                cache.push((*code, server.clone()));
            }
        }
        msg
    }
}

pub(super) fn read(
    client: &DaClient<'_>,
    item: &str,
    locale: u32,
) -> Result<Vec<DaProperty>, BackendMsg> {
    let mut explain = explanations(|code| client.error_string(code, locale));
    let api = client.properties().map_err(|e| explain(sdk_failure(e)))?;
    let available = api.available(item).map_err(|e| explain(sdk_failure(e)))?;
    collect(
        available,
        |ids| api.values(item, ids),
        |ids| api.lookup_item_ids(item, ids),
        explain,
    )
}

fn collect(
    mut available: Vec<PropertyDescription>,
    values: impl FnOnce(&[u32]) -> NativeResult<Vec<Result<PropertyValue, ItemError>>>,
    related: impl FnOnce(&[u32]) -> NativeResult<Vec<Result<String, ItemError>>>,
    mut explain: impl FnMut(BackendMsg) -> BackendMsg,
) -> Result<Vec<DaProperty>, BackendMsg> {
    // Ronbb materializes QueryAvailableProperties before returning. Cap
    // everything retained or requested from that point onward.
    if available.len() > MAX_AVAILABLE {
        return Err(BackendMsg::DaPropertyLimit);
    }
    let mut rows = Vec::with_capacity(available.len().min(IDS.len()));
    let mut ids = Vec::with_capacity(IDS.len());
    for id in IDS {
        let Some(property) = available.iter_mut().find(|p| p.id == id) else {
            continue;
        };
        let vt = property.data_type.raw();
        let value = if scalar(vt) {
            ids.push(id);
            Err(BackendMsg::ItemNoResult)
        } else {
            Err(BackendMsg::DaPropertyType { vt })
        };
        rows.push(DaProperty {
            id,
            description: bounded(std::mem::take(&mut property.description))?,
            value,
            related: Err(BackendMsg::ItemNoResult),
        });
    }
    drop(available);
    if ids.is_empty() {
        return Ok(rows);
    }
    let mut data = positions(values(&ids), ids.len());
    let mut links = positions(related(&ids), ids.len());
    for row in &mut rows {
        if !ids.contains(&row.id) {
            continue;
        }
        row.value = data()
            .and_then(|property| {
                if row.id != property.id {
                    return Err(BackendMsg::ItemNoResult);
                }
                display(property.value)
            })
            .map_err(&mut explain);
        row.related = links()
            .and_then(bounded)
            .and_then(|id| {
                if id.trim().is_empty() || id.contains('\0') {
                    Err(BackendMsg::ItemNoResult)
                } else {
                    Ok(id)
                }
            })
            .map_err(&mut explain);
    }
    Ok(rows)
}

fn positions<T>(
    reply: NativeResult<Vec<Result<T, ItemError>>>,
    count: usize,
) -> impl FnMut() -> Result<T, BackendMsg> {
    let mut reply = reply.map_err(sdk_failure).and_then(|values| {
        if values.len() == count {
            Ok(values.into_iter())
        } else {
            Err(BackendMsg::ItemNoResult)
        }
    });
    move || match &mut reply {
        Ok(values) => values
            .next()
            .ok_or(BackendMsg::ItemNoResult)?
            .map_err(item_error),
        Err(error) => Err(error.clone()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use opc_classic_types::{Error, ValueType};

    fn property(id: u32, vt: u16) -> PropertyDescription {
        PropertyDescription {
            id,
            description: id.to_string(),
            data_type: ValueType::from_raw(vt),
        }
    }

    #[test]
    fn diagnostic_truncates_at_utf8_boundary_but_property_value_is_rejected() {
        let prefix = "x".repeat(MAX_TEXT_BYTES - 1);
        let mut text = format!("{prefix}測");
        assert!(matches!(
            bounded(text.clone()),
            Err(BackendMsg::DaPropertyLimit)
        ));
        truncate_diagnostic(&mut text);
        assert_eq!(text, prefix);
        text.push('x');
        assert_eq!(bounded(text.clone()).unwrap(), text);
    }

    #[test]
    fn one_bounded_read_preserves_zero_partial_failure_and_unsupported_type() {
        let mut calls = 0;
        let rows = collect(
            vec![
                property(309, 0x2003),
                property(102, 3),
                property(103, 3),
                property(103, 3),
                property(999, 3),
            ],
            |ids| {
                assert_eq!(ids, [103, 102]);
                Ok(vec![
                    Ok(PropertyValue {
                        id: 103,
                        value: Native::I32(0),
                    }),
                    Err(ItemError {
                        code: ErrorCode::INVALID_ARGUMENT,
                    }),
                ])
            },
            |ids| {
                assert_eq!(ids, [103, 102]);
                Ok(vec![
                    Ok("plant.low".into()),
                    Err(ItemError {
                        code: ErrorCode::INVALID_ARGUMENT,
                    }),
                ])
            },
            explanations(|_| {
                calls += 1;
                Err(Error::from_code(ErrorCode::NO_INTERFACE))
            }),
        )
        .unwrap();
        assert_eq!(calls, 1);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].value.as_deref(), Ok("0"));
        assert_eq!(rows[0].related.as_deref(), Ok("plant.low"));
        assert!(matches!(
            rows[1].value,
            Err(BackendMsg::DaHresult { server: None, .. })
        ));
        assert!(matches!(
            rows[2].value,
            Err(BackendMsg::DaPropertyType { vt: 0x2003 })
        ));
    }

    #[test]
    fn no_available_property_causes_no_follow_up_calls() {
        let rows = collect(vec![property(999, 3)], |_| panic!(), |_| panic!(), |e| e).unwrap();
        assert!(rows.is_empty());
    }

    #[test]
    fn related_id_is_never_truncated_or_shifted() {
        let rows = collect(
            vec![property(6, 3), property(100, 8)],
            |_| Ok(vec![]),
            |_| Ok(vec![Ok("x".repeat(MAX_TEXT_BYTES + 1)), Ok("units".into())]),
            |e| e,
        )
        .unwrap();
        assert!(
            rows.iter()
                .all(|row| matches!(row.value, Err(BackendMsg::ItemNoResult)))
        );
        assert!(matches!(rows[0].related, Err(BackendMsg::DaPropertyLimit)));
        assert_eq!(rows[1].related.as_deref(), Ok("units"));
    }
}
