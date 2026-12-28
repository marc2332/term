use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use freya::prelude::*;

#[derive(Default)]
enum PressState {
    #[default]
    Idle,
    Armed {
        origin: PointerEventData,
        task: TaskHandle,
    },
    Activated(PointerEventData),
}

impl PressState {
    fn cancel(&mut self) {
        if let Self::Armed { task, .. } = std::mem::take(self) {
            task.try_cancel();
        }
    }

    fn activate(&mut self) -> bool {
        if let Self::Armed { origin, .. } = self {
            *self = Self::Activated(origin.clone());
            return true;
        }
        false
    }

    fn origin(&self) -> Option<&PointerEventData> {
        match self {
            Self::Idle => None,
            Self::Armed { origin, .. } | Self::Activated(origin) => Some(origin),
        }
    }

    fn same_pointer(origin: &PointerEventData, current: &PointerEventData) -> bool {
        match (origin, current) {
            (PointerEventData::Touch(origin), PointerEventData::Touch(current)) => {
                origin.finger_id == current.finger_id
            }
            (PointerEventData::Mouse(origin), PointerEventData::Mouse(current)) => {
                current.button.is_none() || origin.button == current.button
            }
            _ => false,
        }
    }
}

#[derive(Clone, PartialEq)]
pub struct LongPress {
    elements: Vec<Element>,
    key: DiffKey,
    duration: Duration,
    movement_tolerance: f64,
    android_only: bool,
    enabled: bool,
    width: Size,
    height: Size,
    on_activate: EventHandler<Event<PressEventData>>,
}

impl LongPress {
    pub fn new(on_activate: impl Into<EventHandler<Event<PressEventData>>>) -> Self {
        Self {
            elements: Vec::new(),
            key: DiffKey::default(),
            duration: Duration::from_millis(500),
            movement_tolerance: 8.,
            android_only: true,
            enabled: true,
            width: Size::fill(),
            height: Size::fill(),
            on_activate: on_activate.into(),
        }
    }

    pub fn duration(mut self, duration: Duration) -> Self {
        self.duration = duration;
        self
    }

    pub fn movement_tolerance(mut self, distance: f64) -> Self {
        self.movement_tolerance = distance.max(0.);
        self
    }

    /// Restrict the gesture to Android builds, which is the default.
    pub fn android_only(mut self, android_only: bool) -> Self {
        self.android_only = android_only;
        self
    }

    pub fn enabled(mut self, enabled: bool) -> Self {
        self.enabled = enabled;
        self
    }

    pub fn width(mut self, width: Size) -> Self {
        self.width = width;
        self
    }

    pub fn height(mut self, height: Size) -> Self {
        self.height = height;
        self
    }
}

impl ChildrenExt for LongPress {
    fn children_mut(&mut self) -> &mut Vec<Element> {
        &mut self.elements
    }
}

impl KeyExt for LongPress {
    fn key_mut(&mut self) -> &mut DiffKey {
        &mut self.key
    }
}

impl Component for LongPress {
    fn render_key(&self) -> DiffKey {
        self.key.clone().or(self.default_key())
    }

    fn render(&self) -> impl IntoElement {
        let content = rect()
            .width(self.width.clone())
            .height(self.height.clone())
            .children(self.elements.clone());
        let state = use_hook(|| Rc::new(RefCell::new(PressState::default())));
        use_drop({
            let state = state.clone();
            move || state.borrow_mut().cancel()
        });
        if self.android_only && !cfg!(target_os = "android") {
            state.borrow_mut().cancel();
            return content;
        }

        if !self.enabled {
            state.borrow_mut().cancel();
        }
        let enabled = self.enabled;
        let duration = self.duration;
        let tolerance = self.movement_tolerance;
        let on_activate = self.on_activate.clone();
        let on_pointer_down = {
            let state = state.clone();
            move |event: Event<PointerEventData>| {
                if !enabled {
                    return;
                }
                if let PointerEventData::Mouse(mouse) = event.data()
                    && mouse.button != Some(MouseButton::Left)
                {
                    return;
                }
                let different_pointer = state
                    .borrow()
                    .origin()
                    .is_some_and(|origin| !PressState::same_pointer(origin, event.data()));
                state.borrow_mut().cancel();
                if different_pointer {
                    return;
                }
                let origin = event.data().clone();
                let activation = event.map(|pointer| match pointer {
                    PointerEventData::Mouse(mouse) => PressEventData::Mouse(mouse),
                    PointerEventData::Touch(touch) => PressEventData::Touch(touch),
                });
                let task_state = state.clone();
                let on_activate = on_activate.clone();
                let task = spawn(async move {
                    async_io::Timer::after(duration).await;
                    if task_state.borrow_mut().activate() {
                        on_activate.call(activation);
                    }
                });
                *state.borrow_mut() = PressState::Armed { origin, task };
            }
        };

        let on_capture_global_pointer_move = {
            let state = state.clone();
            move |event: Event<PointerEventData>| {
                let cancel = {
                    let state = state.borrow();
                    match &*state {
                        PressState::Armed { origin, .. } => {
                            let distance = origin.global_location() - event.global_location();
                            PressState::same_pointer(origin, event.data())
                                && distance.square_length() > tolerance * tolerance
                        }
                        _ => false,
                    }
                };
                if cancel {
                    state.borrow_mut().cancel();
                }
            }
        };

        let on_capture_global_pointer_up = {
            let state = state.clone();
            move |event: Event<PointerEventData>| {
                let mut state = state.borrow_mut();
                if state
                    .origin()
                    .is_some_and(|origin| PressState::same_pointer(origin, event.data()))
                {
                    if matches!(*state, PressState::Activated(_)) {
                        event.prevent_default();
                    }
                    state.cancel();
                }
            }
        };

        let on_touch_cancel = move |_| state.borrow_mut().cancel();

        content
            .on_pointer_down(on_pointer_down)
            .on_capture_global_pointer_move(on_capture_global_pointer_move)
            .on_capture_global_pointer_up(on_capture_global_pointer_up)
            .on_touch_cancel(on_touch_cancel)
    }
}
