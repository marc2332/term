//! A layout frame with optional header and footer slots around a flexible body.

mod transition;

use freya::prelude::*;

pub use crate::transition::PageTransition;

/// Fills the space offered by its parent. The body takes the space left by the
/// header and footer. Only the body can scroll, and scrolling is opt-in.
#[derive(Clone, PartialEq)]
pub struct Page {
    header: Option<Element>,
    body: Element,
    footer: Option<Element>,
    scroll_body: bool,
}

impl Page {
    /// Creates a page with a non-scrolling body and no header or footer.
    pub fn new(body: impl IntoElement) -> Self {
        Self {
            header: None,
            body: body.into_element(),
            footer: None,
            scroll_body: false,
        }
    }

    /// Places content above the body.
    pub fn header(mut self, header: impl IntoElement) -> Self {
        self.header = Some(header.into_element());
        self
    }

    /// Places content below the body.
    pub fn footer(mut self, footer: impl IntoElement) -> Self {
        self.footer = Some(footer.into_element());
        self
    }

    /// Wraps the body in a vertical scroll view when enabled.
    pub fn scroll_body(mut self, scroll_body: bool) -> Self {
        self.scroll_body = scroll_body;
        self
    }
}

impl ComponentOwned for Page {
    fn render(self) -> impl IntoElement {
        rect()
            .expanded()
            .vertical()
            .content(Content::flex())
            .maybe_child(self.header)
            .child(
                rect()
                    .width(Size::fill())
                    .height(Size::flex(1.))
                    .overflow(Overflow::Clip)
                    .child(if self.scroll_body {
                        ScrollView::new().vertical().child(self.body).into_element()
                    } else {
                        self.body
                    }),
            )
            .maybe_child(self.footer)
    }
}
