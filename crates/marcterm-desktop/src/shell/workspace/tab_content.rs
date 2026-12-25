use std::time::Duration;

use freya::animation::*;
use freya::prelude::*;
use freya::radio::*;

use marcterm_ui::state::{AppChannel, Axis, PanelNode, TabId};

use crate::shell::workspace::panel::Panel;
use crate::shell::workspace::panel_chooser::{PanelChooser, SplitChooser, SplitRequest};

#[derive(Clone, Copy, PartialEq)]
pub struct ExpandedPanel(pub State<Option<(TabId, AccessibilityId)>>);

impl ExpandedPanel {
    pub fn get() -> Option<Self> {
        try_consume_context()
    }
}

#[derive(PartialEq)]
pub(crate) struct EmptyTab;

impl Component for EmptyTab {
    fn render(&self) -> impl IntoElement {
        rect().expanded()
    }
}

#[derive(PartialEq)]
pub(crate) struct TabContent {
    pub tab_id: TabId,
}

impl Component for TabContent {
    fn render(&self) -> impl IntoElement {
        let radio = use_radio(AppChannel::Tabs);
        let mut expanded_panel = use_hook(ExpandedPanel::get)
            .expect("desktop expansion state")
            .0;
        let mut workspace_area = use_state(Area::zero);
        let chooser = use_hook(SplitChooser::get);

        use_side_effect(move || {
            let expanded = *expanded_panel.read();
            if let Some((tab_id, panel_id)) = expanded
                && !radio
                    .read()
                    .active_tab()
                    .is_some_and(|tab| tab.id == tab_id && tab.panels.handle(panel_id).is_some())
            {
                expanded_panel.set(None);
            }
        });

        let theme = use_theme();
        let state = radio.read();
        let font_size = state.font_size;
        let font_family = state.font_family.as_deref();

        if let Some(tab) = state.tab(self.tab_id) {
            let active_request = chooser.0.read();
            let request = active_request
                .as_ref()
                .filter(|request| request.tab == tab.id);
            let expanded = expanded_panel
                .read()
                .filter(|(tab_id, panel_id)| {
                    *tab_id == tab.id && tab.panels.handle(*panel_id).is_some()
                })
                .map(|(_, panel_id)| panel_id);

            let on_press = move |event: Event<PressEventData>| {
                event.stop_propagation();
                expanded_panel.set(None);
            };

            let on_sized = move |event: Event<SizedEventData>| {
                workspace_area.set_if_modified(event.area);
            };

            rect()
                .expanded()
                .corner_radius(10.)
                .vertical()
                .content(Content::flex())
                .a11y_alt("Panels workspace")
                .on_sized(on_sized)
                .maybe(expanded.is_some(), |workspace| {
                    workspace.child(
                        rect()
                            .width(Size::window_percent(100.))
                            .height(Size::window_percent(100.))
                            .position(Position::new_global().left(0.).top(0.))
                            .layer(Layer::OverlayLevel(2))
                            .background(theme.read().color(ColorRole::Overlay))
                            .a11y_alt("Shrink expanded panel")
                            .on_press(on_press),
                    )
                })
                .child(
                    rect()
                        .width(Size::fill())
                        .height(Size::flex(1.))
                        .child(Self::render_node(
                            &tab.panels,
                            font_size,
                            font_family,
                            tab.id,
                            &tab.panels.leaves(),
                            expanded,
                            *workspace_area.read(),
                            request,
                        )),
                )
        } else {
            rect().expanded()
        }
    }
}

impl TabContent {
    fn render_node(
        node: &PanelNode,
        font_size: f32,
        font_family: Option<&str>,
        tab_id: TabId,
        leaves: &[AccessibilityId],
        expanded: Option<AccessibilityId>,
        workspace_area: Area,
        request: Option<&SplitRequest>,
    ) -> Element {
        match node {
            PanelNode::Leaf(panel_id, handle, ..) => {
                let terminal = rect().expanded().child(
                    rect()
                        .expanded()
                        .layer(Layer::OverlayLevel(1))
                        .maybe(expanded == Some(*panel_id), |el| {
                            el.layer(Layer::OverlayLevel(2))
                                .position(Position::new_global())
                                .offset_x(workspace_area.min_x() + workspace_area.width() * 0.025)
                                .offset_y(workspace_area.min_y() + workspace_area.height() * 0.025)
                                .width(Size::px(workspace_area.width() * 0.95))
                                .height(Size::px(workspace_area.height() * 0.95))
                        })
                        .child(
                            Portal::new(handle.id())
                                .animation_layer(100)
                                .key(handle.id().0)
                                .expanded()
                                .function(Function::Expo)
                                .ease(Ease::Out)
                                .duration(Duration::from_millis(265))
                                .animation_dependency((
                                    leaves.iter().position(|id| id == panel_id),
                                    expanded == Some(*panel_id),
                                ))
                                .child(Panel {
                                    panel_id: *panel_id,
                                    handle: handle.clone(),
                                    font_size,
                                    font_family: font_family.map(str::to_owned),
                                    tab_id,
                                }),
                        ),
                );
                if let Some(request) = request.filter(|request| request.source == *panel_id) {
                    let direction = match request.axis {
                        Axis::Horizontal => Direction::Horizontal,
                        Axis::Vertical => Direction::Vertical,
                    };
                    ResizableContainer::new()
                        .direction(direction)
                        .panel(ResizablePanel::new(PanelSize::percent(50.)).child(terminal))
                        .panel(
                            ResizablePanel::new(PanelSize::percent(50.)).child(PanelChooser {
                                request: request.clone(),
                            }),
                        )
                        .into_element()
                } else {
                    terminal.into_element()
                }
            }
            PanelNode::Horizontal(left, right) | PanelNode::Vertical(left, right) => {
                ResizableContainer::new()
                    .direction(if matches!(node, PanelNode::Horizontal(..)) {
                        Direction::Horizontal
                    } else {
                        Direction::Vertical
                    })
                    .panel(
                        ResizablePanel::new(PanelSize::percent(50.)).child(Self::render_node(
                            left,
                            font_size,
                            font_family,
                            tab_id,
                            leaves,
                            expanded,
                            workspace_area,
                            request,
                        )),
                    )
                    .panel(
                        ResizablePanel::new(PanelSize::percent(50.)).child(Self::render_node(
                            right,
                            font_size,
                            font_family,
                            tab_id,
                            leaves,
                            expanded,
                            workspace_area,
                            request,
                        )),
                    )
                    .into_element()
            }
        }
    }
}
