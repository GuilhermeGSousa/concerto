use concerto_color::Color;
use concerto_ecs::{
    command::CommandQueue,
    component::Component,
    query::Query,
    signal::{EntitySignal, On, Signal},
};
use concerto_window::input::MouseButton;

use crate::{interaction::UIClick, material::UIMaterial, text::UIText};

/// A toggleable boolean widget.
#[derive(Component)]
pub struct UICheckbox {
    /// Whether the box is ticked.
    pub checked: bool,
    /// Colour when `checked == true`.
    pub checked_color: Color,
    /// Colour when `checked == false`.
    pub unchecked_color: Color,
    /// Colour of the label when `checked == true`, readable on `checked_color`.
    pub checked_text: Color,
    /// Colour of the label when `checked == false`, readable on `unchecked_color`.
    pub unchecked_text: Color,
}

impl UICheckbox {
    /// The label's colour for the current state: `checked_text` or `unchecked_text`.
    pub fn label_color(&self) -> Color {
        if self.checked {
            self.checked_text
        } else {
            self.unchecked_text
        }
    }
}

/// Sent to a [`UICheckbox`] when it is toggled.
pub struct UICheckboxChanged {
    /// The new state.
    pub checked: bool,
}

impl Signal for UICheckboxChanged {}
impl EntitySignal for UICheckboxChanged {}

/// Click listener that toggles the [`UICheckbox`] it sits on and recolours its label.
pub fn toggle_checkbox(
    on: On<UIClick>,
    mut checkboxes: Query<(&mut UICheckbox, Option<&mut UIText>)>,
    mut cmd: CommandQueue,
) {
    if on.signal().button != MouseButton::Left {
        return;
    }
    let Some((mut checkbox, label)) = checkboxes.get_entity_mut(on.entity()) else {
        return;
    };
    checkbox.checked = !checkbox.checked;
    if let Some(mut label) = label {
        label.color = Some(checkbox.label_color());
    }
    cmd.entity(on.entity()).trigger(UICheckboxChanged {
        checked: checkbox.checked,
    });
}

/// Drives `UIMaterial::color` and the label's `UIText::color` from `UICheckbox::checked` each
/// frame.
pub(crate) fn sync_checkbox_material(
    mut checkboxes: Query<(&UICheckbox, &mut UIMaterial, Option<&mut UIText>)>,
) {
    for (checkbox, mut material, label) in checkboxes.iter_mut() {
        let color = if checkbox.checked {
            checkbox.checked_color
        } else {
            checkbox.unchecked_color
        }
        .to_linear();
        if material.color != color {
            material.color = color;
        }
        if let Some(mut label) = label {
            let ink = Some(checkbox.label_color());
            if label.color != ink {
                label.color = ink;
            }
        }
    }
}
