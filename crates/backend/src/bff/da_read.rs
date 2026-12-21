//! Ordered synchronous DA reads, independent of COM handle representation.
//! The client reports an unsupported VARIANT as a conversion failure for the
//! entire call. Isolate dynamic and unfamiliar types without retrying Device
//! reads, which may observe a different physical sample.
use super::model::{BackendMsg, DataValue, ItemKey, VarType};
use crate::constants::READ_MAX_ITEMS_PER_CALL;

#[derive(Clone, Copy)]
pub(super) struct Target<H> {
    pub client: u32,
    pub server: H,
    pub canonical: VarType,
}

impl<H> Target<H> {
    fn batchable(&self) -> bool {
        use VarType as T;
        matches!(
            self.canonical,
            T::BOOL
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
                | T::ERROR
                | T::BSTR
        )
    }
}

type Sample = Result<(u32, DataValue), BackendMsg>;

pub(super) fn read<H: Copy>(
    requests: impl Iterator<Item = (ItemKey, Option<Target<H>>)>,
    mut fetch: impl FnMut(&[H]) -> Result<Vec<Sample>, BackendMsg>,
) -> Vec<(ItemKey, DataValue)> {
    let mut pending = requests.peekable();
    let mut values = Vec::new();
    let mut handles = Vec::new();
    let mut clients = Vec::new();
    while let Some((key, target)) = pending.next() {
        let Some(target) = target else {
            values.push((key, DataValue::bad(BackendMsg::SignalNotSubscribed)));
            continue;
        };
        handles.push(target.server);
        clients.push((key, target.client));
        if target.batchable() {
            while handles.len() < READ_MAX_ITEMS_PER_CALL {
                let Some((next, Some(item))) =
                    pending.next_if(|(_, item)| item.as_ref().is_some_and(Target::batchable))
                else {
                    break;
                };
                handles.push(item.server);
                clients.push((next, item.client));
            }
        }
        let result = fetch(&handles).and_then(|samples| {
            if samples.len() == handles.len() {
                Ok(samples)
            } else {
                Err(BackendMsg::DaReadPayloadInvalid)
            }
        });
        match result {
            Err(error) => values.extend(
                clients
                    .drain(..)
                    .map(|(key, _)| (key, DataValue::bad(error.clone()))),
            ),
            Ok(samples) => {
                for ((key, expected), sample) in clients.drain(..).zip(samples) {
                    let value = match sample {
                        Ok((client, value)) if client == expected => value,
                        Ok(_) => DataValue::bad(BackendMsg::InvalidItemHandle),
                        Err(error) => DataValue::bad(error),
                    };
                    values.push((key, value));
                }
            }
        }
        handles.clear();
    }
    values
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bff::{
        da_convert::sample,
        model::{Value, ValueOrigin},
    };
    use opc_classic_types::Value as Classic;

    fn target(n: u32) -> (ItemKey, Option<Target<u32>>) {
        (
            ItemKey::new(n).unwrap(),
            Some(Target {
                client: n,
                server: n,
                canonical: VarType::I4,
            }),
        )
    }

    fn result(n: u32) -> Sample {
        Ok((n, sample(Classic::U32(n), 0xc0, 0, ValueOrigin::Read)))
    }

    #[test]
    fn failed_items_absent_keys_and_unknown_types_never_shift_values() {
        let requests = (1..=8).map(|n| {
            let (k, mut item) = target(n);
            match n {
                4 => item = None,
                6 => item.as_mut().unwrap().canonical = VarType::VARIANT,
                _ => {}
            }
            (k, item)
        });
        let mut calls = Vec::new();
        let values = read(requests, |handles| {
            calls.push(handles.to_vec());
            if handles == [6] {
                return Err(BackendMsg::DaVtUnsupported { vt: 0x2003 });
            }
            Ok(handles
                .iter()
                .map(|n| match n {
                    2 => Err(BackendMsg::ItemNoResult),
                    7 => result(99),
                    _ => result(*n),
                })
                .collect())
        });
        assert_eq!(calls, vec![vec![1, 2, 3], vec![5], vec![6], vec![7, 8]]);
        assert_eq!(values.len(), 8);
        for (index, (key, value)) in values.into_iter().enumerate() {
            let n = index as u32 + 1;
            assert_eq!(key.get(), n);
            match n {
                2 => assert!(matches!(value.reason, Some(BackendMsg::ItemNoResult))),
                4 => assert!(matches!(
                    value.reason,
                    Some(BackendMsg::SignalNotSubscribed)
                )),
                6 => assert!(matches!(
                    value.reason,
                    Some(BackendMsg::DaVtUnsupported { .. })
                )),
                7 => assert!(matches!(value.reason, Some(BackendMsg::InvalidItemHandle))),
                _ => assert_eq!(value.value, Value::U64(n.into())),
            }
        }
    }

    #[test]
    fn reads_are_bounded_and_a_short_reply_cannot_shift_the_next_batch() {
        let count = READ_MAX_ITEMS_PER_CALL as u32 + 1;
        let mut calls = 0;
        let values = read((1..=count).map(target), |handles| {
            calls += 1;
            assert!(handles.len() <= READ_MAX_ITEMS_PER_CALL);
            if calls == 1 {
                Ok(vec![])
            } else {
                Ok(handles.iter().copied().map(result).collect())
            }
        });
        assert_eq!(calls, 2);
        assert!(
            values
                .iter()
                .take(READ_MAX_ITEMS_PER_CALL)
                .all(|(_, v)| matches!(v.reason, Some(BackendMsg::DaReadPayloadInvalid)))
        );
        assert_eq!(values.last().unwrap().1.value, Value::U64(count.into()));
    }
}
