//! One SDK attribute projection for registration and recovery. A contract is
//! pinned on first Add; observing a different contract never ratifies it.
use super::{
    Arc, AttributeId, BackendMsg, HashMap, ItemInfo, ItemKey, NodeId, NumericRange, QualifiedName,
    ReadValueId, TimestampsToReturn, UaDataValue, UaSession, status_text, ua_access_current_write,
    ua_type_name, ua_variant_scalar,
};
use crate::bff::model::{UaBinding, UaItemMetadata, UaService};
use opcua::types::Variant;

const ATTRIBUTES: [AttributeId; 4] = [
    AttributeId::DataType,
    AttributeId::UserAccessLevel,
    AttributeId::ValueRank,
    AttributeId::ArrayDimensions,
];
const MAX_DIMENSIONS: usize = 32;

fn good(value: &&UaDataValue) -> bool {
    value.status.is_none_or(|status| status.is_good())
}

fn dimensions(value: Option<&UaDataValue>) -> Option<Vec<u32>> {
    let Variant::Array(array) = value.filter(good)?.value.as_ref()? else {
        return None;
    };
    if array.values.len() > MAX_DIMENSIONS {
        return None;
    }
    array
        .values
        .iter()
        .map(|value| match value {
            Variant::UInt32(n) => Some(*n),
            _ => None,
        })
        .collect()
}

fn data_type_id(value: &UaDataValue, namespaces: &HashMap<u16, Arc<str>>) -> Option<Arc<str>> {
    let Variant::NodeId(node) = value.value.as_ref()? else {
        return None;
    };
    let id = super::core::bounded_struct_type_label("", node)?;
    if node.namespace == 0 {
        return Some(id.into());
    }
    // A type can belong to a different namespace than the variable.
    let uri = namespaces.get(&node.namespace)?;
    if uri.len() > 256 {
        return None;
    }
    Some(format!("{}:{uri};{id}", uri.len()).into())
}

fn verified_shape(binding: &UaBinding) -> bool {
    match binding.value_rank {
        Some(1..=32) => binding
            .array_dimensions
            .as_ref()
            .is_some_and(|dims| i32::try_from(dims.len()).ok() == binding.value_rank),
        // Scalar, any rank, scalar-or-vector, or variable number of dimensions.
        // ArrayDimensions is optional for these declarations.
        Some(-3..=0) => binding.array_dimensions.as_ref().is_none_or(Vec::is_empty),
        _ => false,
    }
}

/// NamespaceArray[1] is the local server ApplicationUri. The canonical NodeId
/// includes the numeric index as well as the typed identifier. Do not silently
/// follow a remap while the owner's persisted path still uses the old index.
pub(super) fn same_target(
    baseline: &UaBinding,
    node: &NodeId,
    namespaces: &HashMap<u16, Arc<str>>,
) -> bool {
    let matches = |index, expected: &str| {
        super::recovery::namespace_matches(Some(expected), namespaces.get(&index).map(Arc::as_ref))
    };
    matches(1, &baseline.server_uri)
        && matches(node.namespace, &baseline.namespace_uri)
        && baseline.identifier.as_ref() == node.to_string()
}

fn attribute_row(values: &[UaDataValue], index: usize) -> &[UaDataValue] {
    values
        .get(index.saturating_mul(ATTRIBUTES.len())..)
        .map(|tail| tail.get(..ATTRIBUTES.len()).unwrap_or(tail))
        .unwrap_or_default()
}

impl UaSession {
    pub(super) async fn read_binding_attributes(
        &mut self,
        plan: &[(ItemKey, NodeId)],
        revision: u64,
    ) -> Result<Vec<UaDataValue>, BackendMsg> {
        let requests: Vec<_> = plan
            .iter()
            .flat_map(|(_, node)| {
                ATTRIBUTES.into_iter().map(|attribute| ReadValueId {
                    node_id: node.clone(),
                    attribute_id: attribute as u32,
                    index_range: NumericRange::None,
                    data_encoding: QualifiedName::null(),
                })
            })
            .collect();
        let values = self
            .read_values_chunked_scoped(&requests, TimestampsToReturn::Neither, 0.0, Some(revision))
            .await?;
        // After recovery scalar-only sessions do not need a DataType tree.
        // Future additions can still request the decoder before monitoring.
        if self.types.is_none()
            && values.chunks(ATTRIBUTES.len()).any(|row| {
                matches!(
                    row.first().filter(good).and_then(|dv| dv.value.as_ref()),
                    Some(Variant::NodeId(id)) if id.namespace != 0
                )
            })
        {
            self.load_type_tree().await?;
        }
        Ok(values)
    }

    /// Check only the addressed node before a write. A folder refresh does
    /// not establish current type, shape or user permissions.
    pub(in crate::bff::ua) async fn verify_write_target(
        &mut self,
        key: ItemKey,
        node: &NodeId,
        revision: u64,
    ) -> Result<Option<UaItemMetadata>, BackendMsg> {
        let values = self
            .read_binding_attributes(&[(key, node.clone())], revision)
            .await?;
        if !self.identity_is_current(revision) {
            return Err(BackendMsg::UaIdentityChanged {
                service: UaService::Write,
            });
        }
        let (info, fact, _) = self.observe_binding(key, node, &values, 0);
        Ok((!info.writable).then_some(fact))
    }

    pub(super) fn observe_binding(
        &mut self,
        key: ItemKey,
        node: &NodeId,
        values: &[UaDataValue],
        index: usize,
    ) -> (ItemInfo, UaItemMetadata, Option<super::StatusCode>) {
        let row = attribute_row(values, index);
        let data = row.first().filter(good);
        let access = row.get(1).filter(good);
        let rank = match row.get(2).filter(good).and_then(|dv| dv.value.as_ref()) {
            Some(Variant::Int32(n)) => Some(*n),
            _ => None,
        };
        let level = super::items::user_access_level(access);
        let actual = self
            .namespaces
            .get(&1)
            .zip(self.namespaces.get(&node.namespace))
            .map(|(server, namespace)| UaBinding {
                server_uri: server.clone(),
                namespace_uri: namespace.clone(),
                identifier: node.to_string().into(),
                data_type: data.and_then(|dv| data_type_id(dv, &self.namespaces)),
                value_rank: rank,
                array_dimensions: dimensions(row.get(3)),
                user_access_level: level,
            });
        let scalar = data.and_then(ua_variant_scalar);
        let data_type = scalar
            .map(|ty| ua_type_name(ty).to_string())
            .or_else(|| data.and_then(|dv| self.struct_type_name(dv)));
        let type_id = scalar.map(|ty| ty as u16);
        if let Some(ty) = scalar {
            self.node_types.insert(key, ty);
        } else {
            self.node_types.remove(&key);
        }

        let baseline = actual.as_ref().map(|new| {
            self.bindings
                .entry(key)
                .or_insert_with(|| Arc::new(new.clone()))
                .clone()
        });
        let compatible = actual.as_ref().is_some_and(|observed| {
            row.len() == ATTRIBUTES.len()
                && Some(observed) == baseline.as_deref()
                && observed.data_type.is_some()
                && verified_shape(observed)
                && observed.user_access_level.is_some()
        });
        let granted = access.and_then(ua_access_current_write).unwrap_or(false);
        let needs_decoder = matches!(data.and_then(|dv| dv.value.as_ref()),
            Some(Variant::NodeId(id)) if id.namespace != 0);
        let decoder_failed = needs_decoder && self.decoder_issue.is_some();
        let writable = granted && compatible && scalar.is_some() && !decoder_failed;
        if writable {
            self.write_allowed.insert(key);
        } else {
            self.write_allowed.remove(&key);
        }
        let diagnostic = row
            .iter()
            .take(if rank.is_some_and(|n| n > 0) { 4 } else { 3 })
            .filter_map(|dv| dv.status)
            .find(|status| !status.is_good())
            .map(|status| BackendMsg::UaBadStatus {
                status: status_text(status),
            })
            .or_else(|| {
                if decoder_failed {
                    self.decoder_issue
                        .as_ref()
                        .map(|cause| BackendMsg::StructTypesUnavailable {
                            cause: cause.clone(),
                        })
                } else {
                    None
                }
            })
            .or_else(|| {
                (!compatible).then_some(BackendMsg::UaIdentityChanged {
                    service: UaService::Write,
                })
            });
        let fact = UaItemMetadata {
            key,
            data_type: data_type.clone(),
            type_id,
            // A raw write bit alone must never re-enable a blocked UI row.
            user_access_level: if granted && !writable { None } else { level },
            diagnostic,
        };
        let info = ItemInfo {
            da_access_rights: None,
            data_type,
            type_id,
            writable,
            ua_binding: baseline,
        };
        (info, fact, row.first().and_then(|dv| dv.status))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::bff::model::{ItemSpec, SessionId, Value, WriteRequest};
    use crate::bff::ua::live_tests::{Harness, TestServer};
    use crate::bff::ua::{io, session};

    #[test]
    fn identity_requires_server_namespace_and_typed_node_at_the_original_index() {
        let baseline = UaBinding {
            server_uri: "urn:server".into(),
            namespace_uri: "urn:plant".into(),
            identifier: "ns=2;s=123".into(),
            ..Default::default()
        };
        let node = NodeId::new(2, "123");
        let mut namespaces = HashMap::from([(1, "urn:server".into()), (2, "urn:plant".into())]);
        assert!(same_target(&baseline, &node, &namespaces));
        assert!(!same_target(&UaBinding::default(), &node, &namespaces));
        assert!(!same_target(
            &baseline,
            &NodeId::new(2, 123u32),
            &namespaces
        ));
        namespaces.insert(2, "urn:other".into());
        namespaces.insert(3, "urn:plant".into());
        assert!(!same_target(&baseline, &node, &namespaces));
        assert!(!same_target(&baseline, &NodeId::new(3, "123"), &namespaces));
        namespaces.insert(2, "urn:plant".into());
        namespaces.insert(1, "urn:replacement".into());
        assert!(!same_target(&baseline, &node, &namespaces));
        namespaces.remove(&1);
        assert!(!same_target(&baseline, &node, &namespaces));
    }

    #[test]
    fn short_responses_and_invalid_dimensions_do_not_prove_a_shape() {
        let mut binding = UaBinding::default();
        assert!(!verified_shape(&binding));
        binding.value_rank = Some(2);
        assert!(!verified_shape(&binding));
        binding.array_dimensions = Some(vec![5]);
        assert!(!verified_shape(&binding));
        binding.array_dimensions = Some(vec![5, 6]);
        assert!(verified_shape(&binding));
        let short = [UaDataValue::value_only(3u8)];
        assert!(attribute_row(&short, 1).is_empty());
        assert!(attribute_row(&short, usize::MAX).is_empty());
        let oversized = UaDataValue::value_only(Variant::from(vec![1u32; MAX_DIMENSIONS + 1]));
        assert!(dimensions(Some(&oversized)).is_none());
    }

    #[test]
    fn sdk_add_and_refresh_keep_original_contract_and_fence_queued_writes() {
        let server = TestServer::start(0);
        let rt = tokio::runtime::Builder::new_multi_thread()
            .worker_threads(2)
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            let (tx, _rx) = std::sync::mpsc::channel();
            let cancel = tokio_util::sync::CancellationToken::new();
            let mut session = session::connect(
                SessionId::FIRST,
                None,
                Harness::endpoint(&server.url),
                &cancel,
                &tx,
            )
            .await
            .unwrap();
            session.poll_mode = true;
            session.refresh_namespace_context().await.unwrap();
            let key = ItemKey::FIRST;
            let item = |ua_expected| ItemSpec {
                ua_revision: 0,
                key,
                item_id: server.node("Level"),
                ua_expected,
            };
            let write = |ua_revision| WriteRequest {
                key,
                value: Value::F64(5.0),
                type_hint: None,
                ua_revision,
            };
            let mut raced = item(None);
            raced.ua_revision = 1;
            let (stale, _) = session.add_items(&[raced], &tx).await;
            assert!(matches!(
                stale[0].1,
                Err(BackendMsg::UaIdentityChanged { .. })
            ));
            assert!(session.items.is_empty() && session.read_chunk.is_none());
            let (bad, _) = session
                .add_items(&[item(Some(Arc::new(UaBinding::default())))], &tx)
                .await;
            assert!(bad[0].1.is_err());
            assert!(
                session.read_chunk.is_none(),
                "must not dispatch any item Read"
            );
            assert!(session.items.is_empty());
            let (first, _) = session.add_items(&[item(None)], &tx).await;
            let info = first[0].1.as_ref().unwrap();
            assert!(info.writable);
            let accepted = info.ua_binding.as_deref().unwrap().clone();
            assert_eq!(accepted.value_rank, Some(-1));
            assert_eq!(accepted.user_access_level, Some(3));
            assert!(session.types.is_none(), "a scalar needs no type tree");
            assert!(matches!(
                io::write(&mut session, write(1), &mut None).await,
                Err(BackendMsg::UaIdentityChanged {
                    service: UaService::Write
                })
            ));
            assert!(
                io::write(&mut session, write(0), &mut None)
                    .await
                    .unwrap()
                    .accepted()
            );
            let node = session.items.get(&key).unwrap().clone();
            // The same Session still has a cached grant, but the verified
            // dimensions no longer match the server's scalar declaration.
            let mut stale_shape = accepted.clone();
            stale_shape.value_rank = Some(1);
            session.bindings.insert(key, Arc::new(stale_shape));
            let mut fact = None;
            assert!(io::write(&mut session, write(0), &mut fact).await.is_err());
            assert!(fact.is_some() && !session.write_allowed.contains(&key));
            session.bindings.insert(key, Arc::new(accepted.clone()));
            session.decoder_issue = Some(Box::new(BackendMsg::raw("unsupported")));
            let custom_key = ItemKey::new(2).unwrap();
            let custom = [
                UaDataValue::value_only(NodeId::new(node.namespace, 77u32)),
                UaDataValue::value_only(3u8),
                UaDataValue::value_only(-1i32),
                UaDataValue::default(),
            ];
            let (custom_info, fact, _) = session.observe_binding(custom_key, &node, &custom, 0);
            assert!(!custom_info.writable);
            assert!(matches!(
                fact.diagnostic,
                Some(BackendMsg::StructTypesUnavailable { .. })
            ));
            let (_, _, _, scalar_facts) = session.refresh_node_types().await.unwrap();
            assert!(scalar_facts[0].diagnostic.is_none());
            assert!(session.write_allowed.contains(&key));
            session.decoder_issue = None;
            let truncated = [
                UaDataValue::value_only(NodeId::new(0, 11u32)),
                UaDataValue::value_only(3u8),
                UaDataValue::value_only(-1i32),
            ];
            let (incomplete, _, _) = session.observe_binding(key, &node, &truncated, 0);
            assert!(!incomplete.writable);
            assert!(!session.write_allowed.contains(&key));
            session.remove_items(&tx, &[key]).await;

            let mut changed_type = accepted.clone();
            changed_type.data_type = Some("i=6".into());
            let mut changed_rank = accepted.clone();
            changed_rank.value_rank = Some(1);
            changed_rank.array_dimensions = Some(vec![10]);
            let mut changed_rights = accepted.clone();
            changed_rights.user_access_level = Some(1);
            for expected in [changed_type, changed_rank, changed_rights, accepted.clone()] {
                let allowed = expected == accepted;
                let (results, _) = session
                    .add_items(&[item(Some(Arc::new(expected.clone())))], &tx)
                    .await;
                let info = results[0].1.as_ref().unwrap();
                assert_eq!(info.writable, allowed);
                assert_eq!(info.ua_binding.as_deref(), Some(&expected));
                session.write_allowed.clear();
                let (_, _, _, facts) = session.refresh_node_types().await.unwrap();
                assert_eq!(facts[0].user_access_level, allowed.then_some(3));
                assert_eq!(session.write_allowed.contains(&key), allowed);
                if !allowed {
                    assert!(matches!(
                        io::write(&mut session, write(0), &mut None).await,
                        Err(BackendMsg::UaIdentityChanged {
                            service: UaService::Write
                        })
                    ));
                }
                session.remove_items(&tx, &[key]).await;
                assert!(!session.write_allowed.contains(&key));
            }
            session.close().await;
        });
    }
}
