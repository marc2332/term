mod bot;
mod controls;

pub(in crate::shell) use bot::BotTerminalPage;
mod panel;

use freya::icons::lucide;
use freya::material_design::RippleExt;
use freya::prelude::*;
use freya::radio::*;
use freya::router::RouterContext;
use freya_gestures::LongPress;
use freya_page::Page;
use marcterm_ui::ProgramIcon;
use marcterm_ui::state::{AppAction, AppChannel, Axis};

use crate::shell::{
    action_content,
    pages::workspace::terminal::{controls::TerminalControls, panel::Panel},
    top_bar::TopBar,
};

#[derive(PartialEq)]
pub(in crate::shell) struct TerminalPage;

impl Component for TerminalPage {
    fn render(&self) -> impl IntoElement {
        let mut radio = use_radio(AppChannel::Tabs);
        let state = radio.read();
        let theme = use_theme();
        let theme = theme.read();
        let selected = theme.color(ColorRole::Active);
        let surface = theme.color(ColorRole::SurfaceTertiary);
        if let Some(agent) = state
            .active_tab()
            .and_then(|tab| tab.panels.leaf(tab.active_panel)?.agent())
        {
            return BotTerminalPage {
                panel_id: agent.panel_id,
            }
            .into_element();
        }
        let active = state.active_tab().and_then(|tab| {
            let panel_id = tab.active_panel;
            tab.panels.handle(panel_id).cloned().map(|handle| Panel {
                panel_id,
                tab_id: tab.id,
                handle,
                font_size: state.font_size,
                font_family: state.font_family.clone(),
            })
        });

        if let (Some(active), Some(tab)) = (active, state.active_tab()) {
            let tab_id = tab.id;
            let can_close = tab.panels.leaf_handle().is_none();
            let panels = tab.panels.leaves().into_iter().filter(|panel| {
                tab.panels
                    .leaf(*panel)
                    .and_then(|leaf| leaf.agent())
                    .is_none()
            });
            let controls = TerminalControls {
                handle: active.handle.clone(),
            };

            let on_press = move |_| AppAction::SplitPanel(Axis::Horizontal).dispatch(radio);

            let on_back = |_| RouterContext::get().go_back();

            return Page::new(active)
                .header(
                    rect()
                        .width(Size::fill())
                        .horizontal()
                        .content(Content::flex())
                        .cross_align(Alignment::Center)
                        .padding((4., 8.))
                        .spacing(4.)
                        .background(surface)
                        .child(
                            Button::new()
                                .flat()
                                .rounded_full()
                                .padding(10.)
                                .a11y_focusable(false)
                                .on_press(on_back)
                                .ripple()
                                .child(
                                    SvgViewer::new(lucide::arrow_left())
                                        .width(Size::px(22.))
                                        .height(Size::px(22.))
                                        .theme_stroke()
                                        .a11y_alt("Back"),
                                ),
                        )
                        .child(
                            ScrollView::new()
                                .horizontal()
                                .width(Size::flex(1.))
                                .height(Size::px(42.))
                                .show_scrollbar(false)
                                .child(
                                    rect()
                                        .width(Size::auto())
                                        .horizontal()
                                        .spacing(4.)
                                        .children(panels.enumerate().map(|(index, panel)| {
                                            let title = format!("Panel {}", index + 1);
                                            let icon = tab
                                                .panels
                                                .handle(panel)
                                                .map(ProgramIcon::from_terminal)
                                                .unwrap_or_default();
                                            let menu = move || {
                                                let on_press = move |_| {
                                                    AppAction::ClosePanel { tab_id, panel }
                                                        .dispatch(radio)
                                                };

                                                Menu::new().child(
                                                    MenuItem::new()
                                                        .on_press(on_press)
                                                        .child("Close panel"),
                                                )
                                            };
                                            let on_press = move |_| {
                                                if let Some(tab) = radio.write().tab_mut(tab_id) {
                                                    tab.activate_panel(panel);
                                                }
                                            };

                                            let button = Button::new()
                                                .flat()
                                                .width(Size::px(112.))
                                                .height(Size::px(42.))
                                                .a11y_focusable(false)
                                                .maybe(panel == tab.active_panel, |el| {
                                                    el.background(selected)
                                                })
                                                .on_press(on_press)
                                                .maybe(can_close, |el| {
                                                    let on_secondary_down =
                                                        move |event: Event<PressEventData>| {
                                                            event.stop_propagation();
                                                            ContextMenu::open_from_down(menu());
                                                        };

                                                    el.on_secondary_down(on_secondary_down)
                                                })
                                                .ripple()
                                                .child(
                                                    rect()
                                                        .horizontal()
                                                        .cross_align(Alignment::Center)
                                                        .spacing(6.)
                                                        .child(icon)
                                                        .child(label().text(title).max_lines(1)),
                                                );
                                            let on_long_press = move |_| ContextMenu::open(menu());

                                            LongPress::new(on_long_press)
                                                .key(panel.0)
                                                .enabled(can_close)
                                                .width(Size::px(112.))
                                                .height(Size::px(42.))
                                                .child(button)
                                        })),
                                ),
                        )
                        .child(
                            Button::new()
                                .flat()
                                .height(Size::px(42.))
                                .a11y_focusable(false)
                                .on_press(on_press)
                                .ripple()
                                .child(action_content(lucide::plus(), "Split")),
                        ),
                )
                .footer(controls)
                .into_element();
        }

        Page::new(rect().expanded().center().child("No terminal selected"))
            .header(TopBar::new("Terminal").back(|_| RouterContext::get().go_back()))
            .into_element()
    }
}
