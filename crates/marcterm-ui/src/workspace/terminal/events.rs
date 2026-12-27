use std::cell::RefCell;
use std::rc::Rc;

use freya::terminal::{RioEvent, TerminalHandle};
use rio_vt::event::ProgressReport;
use tokio::sync::Notify;

#[derive(Default)]
pub(crate) struct PanelEventBatch {
    pub title: Option<String>,
    pub progress: Option<ProgressReport>,
    pub clipboard: Option<String>,
}

#[derive(Clone, Default)]
pub(crate) struct PanelEvents {
    pending: Rc<RefCell<PanelEventBatch>>,
    changed: Rc<Notify>,
}

impl PanelEvents {
    pub fn attach(handle: TerminalHandle, allow_clipboard: bool) -> (TerminalHandle, Self) {
        let events = Self::default();
        let listener = events.clone();
        let on_event = move |event, _| {
            let mut pending = listener.pending.borrow_mut();
            match event {
                RioEvent::Title(_, title) => pending.title = Some(title),
                RioEvent::ResetTitle => pending.title = Some(String::new()),
                RioEvent::ProgressReport(report) => pending.progress = Some(report),
                RioEvent::ClipboardStore(_, text) if allow_clipboard => {
                    pending.clipboard = Some(text)
                }
                _ => return,
            }
            drop(pending);
            listener.changed.notify_one();
        };

        let handle = handle.on_event(on_event);
        (handle, events)
    }

    pub async fn recv(&self) -> PanelEventBatch {
        self.changed.notified().await;
        self.pending.take()
    }
}
