//! One connection point per DA group. The COM sink owns no group, apartment
//! or event sender. A late call after Unadvise cannot resurrect the session.
use super::model::{
    BackendMsg, DataValue, Event, EventKind, ItemKey, MAX_ITEM_KEYS_PER_CONNECTION, Origin, Owner,
    RequestId, SessionId, Value,
};
use chrono::{DateTime, Utc};
use std::collections::HashMap;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

// Limit retained payloads to the size of one full connection snapshot.
// Applies separately to callback text and to notifications racing AddItems.
const BUFFER_BYTES: usize = MAX_ITEM_KEYS_PER_CONNECTION.saturating_mul(size_of::<DataValue>());

// SetActiveState reuses the handle. Suppress stale callbacks briefly, but
// never freeze an item indefinitely if the server clock moves backwards.
const RESUME_GRACE: Duration = Duration::from_secs(5);

#[derive(Clone, Copy)]
enum Activity {
    Active,
    Paused,
    Resumed(Instant),
}

struct Registration {
    key: ItemKey,
    activity: Activity,
    latest: Option<DateTime<Utc>>,
    // Some until AddItems succeeded and its reply was sent. The server may
    // invoke the sink synchronously within AddItems, including multiple times.
    pending: Option<Vec<DataValue>>,
}

struct Route {
    session: SessionId,
    epoch: RequestId,
    group: u32,
    events: Sender<Event>,
    registrations: HashMap<u32, Registration>,
    buffered: usize,
    closed: bool,
}

fn sample_bytes(value: &DataValue) -> usize {
    size_of::<DataValue>().saturating_add(match &value.value {
        Value::Str(text) | Value::Other(text) => text.capacity(),
        _ => 0,
    })
}

impl Route {
    fn new(session: SessionId, epoch: RequestId, group: u32, events: Sender<Event>) -> Self {
        Self {
            session,
            epoch,
            group,
            events,
            registrations: HashMap::new(),
            buffered: 0,
            closed: false,
        }
    }

    fn send(&self, kind: EventKind) {
        // Receiver shutdown is terminal. Do not retry after the consumer exits.
        let _ = self.events.send(Event {
            owner: Owner::Session(self.session),
            origin: Origin::Session(self.epoch),
            kind,
        });
    }

    fn report(&self, cause: BackendMsg) {
        self.send(EventKind::Log {
            message: BackendMsg::SubscriptionProblem {
                cause: Box::new(cause),
            },
        });
    }

    fn register(&mut self, handle: u32, key: ItemKey) {
        // The group owner issues a fresh client handle for every attempt.
        self.registrations.entry(handle).or_insert(Registration {
            key,
            activity: Activity::Active,
            latest: None,
            pending: Some(Vec::new()),
        });
    }

    fn activate(&mut self, handle: u32) {
        let Some(slot) = self.registrations.get_mut(&handle) else {
            return;
        };
        let Some(pending) = slot.pending.take() else {
            return;
        };
        let key = slot.key;
        for value in pending {
            self.buffered = self.buffered.saturating_sub(sample_bytes(&value));
            self.send(EventKind::Values {
                values: vec![(key, value)],
            });
        }
    }

    fn pause(&mut self, handle: u32) {
        if let Some(slot) = self.registrations.get_mut(&handle) {
            slot.activity = Activity::Paused;
        }
    }

    fn resume(&mut self, handle: u32, now: Instant) {
        if let Some(slot) = self.registrations.get_mut(&handle) {
            slot.activity = Activity::Resumed(now);
        }
    }

    fn observe_read(&mut self, handle: u32, timestamp: DateTime<Utc>) {
        if let Some(slot) = self.registrations.get_mut(&handle) {
            slot.latest = slot.latest.max(Some(timestamp));
        }
    }

    fn retire(&mut self, handle: u32) {
        if let Some(pending) = self
            .registrations
            .remove(&handle)
            .and_then(|slot| slot.pending)
        {
            for value in pending {
                self.buffered = self.buffered.saturating_sub(sample_bytes(&value));
            }
        }
    }

    fn close(&mut self) {
        self.closed = true;
        self.registrations.clear();
        self.buffered = 0;
    }

    fn accepts(&self, group: u32) -> bool {
        !self.closed && self.group == group
    }

    // Decode lazily, after validating identity. Never inspect a value from a
    // retired registration. Keep the route lock through send so retirement and
    // activation are ordered with respect to callbacks from every RPC thread.
    fn deliver(&mut self, handles: &[u32], decode: impl FnMut(usize) -> DataValue) {
        self.deliver_at(Instant::now(), handles, decode);
    }

    fn deliver_at(
        &mut self,
        now: Instant,
        handles: &[u32],
        mut decode: impl FnMut(usize) -> DataValue,
    ) {
        let mut values = Vec::new();
        let mut overflow = false;
        for (index, handle) in handles.iter().enumerate() {
            let Some(slot) = self.registrations.get_mut(handle) else {
                continue;
            };
            if matches!(slot.activity, Activity::Paused) {
                continue;
            }
            let value = decode(index);
            // SetActiveState keeps the client handle. Compare clocks from
            // this DA server only, never local time. A missing timestamp
            // gives no evidence that a post-resume callback is stale.
            if let Some(time) = value.times.da_timestamp {
                if let Activity::Resumed(since) = slot.activity {
                    if now.saturating_duration_since(since) >= RESUME_GRACE {
                        slot.activity = Activity::Active;
                        slot.latest = None;
                    } else if slot.latest.is_some_and(|last| time < last) {
                        continue;
                    }
                }
                slot.latest = slot.latest.max(Some(time));
            }
            if let Some(pending) = &mut slot.pending {
                let next = self.buffered.saturating_add(sample_bytes(&value));
                if next > BUFFER_BYTES || pending.try_reserve(1).is_err() {
                    overflow = true;
                    continue;
                }
                self.buffered = next;
                pending.push(value);
            } else {
                values.push((slot.key, value));
            }
        }
        if overflow {
            self.report(BackendMsg::raw(
                "IOPCDataCallback::OnDataChange / AddItems: E_OUTOFMEMORY",
            ));
        }
        if !values.is_empty() {
            self.send(EventKind::Values { values });
        }
    }
}

#[cfg(windows)]
pub(super) use com::Subscription;

#[cfg(windows)]
mod com {
    use super::super::model::{ValueOrigin, ValueTimes};
    use super::super::{da, da_convert, filetime};
    use super::*;
    use opc_classic_types::{ErrorCode, Value as Native};
    use opc_da_abi::{IOPCDataCallback, IOPCDataCallback_Impl};
    use opc_da_bindings::client::DaGroup;
    use std::sync::{Arc, Mutex, MutexGuard, PoisonError, Weak};
    use windows::Win32::Foundation::{E_INVALIDARG, E_NOTIMPL, E_UNEXPECTED, FILETIME, S_OK};
    use windows::Win32::System::Com::{IConnectionPoint, IConnectionPointContainer};
    use windows::Win32::System::Variant::*;
    use windows::core::{HRESULT, Interface, Result as ComResult, implement};

    pub(crate) struct Subscription {
        point: IConnectionPoint,
        cookie: u32,
        route: Arc<Mutex<Route>>,
    }

    impl Subscription {
        pub(crate) fn attach(
            group: &DaGroup<'_>,
            session: SessionId,
            epoch: RequestId,
            group_handle: u32,
            events: Sender<Event>,
        ) -> Result<Self, BackendMsg> {
            let route = Arc::new(Mutex::new(Route::new(session, epoch, group_handle, events)));
            let failed = |error: windows::core::Error| BackendMsg::SubscriptionNotCreated {
                cause: Box::new(BackendMsg::raw(format!("IOPCDataCallback: {error}"))),
            };
            let container: IConnectionPointContainer =
                da::unknown(group.object()).cast().map_err(failed)?;
            // SAFETY: the IID belongs to Ronbb's generated callback interface.
            let point =
                unsafe { container.FindConnectionPoint(&IOPCDataCallback::IID) }.map_err(failed)?;
            let sink: IOPCDataCallback = Sink {
                route: Arc::downgrade(&route),
            }
            .into();
            // SAFETY: Advise takes its own reference to the live COM sink.
            let cookie = unsafe { point.Advise(&sink) }.map_err(failed)?;
            Ok(Self {
                point,
                cookie,
                route,
            })
        }

        fn lock(&self) -> MutexGuard<'_, Route> {
            self.route.lock().unwrap_or_else(PoisonError::into_inner)
        }

        pub(crate) fn register(&self, packet: impl Iterator<Item = (u32, ItemKey)>) {
            let mut route = self.lock();
            for (client, key) in packet {
                route.register(client, key);
            }
        }

        pub(crate) fn activate(&self, packet: &[u32]) {
            let mut route = self.lock();
            for &client in packet {
                route.activate(client);
            }
        }

        pub(crate) fn pause(&self, handle: u32) {
            self.lock().pause(handle);
        }

        pub(crate) fn resume(&self, packet: &[u32]) {
            let mut route = self.lock();
            let now = Instant::now();
            for &handle in packet {
                route.resume(handle, now);
            }
        }

        pub(crate) fn observe_reads(&self, reads: impl Iterator<Item = (u32, DateTime<Utc>)>) {
            let mut route = self.lock();
            for (handle, timestamp) in reads {
                route.observe_read(handle, timestamp);
            }
        }

        pub(crate) fn retire(&self, client_handle: u32) {
            self.lock().retire(client_handle);
        }
    }

    impl Drop for Subscription {
        fn drop(&mut self) {
            // Invalidate before invoking COM. Unadvise can itself be reentrant.
            self.lock().close();
            // SAFETY: the cookie was returned by this point's successful Advise.
            if let Err(error) = unsafe { self.point.Unadvise(self.cookie) } {
                self.lock().report(BackendMsg::raw(format!(
                    "IConnectionPoint::Unadvise: {error}"
                )));
            }
        }
    }

    #[implement(IOPCDataCallback)]
    struct Sink {
        route: Weak<Mutex<Route>>,
    }

    fn valid<T>(pointer: *const T) -> bool {
        !pointer.is_null() && pointer.is_aligned()
    }

    #[allow(non_snake_case)]
    impl IOPCDataCallback_Impl for Sink_Impl {
        fn OnDataChange(
            &self,
            transaction: u32,
            group: u32,
            master_quality: HRESULT,
            master_error: HRESULT,
            count: u32,
            handles: *const u32,
            values: *const VARIANT,
            qualities: *const u16,
            timestamps: *const FILETIME,
            errors: *const HRESULT,
        ) -> ComResult<()> {
            let Some(route) = self.route.upgrade() else {
                return Ok(());
            };
            let mut route = route.lock().unwrap_or_else(PoisonError::into_inner);
            if !route.accepts(group) {
                return Ok(());
            }
            let notify = || {
                if transaction != 0 {
                    route.report(BackendMsg::raw(format!(
                        "IOPCDataCallback::OnDataChange dwTransID={transaction}"
                    )));
                    return Err(E_NOTIMPL.into());
                }
                if master_error != S_OK || master_quality != S_OK {
                    route.report(BackendMsg::raw(format!(
                        "IOPCDataCallback::OnDataChange hrMasterQuality={:#010X} hrMasterError={:#010X}",
                        master_quality.0, master_error.0
                    )));
                }
                // DA 3.0 keep-alive. Its pointers may all be null.
                if count == 0 {
                    return Ok(());
                }
                let count = count as usize;
                if count > MAX_ITEM_KEYS_PER_CONNECTION
                    || !valid(handles)
                    || !valid(values)
                    || !valid(qualities)
                    || !valid(timestamps)
                    || !valid(errors)
                {
                    route.report(BackendMsg::DaReadPayloadInvalid);
                    return Err(E_INVALIDARG.into());
                }
                // SAFETY: the DA stub lends count handles until OnDataChange returns.
                // All array bases and the maximum extent were checked above.
                let handles = unsafe { std::slice::from_raw_parts(handles, count) };
                let mut text_left = BUFFER_BYTES;
                route.deliver(handles, |index| {
                    // SAFETY: index comes from the same count-bounded handle slice.
                    let item = unsafe { *errors.add(index) };
                    if master_error.is_err() || item.is_err() {
                        return failure(master_error, item, None);
                    }
                    // SAFETY: successful per-item HRESULT makes all three parallel
                    // outputs valid. They are borrowed only during this callback.
                    let (variant, quality, time) = unsafe {
                        (
                            &*values.add(index),
                            *qualities.add(index),
                            *timestamps.add(index),
                        )
                    };
                    let ticks =
                        (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime);
                    match scalar(variant, &mut text_left) {
                        Ok(value) => {
                            let mut sample = da_convert::sample(
                                value,
                                quality,
                                ticks,
                                ValueOrigin::Subscription,
                            );
                            // The shared converter cannot know the status returned by this callback.
                            if let Some(BackendMsg::DaReadFailure {
                                service,
                                item: result,
                                ..
                            }) = &mut sample.reason
                            {
                                *service = Some(master_error.0);
                                *result = Some(item.0);
                            }
                            sample
                        }
                        Err((vt, error)) => {
                            failure(master_error, item, Some((quality, ticks, vt, error)))
                        }
                    }
                });
                Ok(())
            };
            // No Rust panic may unwind through the generated extern system vtable.
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(notify)).unwrap_or_else(|_| {
                route.report(BackendMsg::raw(
                    "IOPCDataCallback::OnDataChange: E_UNEXPECTED",
                ));
                Err(E_UNEXPECTED.into())
            })
        }

        // All explicit operations currently go through DaGroup's synchronous
        // API. Reject unsolicited completions rather than forging reply IDs.
        fn OnReadComplete(
            &self,
            _: u32,
            _: u32,
            _: HRESULT,
            _: HRESULT,
            _: u32,
            _: *const u32,
            _: *const VARIANT,
            _: *const u16,
            _: *const FILETIME,
            _: *const HRESULT,
        ) -> ComResult<()> {
            Err(E_NOTIMPL.into())
        }

        fn OnWriteComplete(
            &self,
            _: u32,
            _: u32,
            _: HRESULT,
            _: u32,
            _: *const u32,
            _: *const HRESULT,
        ) -> ComResult<()> {
            Err(E_NOTIMPL.into())
        }

        fn OnCancelComplete(&self, _: u32, _: u32) -> ComResult<()> {
            Err(E_NOTIMPL.into())
        }
    }

    fn failure(
        service: HRESULT,
        item: HRESULT,
        facts: Option<(u16, u64, u16, ErrorCode)>,
    ) -> DataValue {
        let mut value = DataValue::bad(BackendMsg::DaReadFailure {
            adapter: facts.map(|f| f.3.raw()),
            service: Some(service.0),
            item: Some(item.0),
            quality: facts.map(|f| f.0),
            filetime: facts.map(|f| f.1),
            vartype: facts.map(|f| f.2),
            cause: None,
        });
        value.timestamp = facts.and_then(|f| filetime::ticks_to_utc(f.1));
        value.times = ValueTimes::da(
            value.timestamp,
            chrono::Utc::now(),
            ValueOrigin::Subscription,
        );
        value
    }

    // Ronbb's scalar decoder is crate-private. Borrow the callback's VARIANT
    // without cloning, clearing or retaining its COM-owned storage. Reject all
    // arrays, BYREF and unknown tags before touching a pointer member.
    fn scalar(value: &VARIANT, text_left: &mut usize) -> Result<Native, (u16, ErrorCode)> {
        // SAFETY: vt is the common discriminator. Each selected union member
        // matches its exact Automation tag, and a BSTR is copied while borrowed.
        unsafe {
            let inner = &value.Anonymous.Anonymous;
            let data = &inner.Anonymous;
            let vt = inner.vt.0;
            Ok(match inner.vt {
                VT_EMPTY => Native::Empty,
                VT_NULL => Native::Null,
                VT_BOOL => Native::Bool(data.boolVal.0 != 0),
                VT_I1 => Native::I8(data.cVal),
                VT_UI1 => Native::U8(data.bVal),
                VT_I2 => Native::I16(data.iVal),
                VT_UI2 => Native::U16(data.uiVal),
                VT_I4 | VT_INT => Native::I32(data.lVal),
                VT_UI4 | VT_UINT => Native::U32(data.ulVal),
                VT_I8 => Native::I64(data.llVal),
                VT_UI8 => Native::U64(data.ullVal),
                VT_R4 => Native::F32(data.fltVal),
                VT_R8 => Native::F64(data.dblVal),
                VT_CY => Native::Currency(data.cyVal.int64),
                VT_DATE => Native::Date(data.date),
                VT_ERROR => Native::Error(ErrorCode::from_raw(data.scode)),
                VT_BSTR => {
                    let text = &data.bstrVal;
                    // At most three UTF-8 bytes per UTF-16 code unit.
                    *text_left = text_left
                        .checked_sub(text.len().saturating_mul(3))
                        .ok_or((vt, ErrorCode::OUT_OF_MEMORY))?;
                    Native::String(
                        String::from_utf16(text).map_err(|_| (vt, ErrorCode::INVALID_ARGUMENT))?,
                    )
                }
                _ => return Err((vt, ErrorCode::TYPE_MISMATCH)),
            })
        }
    }
    #[cfg(test)]
    mod tests {
        use super::*;
        use std::sync::mpsc;
        use windows::Win32::Foundation::{E_FAIL, S_FALSE};

        #[test]
        fn generated_callback_preserves_partial_success_quality_time_and_failed_item() {
            let (tx, rx) = mpsc::channel();
            let mut route = Route::new(SessionId::FIRST, RequestId::FIRST, 15, tx);
            route.register(27, ItemKey::FIRST);
            route.register(49, ItemKey::new(2).unwrap());
            route.activate(27);
            route.activate(49);
            let route = Arc::new(Mutex::new(route));
            let sink: IOPCDataCallback = Sink {
                route: Arc::downgrade(&route),
            }
            .into();
            let time = FILETIME {
                dwLowDateTime: 42,
                dwHighDateTime: 17,
            };
            // SAFETY: local COM sink, all arrays have two elements and live
            // until the call completes. No external server or runtime needed.
            unsafe {
                sink.OnDataChange(
                    0,
                    15,
                    S_OK,
                    S_FALSE,
                    2,
                    [27, 49].as_ptr(),
                    [VARIANT::from(42_i32), VARIANT::from(101_i32)].as_ptr(),
                    [0xA5C3, 0xC0].as_ptr(),
                    [time, time].as_ptr(),
                    [S_OK, E_FAIL].as_ptr(),
                )
            }
            .unwrap();
            assert!(matches!(rx.try_recv().unwrap().kind, EventKind::Log { .. }));
            let EventKind::Values { values } = rx.try_recv().unwrap().kind else {
                panic!()
            };
            assert_eq!(values.len(), 2);
            let (key, good) = &values[0];
            assert_eq!(*key, ItemKey::FIRST);
            assert_eq!(good.value, Value::I64(42));
            assert_eq!(good.quality.code, 0xA5C3);
            assert_eq!(good.times.origin, ValueOrigin::Subscription);
            assert_eq!(
                good.times.da_timestamp,
                filetime::ticks_to_utc((17 << 32) | 42)
            );
            let (key, bad) = &values[1];
            assert_eq!(key.get(), 2);
            assert_eq!(bad.value, Value::Empty);
            assert_eq!(bad.times.origin, ValueOrigin::Subscription);
            assert!(matches!(bad.reason, Some(BackendMsg::DaReadFailure {
                service: Some(service), item: Some(item), quality: None, filetime: None, ..
            }) if service == S_FALSE.0 && item == E_FAIL.0));
            drop(route);
            assert!(matches!(
                rx.try_recv(),
                Err(mpsc::TryRecvError::Disconnected)
            ));
        }

        #[test]
        fn keepalive_accepts_null_arrays_and_missing_data_is_reported() {
            let (tx, rx) = mpsc::channel();
            let route = Arc::new(Mutex::new(Route::new(
                SessionId::FIRST,
                RequestId::FIRST,
                15,
                tx,
            )));
            let sink: IOPCDataCallback = Sink {
                route: Arc::downgrade(&route),
            }
            .into();
            let emit = |count| {
                use std::ptr::null;
                // SAFETY: this is our own local sink, which must check all
                // array pointers before reading any element.
                unsafe {
                    sink.OnDataChange(
                        0,
                        15,
                        S_OK,
                        S_OK,
                        count,
                        null(),
                        null(),
                        null(),
                        null(),
                        null(),
                    )
                }
            };
            emit(0).unwrap();
            assert!(rx.try_recv().is_err());
            assert_eq!(emit(1).unwrap_err().code(), E_INVALIDARG);
            assert!(matches!(rx.try_recv().unwrap().kind, EventKind::Log { .. }));
            route.lock().unwrap().close();
            emit(1).unwrap();
            assert!(rx.try_recv().is_err());
        }

        #[test]
        fn bstr_is_borrowed_and_respects_the_shared_text_budget() {
            let text = VARIANT::from("a\0б");
            let mut remaining = 9;
            assert_eq!(
                scalar(&text, &mut remaining).unwrap(),
                Native::String("a\0б".into())
            );
            assert_eq!(remaining, 0);
            assert_eq!(
                scalar(&text, &mut remaining),
                Err((VT_BSTR.0, ErrorCode::OUT_OF_MEMORY))
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{self, Receiver};

    fn route() -> (Route, Receiver<Event>) {
        let (tx, rx) = mpsc::channel();
        (
            Route::new(SessionId::FIRST, RequestId::new(73).unwrap(), 9, tx),
            rx,
        )
    }

    fn sample(n: i64) -> DataValue {
        DataValue {
            value: Value::I64(n),
            ..DataValue::bad(BackendMsg::ItemNoResult)
        }
    }

    fn observe(rx: &Receiver<Event>) -> Vec<(ItemKey, Value)> {
        let event = rx.try_recv().unwrap();
        assert_eq!(event.owner, Owner::Session(SessionId::FIRST));
        assert_eq!(event.origin, Origin::Session(RequestId::new(73).unwrap()));
        let EventKind::Values { values } = event.kind else {
            panic!("expected sample")
        };
        values
            .into_iter()
            .map(|(key, value)| (key, value.value))
            .collect()
    }

    #[test]
    fn reentrant_updates_wait_for_success_and_preserve_per_item_order() {
        let (mut route, rx) = route();
        route.register(31, ItemKey::FIRST);
        route.deliver(&[31, 31], |index| sample(index as i64));
        assert!(rx.try_recv().is_err());
        assert!(route.buffered > 0);
        route.activate(31);
        route.activate(31);
        assert_eq!(route.buffered, 0);
        assert_eq!(observe(&rx), [(ItemKey::FIRST, Value::I64(0))]);
        assert_eq!(observe(&rx), [(ItemKey::FIRST, Value::I64(1))]);
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn mixed_early_callback_releases_only_confirmed_registrations() {
        let (mut route, rx) = route();
        for n in 1..=4 {
            route.register(n, ItemKey::new(n + 50).unwrap());
        }
        route.deliver(&[3, 2, 1, 4], |index| sample(index as i64));
        route.retire(2); // item rejected
        route.retire(4); // call outcome unknown
        assert!(rx.try_recv().is_err());
        route.activate(1);
        route.activate(3);
        assert_eq!(observe(&rx), [(ItemKey::new(51).unwrap(), Value::I64(2))]);
        assert_eq!(observe(&rx), [(ItemKey::new(53).unwrap(), Value::I64(0))]);
        assert_eq!(route.buffered, 0);
        route.deliver(&[2, 4], |_| panic!("retired handles must not be decoded"));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn failed_add_and_late_callbacks_never_reach_reused_item_key() {
        let (mut route, rx) = route();
        route.register(31, ItemKey::FIRST);
        route.deliver(&[31], |_| sample(100));
        route.retire(31);
        route.activate(31);
        assert_eq!(route.buffered, 0);
        route.register(32, ItemKey::FIRST);
        route.activate(32);
        route.deliver(&[31, 32, 31], |index| {
            assert_eq!(index, 1, "stale payload must never be dereferenced");
            sample(200)
        });
        assert_eq!(observe(&rx), [(ItemKey::FIRST, Value::I64(200))]);
        assert!(rx.try_recv().is_err());
        assert!(route.accepts(9));
        assert!(!route.accepts(13));
        route.close();
        assert!(!route.accepts(9));
        route.deliver(&[32], |_| panic!("already closed"));
    }

    #[test]
    fn paused_callbacks_are_not_decoded_and_resume_filters_older_server_times() {
        let (mut route, rx) = route();
        route.register(1, ItemKey::FIRST);
        route.activate(1);
        route.pause(1);
        route.deliver(&[1], |_| panic!("paused"));
        let time = |n| DateTime::<Utc>::from_timestamp(n, 0).unwrap();
        route.observe_read(1, time(10));
        route.deliver(&[1], |_| panic!("explicit read did not resume"));
        let now = Instant::now();
        route.resume(1, now);
        route.deliver_at(now, &[1, 1, 1], |index| {
            let mut v = sample(index as i64);
            v.times.da_timestamp = Some(time([9, 12, 11][index]));
            v
        });
        assert_eq!(observe(&rx), [(ItemKey::FIRST, Value::I64(1))]);
        route.pause(1);
        route.retire(1);
        route.resume(1, now);
        route.deliver(&[1], |_| panic!("retired while paused"));
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn a_clock_rollback_after_resume_cannot_freeze_the_subscription() {
        let (mut route, rx) = route();
        route.register(1, ItemKey::FIRST);
        route.activate(1);
        let now = Instant::now();
        let stamped = |n| {
            let mut value = sample(n);
            value.times.da_timestamp = DateTime::<Utc>::from_timestamp(n, 0);
            value
        };
        route.deliver_at(now, &[1], |_| stamped(100));
        assert_eq!(observe(&rx), [(ItemKey::FIRST, Value::I64(100))]);
        route.pause(1);
        route.resume(1, now);
        route.deliver_at(now + RESUME_GRACE / 2, &[1], |_| stamped(99));
        assert!(rx.try_recv().is_err());

        let later = now + RESUME_GRACE;
        route.deliver_at(later, &[1], |_| stamped(10));
        assert_eq!(observe(&rx), [(ItemKey::FIRST, Value::I64(10))]);
        // A later resume compares against the new clock, not the old peak.
        route.pause(1);
        route.resume(1, later);
        route.deliver_at(later, &[1, 1], |i| stamped([9, 11][i]));
        assert_eq!(observe(&rx), [(ItemKey::FIRST, Value::I64(11))]);
        assert!(rx.try_recv().is_err());
    }

    #[test]
    fn full_pending_buffer_is_reported_without_starving_active_items() {
        let (mut route, rx) = route();
        route.register(7, ItemKey::FIRST);
        let other = ItemKey::new(25).unwrap();
        route.register(8, other);
        route.activate(8);
        route.buffered = BUFFER_BYTES;
        route.deliver(&[7, 8], |_| sample(55));
        assert!(matches!(
            rx.try_recv().unwrap().kind,
            EventKind::Log {
                message: BackendMsg::SubscriptionProblem { .. }
            }
        ));
        assert_eq!(observe(&rx), [(other, Value::I64(55))]);
        route.activate(7);
        assert!(rx.try_recv().is_err());
    }
}
