use super::{
    Arc, BackendMsg, DataTypeTreeBuilder, DynamicTypeLoader, GRACEFUL_CLOSE_TIMEOUT, IO_TIMEOUT,
    NodeId, READ_MAX_ITEMS_PER_CALL, ReadValueId, STRUCT_TYPES_TIMEOUT, TimestampsToReturn,
    UaDataValue, UaSession, timeout_drain,
};

/// Bound untrusted labels before cloning or formatting a variable-size NodeId.
pub(super) fn bounded_struct_type_label(name: &str, type_id: &NodeId) -> Option<String> {
    use opcua::types::Identifier;
    const MAX_TYPE_NAME_BYTES: usize = 256;
    if name.len() > MAX_TYPE_NAME_BYTES {
        return None;
    }
    if !name.trim().is_empty() {
        return Some(name.to_owned());
    }
    match &type_id.identifier {
        Identifier::String(value)
            if value
                .value()
                .as_ref()
                .is_none_or(|v| v.len() > MAX_TYPE_NAME_BYTES) =>
        {
            return None;
        }
        Identifier::ByteString(value) if value.len() > MAX_TYPE_NAME_BYTES => return None,
        _ => {}
    }
    let label = type_id.to_string();
    (label.len() <= MAX_TYPE_NAME_BYTES).then_some(label)
}

/// Keep the SDK map and decoder, but verify the Read status and result count
/// before accepting it. The SDK convenience method indexes result[0] directly.
fn checked_namespace_map(values: &[UaDataValue]) -> Option<opcua::types::namespaces::NamespaceMap> {
    use opcua::types::{Variant, namespaces::NamespaceMap};
    let [value] = values else { return None };
    if value.status.is_some_and(|s| !s.is_good()) {
        return None;
    }
    let Variant::Array(array) = value.value.as_ref()? else {
        return None;
    };
    if array.values.len() > usize::from(u16::MAX).saturating_add(1) {
        return None;
    }
    let map = NamespaceMap::new_from_variant_array(&array.values).ok()?;
    // A duplicate URI collapses two server indices in the SDK map. Empty
    // positions are valid holes, but they must never identify a node.
    let distinct = map
        .known_namespaces()
        .keys()
        .filter(|uri| !uri.is_empty())
        .count();
    let populated = array.values.iter().filter(|entry| {
        matches!(entry, Variant::String(s) if s.value().as_ref().is_some_and(|uri| !uri.is_empty()))
    }).count();
    (populated == distinct && map.get_index("http://opcfoundation.org/UA/") == Some(0))
        .then_some(map)
}

fn advertised_read_chunk(values: &[UaDataValue]) -> usize {
    let limit = (match values {
        [value] => Some(value),
        _ => None,
    })
    .and_then(|value| {
        if value.status.is_some_and(|status| !status.is_good()) {
            return None;
        }
        match value.value.as_ref()? {
            opcua::types::Variant::UInt32(n) if *n > 0 => Some(*n as usize),
            _ => None,
        }
    });
    limit
        .unwrap_or(READ_MAX_ITEMS_PER_CALL.max(1))
        .min(READ_MAX_ITEMS_PER_CALL.max(1))
}

fn append_read_chunk(
    values: &mut Vec<UaDataValue>,
    mut chunk_values: Vec<UaDataValue>,
    size: usize,
) -> Result<bool, BackendMsg> {
    if chunk_values.len() > size {
        return Err(BackendMsg::UaServiceError {
            service: crate::bff::model::UaService::Read,
            detail: format!(
                "Read returned {} results for {size} operations",
                chunk_values.len()
            ),
        });
    }
    let complete = chunk_values.len() == size;
    values.append(&mut chunk_values);
    Ok(complete)
}

impl UaSession {
    /// Capture the remote-session revision only while namespace identity is ready.
    /// A later check rejects replies from a session which was lost or replaced.
    pub(in crate::bff::ua) fn identity_revision(&self) -> Option<u64> {
        use std::sync::atomic::Ordering;
        if !self.identity_gate.load(Ordering::SeqCst) {
            return None;
        }
        let revision = self.recovery.borrow().0;
        self.identity_gate
            .load(Ordering::SeqCst)
            .then_some(revision)
    }

    pub(in crate::bff::ua) fn identity_is_current(&self, revision: u64) -> bool {
        self.identity_revision() == Some(revision)
    }

    /// Stop all value delivery and require owner-driven SDK session close when
    /// an Add's SDK side effects span two remote-session revisions.
    pub(in crate::bff::ua) fn check_add_scope(
        &mut self,
        revision: u64,
        service: crate::bff::model::UaService,
    ) -> bool {
        if self.identity_quarantined.is_none() && self.identity_is_current(revision) {
            return true;
        }
        self.quarantine_add(service);
        false
    }

    pub(in crate::bff::ua) fn quarantine_add(&mut self, service: crate::bff::model::UaService) {
        self.block_pushes();
        self.identity_quarantined.get_or_insert(service);
    }

    pub(in crate::bff::ua) fn block_pushes(&self) {
        self.identity_gate
            .store(false, std::sync::atomic::Ordering::SeqCst);
        self.push_keys
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
    }

    /// Unknown or changed namespace indices cannot safely identify the old item.
    pub(in crate::bff::ua) fn validate_namespace_identity(
        &self,
        snapshot_fresh: bool,
    ) -> Vec<super::ItemKey> {
        let mut blocked = Vec::new();
        let fresh = snapshot_fresh && self.namespace_revision == Some(self.recovery.borrow().0);
        for (&key, node) in &self.items {
            if !fresh
                || self.identity_blocked.contains(&key)
                || !self.bindings.get(&key).is_some_and(|expected| {
                    super::binding::same_target(expected, node, &self.namespaces)
                })
            {
                blocked.push(key);
            }
        }
        blocked.sort_unstable();
        blocked
    }

    pub(in crate::bff::ua) async fn refresh_node_types(
        &mut self,
    ) -> Result<(usize, usize, u64, Vec<crate::bff::model::UaItemMetadata>), BackendMsg> {
        let revision = self
            .identity_revision()
            .ok_or(BackendMsg::UaIdentityChanged {
                service: crate::bff::model::UaService::Read,
            })?;
        let total = self.items.len();
        let mut items: Vec<_> = self
            .items
            .iter()
            .filter(|(key, _)| !self.identity_blocked.contains(key))
            .map(|(key, node)| (*key, node.clone()))
            .collect();
        items.sort_unstable_by_key(|(key, _)| *key);
        self.node_types.clear();
        self.write_allowed.clear();
        let result = self.read_binding_attributes(&items, revision).await?;
        if !self.identity_is_current(revision) {
            return Err(BackendMsg::UaIdentityChanged {
                service: crate::bff::model::UaService::Read,
            });
        }
        let mut facts = Vec::with_capacity(items.len());
        for (index, (key, node)) in items.iter().enumerate() {
            let (_, fact, _) = self.observe_binding(*key, node, &result, index);
            facts.push(fact);
        }
        let known = facts.iter().filter(|fact| fact.data_type.is_some()).count();
        Ok((known, total, revision, facts))
    }
    /// The namespace table is required even if no registered node needs a
    /// custom decoder. Never rely on a table cached by a previous SDK revision.
    pub(in crate::bff::ua) async fn refresh_namespace_context(&mut self) -> Result<(), BackendMsg> {
        let expected_revision = *self.recovery.borrow();
        self.namespace_revision = None;
        self.decoder_issue = None;
        self.namespaces.clear();
        let namespace_id: NodeId = opcua::types::VariableId::Server_NamespaceArray.into();
        let request = [ReadValueId::from(namespace_id)];
        let result = timeout_drain(
            self.session
                .read(&request, TimestampsToReturn::Neither, 0.0),
            STRUCT_TYPES_TIMEOUT,
        )
        .await;
        let Ok(result) = result else {
            self.timed_out = true;
            return Err(BackendMsg::TimeoutStructTypes);
        };
        let values = result.map_err(|e| BackendMsg::raw(e.to_string()))?;
        let map = checked_namespace_map(&values).ok_or(BackendMsg::UaIdentityChanged {
            service: crate::bff::model::UaService::Read,
        })?;
        if *self.recovery.borrow() != expected_revision {
            return Err(BackendMsg::UaIdentityChanged {
                service: crate::bff::model::UaService::Read,
            });
        }
        self.namespaces = self.namespace_pool.snapshot(
            map.known_namespaces()
                .iter()
                .map(|(uri, &index)| (uri.as_str(), index)),
        );
        self.session.set_namespaces(map);
        self.namespace_revision = Some(expected_revision.0);
        // Existing structured subscriptions can push immediately after the
        // gate reopens. Rebuild their decoder before allowing those callbacks.
        if self.items.iter().any(|(key, node)| {
            self.bindings.get(key).is_some_and(|binding| {
                binding
                    .data_type
                    .as_deref()
                    .is_some_and(|id| !id.starts_with("i="))
                    && super::binding::same_target(binding, node, &self.namespaces)
            })
        }) {
            self.load_type_tree().await?;
        }
        Ok(())
    }

    pub(super) async fn load_type_tree(&mut self) -> Result<(), BackendMsg> {
        let expected_revision = *self.recovery.borrow();
        if self.namespace_revision != Some(expected_revision.0) {
            return Err(BackendMsg::UaIdentityChanged {
                service: crate::bff::model::UaService::Read,
            });
        }
        if self.types.is_some() || self.decoder_issue.is_some() {
            return Ok(());
        }
        let session = self.session.clone();
        let work = async move {
            let tree = DataTypeTreeBuilder::new(|id: &NodeId| id.namespace != 0)
                .build(&session)
                .await?;
            Ok::<_, opcua::types::Error>((session, tree))
        };
        let result = timeout_drain(work, STRUCT_TYPES_TIMEOUT).await;
        let Ok(result) = result else {
            // A late response is still a timeout; never reuse the session.
            self.timed_out = true;
            return Err(BackendMsg::TimeoutStructTypes);
        };
        let (session, tree) = match result {
            Ok(loaded) => loaded,
            Err(error) if *self.recovery.borrow() == expected_revision => {
                // Older servers can reject DataTypeDefinition. Keep namespace
                // proof and scalar siblings. Report the failure on custom rows.
                self.decoder_issue = Some(Box::new(BackendMsg::raw(error.to_string())));
                return Ok(());
            }
            Err(_) => {
                return Err(BackendMsg::UaIdentityChanged {
                    service: crate::bff::model::UaService::Read,
                });
            }
        };
        let tree = Arc::new(tree);
        let mut callback_types = self
            .callback_types
            .write()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if *self.recovery.borrow() != expected_revision {
            return Err(BackendMsg::raw(
                "UA type descriptions superseded during recovery",
            ));
        }
        session.add_type_loader(Arc::new(DynamicTypeLoader::new(tree.clone())));
        *callback_types = Some(tree.clone());
        self.types = Some(tree);
        Ok(())
    }

    /// V3: name of the loaded structure type a DataType attribute value
    /// points at, if any.
    pub(in crate::bff::ua) fn struct_type_name(&self, dv: &UaDataValue) -> Option<String> {
        let Some(opcua::types::Variant::NodeId(type_id)) = dv.value.as_ref() else {
            return None;
        };
        let info = self.types.as_ref()?.get_struct_type(type_id)?;
        bounded_struct_type_label(&info.name, type_id)
    }

    /// Closes the session on the wire: CloseSession + CloseSecureChannel, then
    /// waits for the event loop to finish on its own (it only returns once the
    /// channel is fully closed). Aborts it only as a last resort when the
    /// graceful close cannot complete in [`GRACEFUL_CLOSE_TIMEOUT`].
    pub(in crate::bff::ua) async fn close(&mut self) {
        // Untrust the server certificate once the channel is gone (below), but
        // keep it while the close handshake still runs.
        let trust = self.trust.take();
        let closed = tokio::time::timeout(GRACEFUL_CLOSE_TIMEOUT, self.session.disconnect()).await;
        let joined = tokio::time::timeout(GRACEFUL_CLOSE_TIMEOUT, &mut self.event_loop).await;
        if closed.is_err() || joined.is_err() {
            self.event_loop.abort();
        }
        drop(trust);
    }

    /// Reads values in sequential chunks of at most [`READ_MAX_ITEMS_PER_CALL`]
    /// `ReadValueId`s per service call and concatenates the results in request
    /// order. A single huge Read response can exceed the server's chunk budget
    /// (CODESYS `MaxChunkCount = 5` -> `0x80800000`), so each call must stay small.
    ///
    /// On timeout the session is marked poisoned because a response may still be in
    /// flight; the caller closes it gracefully instead of reusing it.
    pub(in crate::bff::ua) async fn read_values_chunked(
        &mut self,
        requests: &[ReadValueId],
        timestamps: TimestampsToReturn,
        max_age: f64,
    ) -> Result<Vec<UaDataValue>, BackendMsg> {
        self.read_values_chunked_scoped(requests, timestamps, max_age, None)
            .await
    }

    pub(in crate::bff::ua) async fn read_values_chunked_scoped(
        &mut self,
        requests: &[ReadValueId],
        timestamps: TimestampsToReturn,
        max_age: f64,
        revision: Option<u64>,
    ) -> Result<Vec<UaDataValue>, BackendMsg> {
        if requests.is_empty() {
            return Ok(Vec::new());
        }
        let stale = || BackendMsg::UaIdentityChanged {
            service: crate::bff::model::UaService::Read,
        };
        let scope = revision.or_else(|| self.identity_revision());
        if let Some(scope) = scope {
            if self.read_chunk.is_none_or(|(cached, _)| cached != scope) {
                if !self.identity_is_current(scope) {
                    return Err(stale());
                }
                // Standard ServerCapabilities.OperationLimits.MaxNodesPerRead.
                let limit_node = ReadValueId {
                    node_id: opcua::types::VariableId::Server_ServerCapabilities_OperationLimits_MaxNodesPerRead.into(),
                    attribute_id: super::AttributeId::Value as u32,
                    index_range: super::NumericRange::None,
                    data_encoding: super::QualifiedName::null(),
                };
                let result = timeout_drain(
                    self.session
                        .read(&[limit_node], TimestampsToReturn::Neither, 0.0),
                    IO_TIMEOUT,
                )
                .await;
                if result.is_err()
                    || result.as_ref().is_ok_and(|result| {
                        result
                            .as_ref()
                            .is_err_and(|error| error.status() == super::StatusCode::BadTimeout)
                    })
                {
                    self.timed_out = true;
                }
                if !self.identity_is_current(scope) {
                    return Err(stale());
                }
                let Ok(result) = result else {
                    return Err(BackendMsg::TimeoutRead);
                };
                if result
                    .as_ref()
                    .is_err_and(|error| error.status() == super::StatusCode::BadTimeout)
                {
                    return Err(BackendMsg::TimeoutRead);
                }
                let limit = advertised_read_chunk(result.as_deref().unwrap_or(&[]));
                self.read_chunk = Some((scope, limit));
            }
        }
        let mut chunk_size = self
            .read_chunk
            .filter(|(cached, _)| Some(*cached) == scope)
            .map_or(READ_MAX_ITEMS_PER_CALL.max(1), |(_, size)| size.max(1));
        let mut values = Vec::with_capacity(requests.len());
        let mut start = 0usize;
        while start < requests.len() {
            let size = chunk_size.min(requests.len() - start);
            let Some(chunk) = requests.get(start..start + size) else {
                break;
            };
            if scope.is_some_and(|revision| !self.identity_is_current(revision)) {
                return Err(stale());
            }
            let chunk_result =
                timeout_drain(self.session.read(chunk, timestamps, max_age), IO_TIMEOUT).await;
            if chunk_result.is_err()
                || chunk_result.as_ref().is_ok_and(|result| {
                    result
                        .as_ref()
                        .is_err_and(|error| error.status() == super::StatusCode::BadTimeout)
                })
            {
                self.timed_out = true;
            }
            if scope.is_some_and(|revision| !self.identity_is_current(revision)) {
                return Err(stale());
            }
            let Ok(chunk_result) = chunk_result else {
                return Err(BackendMsg::TimeoutRead);
            };
            match chunk_result {
                Ok(chunk_values) => {
                    let complete = append_read_chunk(&mut values, chunk_values, size)?;
                    // Do not shift later results onto missing keys.
                    if !complete {
                        break;
                    }
                    start += size;
                }
                Err(e) if super::is_too_many_operations(e.status()) && size > 1 => {
                    chunk_size = (size / 2).max(1);
                    if let Some(scope) = scope {
                        self.read_chunk = Some((scope, chunk_size));
                    }
                }
                Err(e) if e.status() == super::StatusCode::BadTimeout => {
                    return Err(BackendMsg::TimeoutRead);
                }
                Err(e) => {
                    return Err(BackendMsg::UaServiceError {
                        service: crate::bff::model::UaService::Read,
                        detail: e.to_string(),
                    });
                }
            }
        }
        Ok(values)
    }
}

#[cfg(test)]
mod struct_label_tests {
    use super::*;
    use opcua::types::{ByteString, Identifier};

    #[test]
    fn namespace_table_needs_one_good_unambiguous_result() {
        use opcua::types::{StatusCode, Variant};
        let array = |extra: &str| {
            UaDataValue::value_only(Variant::from(vec![
                String::from("http://opcfoundation.org/UA/"),
                String::from("urn:server"),
                extra.to_owned(),
            ]))
        };
        assert!(checked_namespace_map(&[]).is_none());
        assert!(checked_namespace_map(&[array("urn:server")]).is_none());
        assert!(checked_namespace_map(&[array("urn:a"), array("urn:b")]).is_none());
        assert!(checked_namespace_map(&[array("urn:a")]).is_some());
        let mut bad = array("urn:a");
        bad.status = Some(StatusCode::BadUserAccessDenied);
        assert!(checked_namespace_map(&[bad]).is_none());
    }

    #[test]
    fn read_chunk_excess_is_an_error_and_short_keeps_only_returned_prefix() {
        use opcua::types::Variant;
        let value = |n| UaDataValue::new_now(Variant::Int32(n));
        let mut values = vec![value(10)];
        assert!(matches!(
            append_read_chunk(&mut values, vec![value(20), value(30), value(40)], 2),
            Err(BackendMsg::UaServiceError {
                service: crate::bff::model::UaService::Read,
                ..
            })
        ));
        assert_eq!(values.len(), 1, "malformed chunk must not be appended");
        assert!(!append_read_chunk(&mut values, vec![value(20)], 2).unwrap());
        assert_eq!(values.len(), 2);
        assert_eq!(values[1].value, Some(Variant::Int32(20)));
        assert!(append_read_chunk(&mut values, vec![value(30), value(40)], 2).unwrap());
        assert_eq!(values.len(), 4);
    }

    #[test]
    fn read_limit_absent_zero_bad_and_positive_are_bounded() {
        use opcua::types::{StatusCode, Variant};
        let value = |n| UaDataValue::new_now(Variant::UInt32(n));
        let fallback = READ_MAX_ITEMS_PER_CALL.max(1);
        assert_eq!(advertised_read_chunk(&[]), fallback);
        assert_eq!(advertised_read_chunk(&[value(0)]), fallback);
        assert_eq!(advertised_read_chunk(&[value(2)]), 2.min(fallback));
        assert_eq!(advertised_read_chunk(&[value(u32::MAX)]), fallback);
        let mut bad = value(2);
        bad.status = Some(StatusCode::BadNodeIdUnknown);
        assert_eq!(advertised_read_chunk(&[bad]), fallback);
    }

    #[test]
    fn read_limit_requires_exactly_one_valid_result() {
        use opcua::types::Variant;
        let value = |n| UaDataValue::new_now(Variant::UInt32(n));
        let fallback = READ_MAX_ITEMS_PER_CALL.max(1);
        assert!(
            fallback > 1,
            "the regression needs a distinct advertised cap"
        );
        assert_eq!(advertised_read_chunk(&[value(1), value(2)]), fallback);
        assert_eq!(
            advertised_read_chunk(&[UaDataValue::new_now(Variant::Int32(1))]),
            fallback
        );
    }

    #[test]
    fn unnamed_structure_uses_bounded_canonical_identifier() {
        let numeric = NodeId::new(2, 1234u32);
        assert_eq!(
            bounded_struct_type_label("", &numeric).as_deref(),
            Some("ns=2;i=1234")
        );
        assert_eq!(
            bounded_struct_type_label("PumpType", &numeric).as_deref(),
            Some("PumpType")
        );
        assert!(bounded_struct_type_label(&"x".repeat(257), &numeric).is_none());
        assert!(bounded_struct_type_label(&" ".repeat(257), &numeric).is_none());
        assert_eq!(
            bounded_struct_type_label(&" ".repeat(256), &numeric).as_deref(),
            Some("ns=2;i=1234")
        );
        let long_string = NodeId::new(2, "x".repeat(257));
        assert!(bounded_struct_type_label("", &long_string).is_none());
        let expanded_string = NodeId::new(2, "x".repeat(252));
        assert!(bounded_struct_type_label("", &expanded_string).is_none());
        let opaque = NodeId {
            namespace: 2,
            identifier: Identifier::ByteString(ByteString::from(vec![7; 193])),
        };
        assert!(bounded_struct_type_label("", &opaque).is_none());
        let oversized_opaque = NodeId {
            namespace: 2,
            identifier: Identifier::ByteString(ByteString::from(vec![7; 257])),
        };
        assert!(bounded_struct_type_label("", &oversized_opaque).is_none());
    }
}
