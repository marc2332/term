use std::time::Duration;

use freya::animation::*;
use freya::prelude::*;
use freya::radio::*;

use crate::{
    components::{app::WorkspaceViewport, panel::Panel},
    state::{AppAction, AppChannel, AppRadio, Axis, PanelNode, TabId},
};

#[derive(Clone, Copy, PartialEq)]
pub struct ExpandedPanel(pub State<Option<(TabId, AccessibilityId)>>);

impl ExpandedPanel {
    pub fn get() -> Self {
        consume_context()
    }

    pub(crate) fn split(mut self, radio: AppRadio, axis: Axis) {
        self.0.set_if_modified(None);
        AppAction::SplitPanel(axis).dispatch(radio);
    }
}

#[derive(PartialEq, Clone, Copy)]
pub struct TabContent;

impl Component for TabContent {
    fn render(&self) -> impl IntoElement {
        let viewport = use_hook(WorkspaceViewport::get);
        let compact = viewport.compact;
        let radio = use_radio(AppChannel::Tabs);
        let mut expanded_panel = use_hook(ExpandedPanel::get).0;
        let mut workspace_area = use_state(Area::zero);

        use_side_effect(move || {
            let expanded = *expanded_panel.read();
            if let Some((tab_id, panel_id)) = expanded
                && (compact
                    || !radio.read().active_tab().is_some_and(|tab| {
                        tab.id == tab_id && tab.panels.handle(panel_id).is_some()
                    }))
            {
                expanded_panel.set(None);
            }
        });

        let theme = use_theme();
        let state = radio.read();
        let font_size = state.font_size;
        let font_family = state.font_family.as_deref();

        if let Some(tab) = state.tabs.get(state.active_tab) {
            if compact {
                let tab_id = tab.id;
                let active = tab.active_panel;
                return rect()
                    .expanded()
                    .maybe_child(tab.panels.handle(active).cloned().map(|handle| Panel {
                        panel_id: active,
                        tab_id,
                        handle,
                        font_size,
                        font_family: font_family.map(str::to_owned),
                    }));
            }

            let expanded = expanded_panel
                .read()
                .filter(|(tab_id, panel_id)| {
                    *tab_id == tab.id && tab.panels.handle(*panel_id).is_some()
                })
                .map(|(_, panel_id)| panel_id);

            rect()
                .expanded()
                .corner_radius(10.)
                .a11y_alt("Panels workspace")
                .on_sized(move |event: Event<SizedEventData>| {
                    workspace_area.set_if_modified(event.area);
                })
                .child(
                    rect()
                        .width(Size::window_percent(100.))
                        .height(Size::window_percent(100.))
                        .position(Position::new_global().left(0.).top(0.))
                        .layer(Layer::OverlayLevel(2))
                        .interactive(expanded.is_some())
                        .background(if expanded.is_some() {
                            *theme.read().get_var::<Color>(ColorRole::Overlay.key())
                        } else {
                            Color::TRANSPARENT
                        })
                        .a11y_alt("Shrink expanded panel")
                        .on_press(move |event: Event<PressEventData>| {
                            event.stop_propagation();
                            expanded_panel.set(None);
                        }),
                )
                .child(Self::render_node(
                    &tab.panels,
                    font_size,
                    font_family,
                    tab.id,
                    &tab.panels.leaves(),
                    expanded,
                    *workspace_area.read(),
                ))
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
    ) -> Element {
        match node {
            PanelNode::Leaf(panel_id, handle, _) => rect()
                .expanded()
                .child(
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
                )
                .into_element(),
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
                        )),
                    )
                    .into_element()
            }
        }
    }
}
