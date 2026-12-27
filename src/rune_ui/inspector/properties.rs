use super::*;
use crate::bff::model::DaProperty;
use crate::i18n::backend_text;
use rune_kit_core::CopyButton;

// Standard DA property IDs. Keep this explicit projection in engineering
// order, independent of the order, labels or omissions in the server reply.
const FIELDS: [(u32, Tr); 13] = [
    (100, Tr::InspectUnits),
    (101, Tr::ColDescription),
    (103, Tr::InspectLowEu),
    (102, Tr::InspectHighEu),
    (105, Tr::InspectLowIr),
    (104, Tr::InspectHighIr),
    (106, Tr::InspectClosed),
    (107, Tr::InspectOpen),
    (6, Tr::InspectScan),
    (307, Tr::InspectHiHi),
    (308, Tr::InspectHi),
    (309, Tr::InspectLo),
    (310, Tr::InspectLoLo),
];

fn live(s: &State, key: ItemKey) -> bool {
    focused(s).is_some_and(|item| {
        item.key == key && item.da_access_rights.is_some() && item.registration_guard().is_none()
    }) && s
        .active()
        .is_some_and(|v| v.protocol() == Protocol::OpcDa && v.state == SessionState::Connected)
}

// Opening via the context action or pressing Load is explicit. Switching tabs
// or moving the cursor in Watch alone only changes which cache entry is shown.
pub(in crate::rune_ui) fn show_properties(s: &mut State, key: ItemKey) {
    if !select_target(s, key) || !s.active().is_some_and(|v| v.protocol() == Protocol::OpcDa) {
        return;
    }
    Inspector::open(s, Tab::Properties);
    if live(s, key) && !matches!(s.app.da_properties(key), Some(Ok(_))) {
        s.app.request_da_properties(key);
    }
}

fn linked(s: &State, key: ItemKey, id: u32) -> Option<&str> {
    if !live(s, key) {
        return None;
    }
    s.app
        .da_properties(key)?
        .ok()?
        .iter()
        .find(|property| property.id == id)?
        .related
        .as_deref()
        .ok()
        .filter(|item| !item.trim().is_empty())
}

impl Facts<'_> {
    pub(super) fn properties(&self, s: &State, mut body: El) -> El {
        let Some(item) = focused(s) else {
            return body.child(self.note(self.label(Tr::InspectSelect)));
        };
        let key = item.key;
        body = body
            .child(self.pair(Tr::InspectId, &item.item_id))
            .child(self.note(self.label(Tr::InspectProperties)));
        let reply = s.app.da_properties(key);
        if !matches!(reply, Some(Ok(_))) {
            body = body.child(
                Button::new(self.label(Tr::InspectLoad))
                    .disabled(!live(s, key))
                    .on_press(move |s: &mut State| {
                        if live(s, key) {
                            show_properties(s, key);
                        }
                    })
                    .build(self.kit)
                    .key("inspect-load"),
            );
        }
        match reply {
            Some(Ok(values)) => self.fields(body, item.session, key, values),
            Some(Err(message)) => body.child(self.note(message)),
            None => body,
        }
    }

    fn fields(&self, mut body: El, session: SessionId, key: ItemKey, values: &[DaProperty]) -> El {
        for (id, label) in FIELDS {
            if id == 307 {
                body = body.child(line(self.kit)).child(
                    self.note(self.label(Tr::InspectServerLimits))
                        .color(self.kit.c.text_muted),
                );
            }
            let Some(property) = values.iter().find(|p| p.id == id) else {
                body = body.child(self.pair(label, self.label(Tr::InspectMissing)));
                continue;
            };
            let field = match &property.value {
                Ok(value) => self.pair(label, value),
                Err(message) => self.pair(label, &backend_text(self.lang, message)),
            };
            body = body.child(if property.description.trim().is_empty() {
                field
            } else {
                field.help(format!("{} · {}", id, property.description))
            });
            match &property.related {
                Ok(item) if !item.trim().is_empty() => {
                    let copy = CopyButton::lazy(move |s: &mut State| {
                        linked(s, key, id).map(str::to_owned)
                    })
                    .label(self.label(Tr::InspectCopy))
                    .copied_label(self.label(Tr::Copied))
                    .control_size(ControlSize::Small)
                    .build(self.kit)
                    .key(format!("copy-related-{id}"));
                    let add = Button::new(self.label(Tr::Add))
                        .control_size(ControlSize::Small)
                        .on_press(move |s: &mut State| {
                            if s.app.active_session == Some(session)
                                && let Some(item) = linked(s, key, id).map(str::to_owned)
                            {
                                s.app.add_items(session, vec![(item, String::new())]);
                            }
                        })
                        .build(self.kit)
                        .key(format!("watch-related-{id}"));
                    body = body.child(
                        row()
                            .w_full()
                            .center_y()
                            .gap(4.)
                            .child(self.note(item).grow(1.).shrink().min_w(0.))
                            .child(copy)
                            .child(add),
                    );
                }
                Err(message) => {
                    body = body
                        .child(self.pair(Tr::InspectRelated, &backend_text(self.lang, message)));
                }
                Ok(_) => {}
            }
        }
        body
    }
}

#[cfg(all(test, feature = "test-support"))]
mod tests {
    use super::*;
    use crate::app::App;
    use crate::bff::model::BackendMsg;
    use rune::{Cx, Env, Runtime};

    #[test]
    fn zero_missing_and_failed_properties_have_distinct_presentations() {
        fn render(_: &State, _: &mut Cx<State>) -> El {
            let kit = Kit::neutral(false);
            let facts = Facts {
                kit: &kit,
                lang: Lang::En,
            };
            facts.fields(
                col().w(340.),
                SessionId::FIRST,
                ItemKey::FIRST,
                &[
                    DaProperty {
                        id: 103,
                        description: String::new(),
                        value: Ok("0".into()),
                        related: Ok("Scale.Low".into()),
                    },
                    DaProperty {
                        id: 102,
                        description: String::new(),
                        value: Err(BackendMsg::Raw("failed-high".into())),
                        related: Ok(String::new()),
                    },
                ],
            )
        }
        let mut rt = Runtime::new(
            State::new(App::new_test()),
            render,
            (360., 1000.),
            Env::new(false, 1.),
        );
        rt.frame(0.);
        let fields = rt.elements();
        for expected in ["0", "failed-high", tr(Lang::En, Tr::InspectMissing)] {
            assert!(
                fields.iter().any(|e| e.text.as_deref() == Some(expected)),
                "{expected}"
            );
        }
        assert!(rt.find("copy-related-103").is_some());
        assert!(rt.find("watch-related-103").is_some());
        assert!(rt.find("watch-related-102").is_none());
    }
}
