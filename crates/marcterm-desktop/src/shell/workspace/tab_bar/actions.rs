use freya::icons::lucide;
use freya::material_design::RippleExt;
use freya::prelude::*;
use freya::radio::RadioAsyncReducer;

use crate::shell::workspace::WorkspaceViewport;
use marcterm_ui::state::{AppAction, AppRadio, Modal};

fn pill_button(
    icon: SvgViewer,
    tooltip: &'static str,
    on_press: impl FnMut(Event<PressEventData>) + 'static,
) -> impl IntoElement {
    TooltipContainer::new(Tooltip::new_text(tooltip))
        .position(AttachedPosition::Top)
        .child(
            Button::new()
                .flat()
                .expanded()
                .rounded_full()
                .on_press(on_press)
                .color((200, 200, 200))
                .ripple()
                .child(
                    rect().a11y_alt(tooltip).child(
                        icon.width(Size::px(17.))
                            .height(Size::px(17.))
                            .stroke((200, 200, 200)),
                    ),
                ),
        )
}

pub(crate) fn bottom_actions(
    mut radio: AppRadio,
    compact: bool,
    viewport: WorkspaceViewport,
) -> Rect {
    let WorkspaceViewport {
        mut sidebar_collapsed,
        mut settings_open,
        ..
    } = viewport;
    let new_tab = move |_| radio.async_apply(AppAction::OpenPlainTab { project: None });
    let add_project = move |_| radio.write().modal = Some(Modal::AddProject);

    let on_settings = move |_| settings_open.set_if_modified(true);
    let on_toggle_sidebar = move |_| sidebar_collapsed.toggle();

    if compact {
        rect()
            .width(Size::fill())
            .vertical()
            .spacing(4.)
            .child(sidebar_action_button(
                SvgViewer::new(lucide::panel_left_open()),
                "Expand Sidebar",
                on_toggle_sidebar,
            ))
            .child(sidebar_action_button(
                SvgViewer::new(lucide::circle_plus()),
                "New tab",
                new_tab,
            ))
            .child(sidebar_action_button(
                SvgViewer::new(lucide::folder_plus()),
                "Add project",
                add_project,
            ))
            .child(sidebar_action_button(
                SvgViewer::new(lucide::settings()),
                "Settings",
                on_settings,
            ))
    } else {
        rect()
            .width(Size::fill())
            .horizontal()
            .main_align(Alignment::End)
            .spacing(4.)
            .child(pill_button(
                SvgViewer::new(lucide::panel_left_close()),
                "Collapse Sidebar",
                on_toggle_sidebar,
            ))
            .child(pill_button(
                SvgViewer::new(lucide::circle_plus()),
                "New tab",
                new_tab,
            ))
            .child(pill_button(
                SvgViewer::new(lucide::folder_plus()),
                "Add project",
                add_project,
            ))
            .child(pill_button(
                SvgViewer::new(lucide::settings()),
                "Settings",
                on_settings,
            ))
    }
}

fn sidebar_action_button(
    icon: SvgViewer,
    text: &'static str,
    on_press: impl FnMut(Event<PressEventData>) + 'static,
) -> impl IntoElement {
    TooltipContainer::new(Tooltip::new_text(text)).child(
        Button::new()
            .flat()
            .width(Size::fill())
            .height(Size::px(31.))
            .corner_radius(CornerRadius::new_all(10.))
            .on_press(on_press)
            .ripple()
            .child(
                rect().a11y_alt(text).child(
                    icon.width(Size::px(16.))
                        .height(Size::px(16.))
                        .stroke((200, 200, 200)),
                ),
            ),
    )
}
