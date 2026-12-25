use freya::prelude::*;

use crate::shell::workspace::tab_bar::menus::with_sidebar_menu;
use crate::shell::workspace::tab_bar::{LEADING_INSET, TRAILING_INSET};

#[derive(Clone, PartialEq)]
pub(super) struct WorktreeItem {
    pub content: Element,
    pub height: f32,
    pub indent: f32,
    pub active: bool,
    pub on_press: EventHandler<Event<PressEventData>>,
    pub open_menu: EventHandler<bool>,
}

impl WorktreeItem {
    pub fn content(content: impl IntoElement) -> Rect {
        rect()
            .width(Size::fill())
            .padding((0., TRAILING_INSET, 0., LEADING_INSET))
            .child(content)
    }
}

impl ComponentOwned for WorktreeItem {
    fn render(self) -> impl IntoElement {
        let theme = use_theme();
        let background = if self.active {
            theme.read().color(ColorRole::Active)
        } else {
            Color::TRANSPARENT
        };

        rect()
            .width(Size::fill())
            .padding((0., 0., 0., self.indent))
            .child(with_sidebar_menu(
                Button::new()
                    .width(Size::fill())
                    .height(Size::px(self.height))
                    .flat()
                    .compact()
                    .background(background)
                    .color((230, 230, 230))
                    .on_press(self.on_press)
                    .child(self.content),
                Some(self.open_menu),
            ))
    }
}
