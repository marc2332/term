use freya::icons::lucide;
use freya::material_design::ButtonRippleExt;
use freya::prelude::*;
use freya::radio::*;
use rio_vt::event::ProgressReport;

use crate::ProgramIcon;
use crate::components::app::WorkspaceViewport;
use crate::components::tab_bar::menus::{
    copy_path_item, menu_item, menu_separator, show_sidebar_menu,
};
use crate::components::tab_bar::rename::use_rename;
use crate::components::terminal_progress::TerminalProgress;
use crate::gestures::LongPress;
use crate::state::{AppAction, AppChannel, AppRadio, TabId};

fn close_button(tab_id: TabId, mut radio: AppRadio, icon: SvgViewer) -> Element {
    Button::new()
        .flat()
        .width(Size::px(20.))
        .height(Size::px(20.))
        .compact()
        .rounded_full()
        .on_press(move |e: Event<PressEventData>| {
            e.stop_propagation();
            radio.async_apply(AppAction::CloseTab { tab_id });
        })
        .child(
            icon.width(Size::px(14.))
                .height(Size::px(14.))
                .stroke((200, 200, 200))
                .a11y_alt("Close terminal"),
        )
        .into_element()
}

#[derive(PartialEq, Clone)]
pub(crate) struct TabButton {
    pub(crate) tab_id: TabId,
    pub(crate) index: usize,
    pub(crate) title: String,
    pub(crate) program_icon: ProgramIcon,
    pub(crate) progress: Option<ProgressReport>,
    pub(crate) custom_title: String,
    pub(crate) is_active: bool,
    pub(crate) collapsed: bool,
    /// Member of a tab group, indented under its header.
    pub(crate) in_group: bool,
}

impl Component for TabButton {
    fn render(&self) -> impl IntoElement {
        let mobile = use_hook(WorkspaceViewport::get).compact;
        let tab_id = self.tab_id;
        let custom_title = self.custom_title.clone();
        let is_active = self.is_active;
        let theme = use_theme();
        let mut radio = use_radio(AppChannel::Tabs);
        let mut hovered = use_state(|| false);
        let rename =
            use_rename(move |name| radio.async_apply(AppAction::RenameTab { tab_id, name }));

        let background: Color = if is_active {
            *theme.read().get_var::<Color>(ColorRole::Active.key())
        } else {
            Color::TRANSPARENT
        };
        let text_color: Color = if is_active {
            (230, 230, 230).into()
        } else {
            (140, 140, 140).into()
        };

        let is_editing = rename.is_editing();

        let title_element = if is_editing {
            rename.input().into_element()
        } else {
            label()
                .text(self.title.clone())
                .width(Size::flex(1.))
                .max_lines(1)
                .text_overflow(TextOverflow::Ellipsis)
                .into_element()
        };

        let is_hovered = *hovered.read();
        let trailing = rect()
            .width(Size::px(if mobile && self.progress.is_some() {
                42.
            } else {
                20.
            }))
            .height(Size::px(20.))
            .horizontal()
            .cross_align(Alignment::Center)
            .spacing(2.)
            .maybe_child(
                self.progress
                    .filter(|_| mobile || !is_hovered)
                    .map(|report| TerminalProgress { report }),
            )
            .maybe_child(
                (mobile || is_hovered)
                    .then(|| close_button(tab_id, radio, SvgViewer::new(lucide::x()))),
            );

        let separator_color = *theme.read().get_var::<Color>(ColorRole::Border.key());
        let open_menu: EventHandler<bool> = (move |from_down: bool| {
            let rename_title = custom_title.clone();
            let (in_group, path) = match radio.read().tab(tab_id) {
                Some(tab) => (
                    tab.group.is_some(),
                    tab.panels
                        .handle(tab.active_panel)
                        .and_then(|handle| handle.cwd())
                        .or_else(|| tab.worktree.clone()),
                ),
                None => (false, None),
            };
            show_sidebar_menu(
                Menu::new()
                    .map(path, |el, path| el.child(copy_path_item(path)))
                    .child(menu_item(
                        SvgViewer::new(lucide::pencil()),
                        "Rename",
                        move || {
                            rename.begin(rename_title.clone());
                        },
                    ))
                    .child(menu_separator(separator_color))
                    .maybe(in_group, |el| {
                        el.child(menu_item(
                            SvgViewer::new(lucide::folder_minus()),
                            "Remove from group",
                            move || {
                                radio.async_apply(AppAction::SetTabGroup {
                                    tab_id,
                                    group: None,
                                });
                            },
                        ))
                    })
                    .child(menu_item(
                        SvgViewer::new(lucide::folder_plus()),
                        "New group",
                        move || {
                            radio.async_apply(AppAction::CreateTabGroup { tab_id });
                        },
                    ))
                    .child(menu_separator(separator_color))
                    .child(menu_item(SvgViewer::new(lucide::x()), "Close", move || {
                        radio.async_apply(AppAction::CloseTab { tab_id });
                    })),
                from_down,
            );
        })
        .into();
        let button = Button::new()
            .flat()
            .width(Size::fill())
            .maybe(!mobile, |el| el.compact())
            .background(background)
            .color(text_color)
            .on_pointer_down({
                let open_menu = open_menu.clone();
                move |event: Event<PointerEventData>| {
                    if let PointerEventData::Mouse(mouse) = event.data()
                        && mouse.button == Some(MouseButton::Right)
                    {
                        open_menu.call(true);
                    }
                }
            })
            .on_press(move |_: Event<PressEventData>| {
                if !is_editing {
                    radio.write().switch_to_tab(tab_id);
                }
            })
            .ripple()
            .color((230, 230, 230))
            .child(if self.collapsed {
                rect().expanded().center().child(
                    label()
                        .text(format!("{}", self.index + 1))
                        .body()
                        .max_lines(1),
                )
            } else {
                rect()
                    .width(Size::fill())
                    .horizontal()
                    .theme_font_size(TextRole::Control)
                    .content(Content::flex())
                    .cross_align(Alignment::Center)
                    .main_align(Alignment::SpaceBetween)
                    .spacing(6.)
                    .child(
                        rect()
                            .width(Size::px(28.))
                            .center()
                            .child(self.program_icon),
                    )
                    .child(title_element)
                    .child(trailing)
            });

        let indent = if self.in_group && !self.collapsed {
            12.
        } else {
            0.
        };

        rect()
            .width(Size::fill())
            .maybe(!mobile, |el| {
                el.height(Size::px(if self.collapsed { 28. } else { 31. }))
            })
            .padding((0., 0., 0., indent))
            .on_pointer_over(move |_| hovered.set_if_modified(true))
            .on_pointer_out(move |_| hovered.set_if_modified(false))
            .child(
                LongPress::new(move |_| open_menu.call(false))
                    .enabled(!is_editing)
                    .maybe(mobile, |el| el.height(Size::auto()))
                    .child(button),
            )
    }

    fn render_key(&self) -> DiffKey {
        DiffKey::from(&self.tab_id)
    }
}
