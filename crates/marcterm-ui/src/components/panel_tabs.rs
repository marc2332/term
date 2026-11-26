use freya::material_design::ButtonRippleExt;
use freya::prelude::*;
use freya::radio::*;

use crate::ProgramIcon;
use crate::components::app::WorkspaceViewport;
use crate::state::AppChannel;

#[derive(Clone, Copy, PartialEq)]
pub struct PanelTabs(pub ScrollController);

impl Component for PanelTabs {
    fn render(&self) -> impl IntoElement {
        let mut drawer = use_hook(WorkspaceViewport::get).drawer;
        let mut radio = use_radio(AppChannel::Tabs);
        let panels = radio.read().active_tab().map(|tab| {
            let mut panels = Vec::new();
            tab.panels.visit_leaves(&mut |_, panel_id, handle| {
                panels.push((panel_id, ProgramIcon::from_terminal(handle)));
            });

            (tab.id, tab.active_panel, panels)
        });

        ScrollView::new()
            .scroll_controller(self.0)
            .drag_scrolling(false)
            .expanded()
            .direction(Direction::Horizontal)
            .scroll_with_arrows(false)
            .show_scrollbar(false)
            .child(
                rect()
                    .width(Size::auto())
                    .height(Size::fill())
                    .horizontal()
                    .cross_align(Alignment::Center)
                    .spacing(4.)
                    .padding((0., 8., 0., 0.))
                    .children(panels.into_iter().flat_map(|(tab_id, active, leaves)| {
                        leaves
                            .into_iter()
                            .enumerate()
                            .map(move |(index, (panel_id, icon))| {
                                Button::new()
                                    .key(panel_id.0)
                                    .width(Size::px(120.))
                                    .rounded_full()
                                    .height(Size::px(40.))
                                    .flat()
                                    .background(if panel_id == active {
                                        (62, 60, 66)
                                    } else {
                                        (32, 32, 36)
                                    })
                                    .on_press(move |event: Event<PressEventData>| {
                                        event.stop_propagation();
                                        if let Some(tab) = radio.write().tab_mut(tab_id) {
                                            tab.activate_panel(panel_id);
                                        }
                                        drawer.set(false);
                                    })
                                    .ripple()
                                    .child(
                                        rect()
                                            .expanded()
                                            .horizontal()
                                            .center()
                                            .spacing(6.)
                                            .child(icon)
                                            .child(format!("Panel {}", index + 1)),
                                    )
                            })
                    })),
            )
    }
}
