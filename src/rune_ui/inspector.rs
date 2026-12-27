//! A view over the App's active session and the focused item's existing facts.
//! Rendering never dispatches a read or a request for properties.
mod properties;

pub(super) use properties::show_properties;

use super::{SessionState, State, ic, line};
use crate::app::Row;
use crate::app::RowQuality;
use crate::bff::da_variant::{server_state_name, vt_name};
use crate::bff::model::{ItemKey, Protocol, Quality, SessionId, UpdateMode, ValueOrigin};
use crate::i18n::{Lang, Tr, tr};
use chrono::{DateTime, Utc};
use rune::{El, ScrollSpec, col, row, text};
use rune_kit_core::{Button, ButtonVariant, ControlSize, IconButton, IconButtonVariant, Kit};
use std::time::{Duration, Instant};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Tab {
    Value,
    Properties,
    Session,
}

pub(super) struct Inspector {
    session: SessionId,
    tab: Tab,
    age_updated: Instant,
}

impl Inspector {
    fn open(s: &mut State, tab: Tab) {
        if let Some(session) = s.app.active_session {
            s.inspector = Some(Self {
                session,
                tab,
                age_updated: Instant::now(),
            });
        }
    }
}

pub(super) fn sync(s: &mut State) -> bool {
    let Some(panel) = &mut s.inspector else {
        return false;
    };
    if Some(panel.session) != s.app.active_session {
        s.inspector = None;
        return true;
    }
    if panel.tab == Tab::Value && panel.age_updated.elapsed() >= Duration::from_secs(1) {
        panel.age_updated = Instant::now();
        return true;
    }
    false
}

// Only the opening gesture may need to locate a row by key. Subsequent
// frames follow the cached visible index and verify its stable identity.
fn select_target(s: &mut State, key: ItemKey) -> bool {
    if !s.app.selected_rows.contains(&key) {
        return false;
    }
    if focused(s).is_some_and(|r| r.key == key) {
        return true;
    }
    let Some(index) = s.app.visible_row_positions().iter().position(|&i| {
        s.app
            .rows()
            .get(i)
            .is_some_and(|r| r.key == key && Some(r.session) == s.app.active_session)
    }) else {
        return false;
    };
    s.app.focus_row_only(index);
    true
}

fn focused(s: &State) -> Option<&Row> {
    let position = *s.app.visible_row_positions().get(s.app.table_focus?)?;
    let item = s.app.rows().get(position)?;
    (Some(item.key) == s.app.table_focus_key
        && Some(item.session) == s.app.active_session
        && s.app.selected_rows.contains(&item.key))
    .then_some(item)
}

pub(super) fn show_value(s: &mut State, key: ItemKey) {
    if select_target(s, key) {
        Inspector::open(s, Tab::Value);
    }
}

pub(super) fn show_session(s: &mut State) {
    Inspector::open(s, Tab::Session);
}

struct Facts<'a> {
    lang: Lang,
    kit: &'a Kit,
}

fn time(value: Option<DateTime<Utc>>) -> String {
    value
        .map(|t| t.format("%Y-%m-%d %H:%M:%S%.3f UTC").to_string())
        .unwrap_or_default()
}

impl Facts<'_> {
    fn label(&self, key: Tr) -> &'static str {
        tr(self.lang, key)
    }

    fn note(&self, value: &str) -> El {
        // Long server strings should never cause unbounded text layout.
        let content = match value.get(..value.floor_char_boundary(1024)) {
            Some(part) if part.len() < value.len() => text(format!("{part}…")),
            _ => text(value),
        };
        content
            .font(self.kit.ty.text_small)
            .color(self.kit.c.text_base)
            .wrap_anywhere()
            .selectable(true)
    }

    fn pair(&self, label: Tr, value: &str) -> El {
        let value = if value.is_empty() {
            self.label(Tr::NoData)
        } else {
            value
        };
        row()
            .w_full()
            .gap(8.)
            .child(
                text(self.label(label))
                    .font(self.kit.ty.small_medium)
                    .color(self.kit.c.text_muted)
                    .w(116.)
                    .wrap(),
            )
            .child(self.note(value).grow(1.).min_w(0.).shrink())
    }

    fn value(&self, s: &State, mut body: El) -> El {
        let Some(item) = focused(s) else {
            return body.child(self.note(self.label(Tr::InspectSelect)));
        };
        let da = s.active().is_some_and(|v| v.protocol() == Protocol::OpcDa);
        body = body
            .child(self.pair(Tr::InspectId, &item.item_id))
            .child(self.pair(Tr::ColValue, &item.value_text()))
            .child(self.pair(Tr::ColType, item.data_type.as_deref().unwrap_or_default()));
        if da {
            let vt = item
                .canonical_vt
                .map(|vt| format!("{} · 0x{:04X}", vt_name(vt), vt.0))
                .unwrap_or_default();
            let rights = item
                .da_access_rights
                .map(|bits| {
                    let mode = match bits & 3 {
                        1 => self.label(Tr::InspectRead).to_owned(),
                        2 => self.label(Tr::InspectWrite).to_owned(),
                        3 => format!(
                            "{} / {}",
                            self.label(Tr::InspectRead),
                            self.label(Tr::InspectWrite)
                        ),
                        _ => self.label(Tr::InspectNoAccess).to_owned(),
                    };
                    format!("{mode} · 0x{bits:08X}")
                })
                .unwrap_or_default();
            body = body
                .child(self.pair(Tr::InspectVt, &vt))
                .child(self.pair(Tr::InspectAccess, &rights));
        }
        body = body
            .child(line(self.kit))
            .child(self.pair(Tr::ColQuality, item.quality.text()));
        if let RowQuality::Server(q) = &item.quality {
            if da {
                let (status, limit, vendor) = q.da_parts();
                let limit_label = self.label(match limit {
                    1 => Tr::InspectLimitLow,
                    2 => Tr::InspectLimitHigh,
                    3 => Tr::InspectLimitConstant,
                    _ => Tr::InspectLimitNone,
                });
                body = body
                    .child(self.pair(Tr::InspectCode, &format!("0x{:04X}", q.code)))
                    .child(self.pair(
                        Tr::ColStatus,
                        &format!(
                            "0x{status:02X} · {}",
                            Quality::from_da(u16::from(status)).text
                        ),
                    ))
                    .child(self.pair(Tr::InspectLimit, &format!("{limit} · {limit_label}")))
                    .child(self.pair(Tr::InspectVendorByte, &format!("0x{vendor:02X}")));
            } else {
                body = body.child(self.pair(Tr::InspectCode, &format!("0x{:08X}", q.code)));
            }
        }
        let origin = self.label(match item.times.origin {
            ValueOrigin::Unknown => Tr::TimeOriginUnknown,
            ValueOrigin::Read => Tr::TimeOriginRead,
            ValueOrigin::Subscription => Tr::TimeOriginSubscription,
        });
        body = body
            .child(line(self.kit))
            .child(self.pair(Tr::TimeOrigin, origin));
        body = if da {
            body.child(self.pair(Tr::TimeDa, &time(item.times.da_timestamp)))
        } else {
            body.child(self.pair(Tr::TimeSource, &time(item.times.ua_source)))
                .child(self.pair(Tr::TimeServer, &time(item.times.ua_server)))
        };
        let age = item
            .times
            .received_at
            .map(|ts| Utc::now().signed_duration_since(ts))
            .filter(|age| *age >= chrono::Duration::zero())
            .map(|age| age.num_seconds().to_string())
            .unwrap_or_default();
        let outcome = item
            .last_read
            .as_ref()
            .map(|read| s.app.read_terminal_detail(item.session, &read.terminal).0)
            .unwrap_or_default();
        body.child(self.pair(Tr::TimeReceived, &time(item.times.received_at)))
            .child(self.pair(Tr::InspectEventAge, &age))
            .child(self.pair(Tr::InspectLastRead, &outcome))
            .child(self.pair(Tr::ColDescription, &item.description))
    }

    fn session(&self, s: &State, mut body: El) -> El {
        let Some(view) = s.active() else {
            return body;
        };
        let profile = view.endpoint().acquisition.as_ref();
        let interval = profile.map(|p| p.interval_ms).unwrap_or_else(|| {
            s.app
                .settings
                .view
                .options
                .update_interval_secs
                .max(1)
                .saturating_mul(1000)
        });
        let mode = match profile.map(|p| p.update_mode) {
            Some(UpdateMode::Poll) => Tr::AcquisitionPoll,
            Some(UpdateMode::Subscription) => Tr::AcquisitionSubscription,
            None => Tr::AcquisitionLegacy,
        };
        body = body
            .child(self.pair(Tr::Server, &view.display_name))
            .child(self.pair(
                Tr::StateLabel,
                self.label(match view.state {
                    SessionState::Connected => Tr::Connected,
                    SessionState::Connecting => Tr::Connecting,
                    SessionState::Disconnected => Tr::NoLink,
                }),
            ))
            .child(self.pair(Tr::AcquisitionMode, self.label(mode)))
            .child(self.pair(Tr::InspectScheduler, &interval.to_string()));
        if view.protocol() == Protocol::OpcDa {
            if let Some(snap) = s.app.da_snapshot(view.id) {
                let (major, minor, build) = snap.version;
                let state = i32::try_from(snap.state)
                    .ok()
                    .and_then(server_state_name)
                    .unwrap_or(self.label(Tr::TimeOriginUnknown));
                body = body
                    .child(self.pair(Tr::InspectRequest, &snap.requested_ms.to_string()))
                    .child(self.pair(Tr::InspectRevised, &snap.revised_ms.to_string()))
                    .child(self.pair(
                        Tr::SubscriptionLabel,
                        self.label(if snap.subscribed {
                            Tr::SubscriptionActive
                        } else {
                            Tr::SubscriptionInactive
                        }),
                    ))
                    .child(line(self.kit))
                    .child(self.pair(Tr::InspectServerState, &format!("{} · {state}", snap.state)))
                    .child(self.pair(Tr::InspectVendor, &snap.vendor))
                    .child(self.pair(Tr::InspectVersion, &format!("{major}.{minor}.{build}")))
                    .child(self.pair(Tr::InspectGroups, &snap.group_count.to_string()))
                    .child(self.pair(Tr::InspectStarted, &time(snap.started)))
                    .child(self.pair(Tr::InspectCaptured, &time(Some(snap.captured))));
            } else {
                body =
                    body.child(self.pair(Tr::InspectCaptured, self.label(Tr::UaNegotiatedUnknown)));
            }
            body = body
                .child(line(self.kit))
                .child(self.pair(Tr::InspectService, &s.app.da_route_status_line()))
                .child(self.pair(
                    Tr::InspectRoute,
                    self.label(if s.app.has_da_route(view.id) {
                        Tr::Yes
                    } else {
                        Tr::No
                    }),
                ))
                .child(line(self.kit))
                .child(self.pair(Tr::InspectDaSdk, self.label(Tr::InspectDaLegacy)))
                .child(self.note(self.label(Tr::InspectDaMissing)));
        }
        body
    }
}

pub(super) fn view(s: &State, kit: &Kit) -> Option<El> {
    let panel = s
        .inspector
        .as_ref()
        .filter(|p| Some(p.session) == s.app.active_session)?;
    let facts = Facts {
        lang: s.app.lang(),
        kit,
    };
    let mut bar = row().w_full().center_y().gap(4.).flex_wrap();
    for (tab, label) in [
        (Tab::Value, Tr::ColValue),
        (Tab::Properties, Tr::InspectPropsTab),
        (Tab::Session, Tr::InspectSession),
    ] {
        if tab == Tab::Properties && !s.active().is_some_and(|v| v.protocol() == Protocol::OpcDa) {
            continue;
        }
        let active = tab == panel.tab;
        bar = bar.child(
            Button::new(facts.label(label))
                .control_size(ControlSize::Small)
                .variant(if active {
                    ButtonVariant::Outline
                } else {
                    ButtonVariant::Ghost
                })
                .pressed(active)
                .on_press(move |s: &mut State| Inspector::open(s, tab))
                .build(kit)
                .key(format!("inspect-{tab:?}")),
        );
    }
    bar = bar.child(rune::el().grow(1.)).child(
        IconButton::new(&ic::CLOSE)
            .label(facts.label(Tr::Close))
            .variant(IconButtonVariant::Ghost)
            .control_size(ControlSize::Small)
            .on_press(|s: &mut State| s.inspector = None)
            .build(kit)
            .key("inspect-close"),
    );
    let body = col()
        .key(format!("inspect-body-{:?}", panel.tab))
        .grow(1.)
        .min_h(0.)
        .w_full()
        .gap(7.)
        .scroll(ScrollSpec {
            stick_bottom: false,
        });
    let body = match panel.tab {
        Tab::Value => facts.value(s, body),
        Tab::Properties => facts.properties(s, body),
        Tab::Session => facts.session(s, body),
    };
    Some(
        col()
            .key("watch-inspector")
            .w(346.)
            .h_full()
            .min_h(0.)
            .fill(kit.c.page)
            .padding(10.)
            .gap(10.)
            .child(bar)
            .child(line(kit))
            .child(body),
    )
}

#[cfg(all(test, feature = "test-support"))]
mod tests {
    use super::*;
    use crate::app::App;
    use crate::bff::model::{EndpointSpec, Value, VarType};
    use crate::rune_ui::{WINDOW, view};
    use rune::{Env, Runtime};

    #[test]
    fn inspector_reads_only_the_selected_projection_without_dispatching_requests() {
        let session = SessionId::FIRST;
        let mut app = App::new_test();
        app.seed_session(session, EndpointSpec::da("", "Inspector.Test"));
        let first = app.seed_row(session, "Plant.A", "A", Value::Empty);
        let second = app.seed_row(session, "Plant.B", "B", Value::I64(93));
        let item = &mut app.rows_mut_for_test()[0];
        item.quality = RowQuality::Server(Quality::from_da(0xab23));
        item.canonical_vt = Some(VarType::R8);
        item.da_access_rights = Some(0x80000001);
        app.record_dispatches_for_test();
        let mut rt = Runtime::new(State::new(app), view, WINDOW, Env::new(false, 1.));
        rt.frame(0.);
        rt.frame(0.);
        rt.click(&first.to_string());
        show_value(&mut rt.state, first);
        rt.invalidate();
        rt.frame(0.);
        let fields = rt.elements();
        for expected in ["0xAB23", "0xAB", "0x80000001", "WAITING_FOR_INITIAL_DATA"] {
            assert!(
                fields
                    .iter()
                    .any(|e| e.text.as_deref().is_some_and(|v| v.contains(expected))),
                "{expected}"
            );
        }
        rt.click(&second.to_string());
        assert_eq!(focused(&rt.state).map(|item| item.key), Some(second));
        rt.click("inspect-Properties");
        assert!(rt.find("inspect-load").is_some());
        rt.click("inspect-Session");
        assert_eq!(rt.state.inspector.as_ref().unwrap().tab, Tab::Session);
        rt.click("inspect-close");
        assert!(rt.state.inspector.is_none());
        assert!(rt.state.app.dispatched_for_test().is_empty());
    }
}
