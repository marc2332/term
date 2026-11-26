use freya::prelude::*;

#[derive(Clone, Copy)]
pub(crate) struct Rename {
    editing: State<bool>,
    value: State<String>,
    was_focused: State<bool>,
    cancelled: State<bool>,
    input_id: AccessibilityId,
}

impl Rename {
    pub(crate) fn begin(mut self, value: String) {
        self.was_focused.set(false);
        self.cancelled.set(false);
        self.value.set(value);
        self.editing.set(true);
    }

    pub(crate) fn is_editing(self) -> bool {
        *self.editing.read()
    }

    pub(crate) fn is_editing_untracked(self) -> bool {
        *self.editing.peek()
    }

    pub(crate) fn input(mut self) -> Input {
        Input::new(self.value)
            .flat()
            .compact()
            .width(Size::flex(1.))
            .auto_focus(true)
            .a11y_id(self.input_id)
            .background(Color::TRANSPARENT)
            .focus_background(Color::TRANSPARENT)
            .border_fill(Color::TRANSPARENT)
            .focus_border_fill(Color::TRANSPARENT)
            .padding(Gaps::new(0., 0., 0., 0.))
            .on_pre_key_down(move |event: Event<KeyboardEventData>| match &event.key {
                Key::Named(NamedKey::Enter) => {
                    self.input_id.request_unfocus();
                    false
                }
                Key::Named(NamedKey::Escape) => {
                    self.cancelled.set(true);
                    true
                }
                Key::Named(NamedKey::Tab) => false,
                _ => {
                    event.stop_propagation();
                    event.prevent_default();
                    true
                }
            })
    }
}

pub(crate) fn use_rename(mut commit: impl FnMut(String) + 'static) -> Rename {
    let mut rename = Rename {
        editing: use_state(|| false),
        value: use_state(String::new),
        was_focused: use_state(|| false),
        cancelled: use_state(|| false),
        input_id: use_a11y(),
    };

    use_side_effect(move || {
        if !rename.is_editing() {
            return;
        }
        if rename.input_id.is_focused() {
            rename.was_focused.set_if_modified(true);
        } else if *rename.was_focused.peek() {
            if !*rename.cancelled.peek() {
                commit(rename.value.peek().clone());
            }
            rename.editing.set(false);
            rename.was_focused.set(false);
            rename.cancelled.set(false);
        }
    });

    rename
}
