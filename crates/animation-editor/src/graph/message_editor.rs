use concerto_animation::message::MessageType;
use concerto_ecs::{
    Component, Entity, Query, Res, ResMut, With,
    command::{CommandQueue, EntityCommandQueue},
    signal::{
        On,
        listener::{IntoListener, Listener},
    },
};
use concerto_editor::{
    asset_editor::ActiveEditor,
    asset_picker::{picker_button, picker_caret, picker_label},
    hosted::HostedApp,
    inspector::{
        EditContext, EditError, PropertyCommits, PropertyEditor, PropertyRow, PropertyRowValue,
    },
    metrics::EditorMetrics,
    name_menu::{NameMenu, close_menu, open_name_menu},
};
use concerto_name::Name;
use concerto_ui::elements::prelude::*;
use concerto_ui::{
    anchor::UIAnchoredPanel,
    interaction::{UIClick, UIDisabled},
    items::UIItemActivated,
    text::UIText,
    theme::UITheme,
};
use concerto_window::input::MouseButton;

use super::{panels::ListedType, params::short_type};

const NO_MESSAGE: &str = "None";

/// A button naming the message type a `MessageType` holds, which opens a menu of the types the front tab's preview registers with `register_animation_message`.
#[derive(Default)]
pub struct MessageTypeEditor;

#[derive(Component)]
pub(crate) struct MessageTypeLabel {
    row: Entity,
    button: Entity,
}

impl PropertyEditor<MessageType> for MessageTypeEditor {
    type Snapshot = Name;
    type Edit = Name;

    fn snapshot(&self, value: &MessageType) -> Name {
        value.path()
    }

    fn build(&self, row: &mut EntityCommandQueue, _: &Name, theme: &UITheme) {
        let entity = row.entity();
        row.add_child_with(
            picker_button(theme).on_click(toggle_message_menu(entity)),
            |mut button| {
                let label = MessageTypeLabel {
                    row: entity,
                    button: button.entity(),
                };
                button
                    .add_child((picker_label(theme), label))
                    .add_child(picker_caret(theme));
            },
        );
    }

    fn apply(
        &self,
        value: &mut MessageType,
        edit: &Name,
        _: &EditContext,
    ) -> Result<(), EditError> {
        *value = MessageType::named(*edit);
        Ok(())
    }

    fn edit_to(&self, value: &MessageType) -> Option<Name> {
        Some(value.path())
    }

    fn follows_snapshot(&self) -> bool {
        true
    }
}

fn message_of(values: &Query<&PropertyRowValue>, row: Entity) -> Option<Name> {
    values
        .get_entity(row)?
        .snapshot::<MessageType, MessageTypeEditor>()
        .copied()
}

fn front_messages(active: &ActiveEditor, hosts: &Query<&HostedApp>) -> Option<Vec<ListedType>> {
    let types = hosts.get_entity(active.0?)?.type_registry()?;
    Some(ListedType::messages(&types.read()))
}

fn toggle_message_menu(row: Entity) -> Listener<UIClick> {
    (move |on: On<UIClick>,
           active: Res<ActiveEditor>,
           hosts: Query<&HostedApp>,
           values: Query<&PropertyRowValue>,
           mut menus: Query<(Entity, &mut UIAnchoredPanel), With<NameMenu>>,
           theme: Res<UITheme>,
           metrics: Res<EditorMetrics>,
           mut cmd: CommandQueue| {
        if on.signal().button != MouseButton::Left {
            return;
        }
        let Some(listed) = front_messages(&active, &hosts) else {
            return;
        };
        let current = message_of(&values, row);
        let labels: Vec<&str> = listed.iter().map(|listed| listed.label.as_str()).collect();
        let current = listed
            .iter()
            .find(|listed| current.is_some_and(|current| current == listed.type_name))
            .map(|listed| listed.label.as_str());
        open_name_menu(
            on.entity(),
            &labels,
            current,
            |label| {
                let path = listed
                    .iter()
                    .find(|listed| listed.label == label)
                    .map(|listed| Name::new(&listed.type_name))
                    .unwrap_or_default();
                pick_message(row, path)
            },
            &mut menus,
            &theme,
            &metrics,
            &mut cmd,
        );
    })
    .into_listener()
}

fn pick_message(row: Entity, path: Name) -> Listener<UIItemActivated> {
    (move |_: On<UIItemActivated>,
           mut menus: Query<&mut UIAnchoredPanel, With<NameMenu>>,
           rows: Query<&PropertyRow>,
           values: Query<&PropertyRowValue>,
           mut commits: ResMut<PropertyCommits>| {
        close_menu(&mut menus);
        let Some(target) = rows.get_entity(row) else {
            return;
        };
        if message_of(&values, row) == Some(path) {
            return;
        }
        if let Err(error) = commits.push::<MessageType, MessageTypeEditor>(target, path) {
            log::warn!("Message type pick dropped: {error}");
        }
    })
    .into_listener()
}

pub(crate) fn refresh_message_rows(
    active: Res<ActiveEditor>,
    hosts: Query<&HostedApp>,
    values: Query<&PropertyRowValue>,
    mut labels: Query<(&MessageTypeLabel, &mut UIText)>,
    disabled: Query<&UIDisabled>,
    theme: Res<UITheme>,
    mut cmd: CommandQueue,
) {
    if labels.iter_mut().next().is_none() {
        return;
    }
    let listed = front_messages(&active, &hosts);
    for (label, mut text) in labels.iter_mut() {
        let Some(path) = message_of(&values, label.row) else {
            continue;
        };
        let known = listed
            .as_ref()
            .and_then(|listed| listed.iter().find(|listed| path == listed.type_name));
        let shown = match known {
            Some(listed) => listed.label.as_str(),
            None if path.is_empty() => NO_MESSAGE,
            None => short_type(&path),
        };
        if text.text != shown {
            text.text = shown.to_owned();
        }
        let color = match (&listed, known) {
            (None, _) => theme.text_muted,
            (Some(_), Some(_)) => theme.text,
            (Some(_), None) if path.is_empty() => theme.text_muted,
            (Some(_), None) => theme.warning,
        };
        if text.color != Some(color) {
            text.color = Some(color);
        }
        match (
            listed.is_none(),
            disabled.get_entity(label.button).is_some(),
        ) {
            (true, false) => cmd.insert(UIDisabled, label.button),
            (false, true) => cmd.remove::<UIDisabled>(label.button),
            _ => {}
        }
    }
}
