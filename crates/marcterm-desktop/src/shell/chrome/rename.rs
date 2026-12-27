use freya::prelude::*;

#[derive(Clone, Copy)]
pub(crate) struct Rename {
    phase: State<RenamePhase>,
    value: State<String>,
    input_id: AccessibilityId,
}

#[derive(Clone, Copy, PartialEq)]
enum RenamePhase {
    Closed,
    AwaitingFocus,
    Editing,
    Cancelled,
}

impl Rename {
    pub(crate) fn begin(mut self, value: String) {
        self.value.set_if_modified(value);
        self.phase.set_if_modified(RenamePhase::AwaitingFocus);
    }

    pub(crate) fn is_editing(self) -> bool {
        *self.phase.read() != RenamePhase::Closed
    }

    pub(crate) fn is_editing_untracked(self) -> bool {
        *self.phase.peek() != RenamePhase::Closed
    }

    pub(crate) fn input(mut self) -> Input {
        let on_pre_key_down = move |event: Event<KeyboardEventData>| match &event.key {
            Key::Named(NamedKey::Enter) => {
                self.input_id.request_unfocus();
                false
            }
            Key::Named(NamedKey::Escape) => {
                event.stop_propagation();
                self.phase.set_if_modified(RenamePhase::Cancelled);
                self.input_id.request_unfocus();
                false
            }
            Key::Named(NamedKey::Tab) => false,
            _ => {
                event.stop_propagation();
                event.prevent_default();
                true
            }
        };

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
            .on_pre_key_down(on_pre_key_down)
    }
}

pub(crate) fn use_rename(mut commit: impl FnMut(String) + 'static) -> Rename {
    let mut rename = Rename {
        phase: use_state(|| RenamePhase::Closed),
        value: use_state(String::new),
        input_id: use_a11y(),
    };

    use_side_effect(move || {
        let phase = *rename.phase.read();
        match phase {
            RenamePhase::AwaitingFocus if rename.input_id.is_focused() => {
                rename.phase.set(RenamePhase::Editing);
            }
            RenamePhase::Editing if !rename.input_id.is_focused() => {
                let value = rename.value.peek().clone();
                rename.phase.set(RenamePhase::Closed);
                commit(value);
            }
            RenamePhase::Cancelled => rename.phase.set(RenamePhase::Closed),
            _ => {}
        }
    });

    rename
}
