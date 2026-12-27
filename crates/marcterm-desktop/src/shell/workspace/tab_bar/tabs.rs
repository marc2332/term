use freya::icons::lucide;
use freya::material_design::RippleExt;
use freya::prelude::*;
use freya::radio::*;
use freya::router::RouterContext;
use freya_gestures::LongPress;
use rio_vt::event::ProgressReport;

use crate::shell::chrome::menu::{menu_item, menu_separator};
use crate::shell::chrome::rename::use_rename;
use crate::shell::routes::Route;
use crate::shell::workspace::tab_bar::TRAILING_INSET;
use crate::shell::workspace::tab_bar::menus::{copy_path_item, show_sidebar_menu};
use marcterm_ui::state::{AppAction, AppChannel, AppRadio, AppStation, TabId};
use marcterm_ui::{BotIcon, ProgramIcon};
use marcterm_ui::{TerminalProgress, WorkspaceRow};

fn close_button(tab_id: TabId, mut radio: AppRadio, icon: SvgViewer) -> Element {
    let on_press = move |e: Event<PressEventData>| {
        e.stop_propagation();
        radio.async_apply(AppAction::CloseTab { tab_id });
    };

    Button::new()
        .flat()
        .width(Size::px(20.))
        .height(Size::px(20.))
        .compact()
        .rounded_full()
        .on_press(on_press)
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
    pub(crate) agent_icon: Option<BotIcon>,
    pub(crate) progress: Option<ProgressReport>,
    pub(crate) custom_title: String,
    pub(crate) is_active: bool,
    pub(crate) collapsed: bool,
    pub(crate) height: f32,
    /// Member of a tab group, indented under its header.
    pub(crate) in_group: bool,
}

impl Component for TabButton {
    fn render(&self) -> impl IntoElement {
        let tab_id = self.tab_id;
        let custom_title = self.custom_title.clone();
        let is_active = self.is_active;
        let theme = use_theme();
        let mut radio = use_radio(AppChannel::Tabs);
        let station: AppStation = use_radio_station();
        let router = use_hook(RouterContext::get);
        let mut hovered = use_state(|| false);
        let rename =
            use_rename(move |name| radio.async_apply(AppAction::RenameTab { tab_id, name }));

        let background: Color = if is_active {
            theme.read().color(ColorRole::Active)
        } else {
            Color::TRANSPARENT
        };
        let text_color: Color = if is_active {
            (230, 230, 230).into()
        } else {
            (140, 140, 140).into()
        };

        let is_editing = rename.is_editing();

        let title_editor = is_editing.then(|| rename.input().into_element());

        let is_hovered = *hovered.read();
        let trailing = rect()
            .width(Size::px(20.))
            .height(Size::px(20.))
            .horizontal()
            .cross_align(Alignment::Center)
            .spacing(2.)
            .maybe_child(
                self.progress
                    .filter(|_| !is_hovered)
                    .map(|report| TerminalProgress { report }),
            )
            .maybe_child(
                is_hovered.then(|| close_button(tab_id, radio, SvgViewer::new(lucide::x()))),
            );

        let separator_color = theme.read().color(ColorRole::Border);
        let open_menu: EventHandler<bool> = (move |from_down: bool| {
            let rename_title = custom_title.clone();
            let (in_group, path) = match station.peek().tab(tab_id) {
                Some(tab) => (
                    tab.group.is_some(),
                    tab.panels
                        .handle(tab.active_panel)
                        .and_then(|handle| handle.cwd())
                        .or_else(|| tab.worktree.clone()),
                ),
                None => (false, None),
            };
            let on_close = move || {
                radio.async_apply(AppAction::CloseTab { tab_id });
            };

            let on_new_group = move || {
                radio.async_apply(AppAction::CreateTabGroup { tab_id });
            };

            let on_rename = move || {
                rename.begin(rename_title.clone());
            };

            show_sidebar_menu(
                Menu::new()
                    .map(path, |el, path| el.child(copy_path_item(path)))
                    .child(menu_item(
                        SvgViewer::new(lucide::pencil()),
                        "Rename",
                        on_rename,
                    ))
                    .child(menu_separator(separator_color))
                    .maybe(in_group, |el| {
                        let on_remove_from_group = move || {
                            radio.async_apply(AppAction::SetTabGroup {
                                tab_id,
                                group: None,
                            });
                        };

                        el.child(menu_item(
                            SvgViewer::new(lucide::folder_minus()),
                            "Remove from group",
                            on_remove_from_group,
                        ))
                    })
                    .child(menu_item(
                        SvgViewer::new(lucide::folder_plus()),
                        "New group",
                        on_new_group,
                    ))
                    .child(menu_separator(separator_color))
                    .child(menu_item(SvgViewer::new(lucide::x()), "Close", on_close)),
                from_down,
            );
        })
        .into();
        let on_pointer_down = {
            let open_menu = open_menu.clone();
            move |event: Event<PointerEventData>| {
                if let PointerEventData::Mouse(mouse) = event.data()
                    && mouse.button == Some(MouseButton::Right)
                {
                    open_menu.call(true);
                }
            }
        };

        let on_press = move |_: Event<PressEventData>| {
            if !is_editing {
                router.push(Route::WorkspaceTab { tab_id });
            }
        };

        let button = Button::new()
            .flat()
            .width(Size::fill())
            .compact()
            .background(background)
            .color(text_color)
            .maybe(!self.collapsed, |el| el.on_pointer_down(on_pointer_down))
            .on_press(on_press)
            .ripple()
            .color((230, 230, 230))
            .maybe(self.collapsed, |el| {
                el.child(
                    rect().expanded().center().child(
                        label()
                            .text(format!("{}", self.index + 1))
                            .body()
                            .max_lines(1),
                    ),
                )
            })
            .maybe(!self.collapsed, |el| {
                el.child(
                    rect()
                        .width(Size::fill())
                        .padding((0., TRAILING_INSET, 0., 0.))
                        .child(
                            WorkspaceRow::new(
                                &self.title,
                                self.agent_icon.map_or_else(
                                    || self.program_icon.into_element(),
                                    |icon| icon.badge(15.).into_element(),
                                ),
                            )
                            .title_editor(title_editor)
                            .trailing(trailing),
                        ),
                )
            });

        let indent = if self.in_group && !self.collapsed {
            12.
        } else {
            0.
        };

        let on_long_press = move |_| open_menu.call(false);

        let on_pointer_over = move |_| hovered.set_if_modified(true);

        let on_pointer_out = move |_| hovered.set_if_modified(false);

        rect()
            .width(Size::fill())
            .height(Size::px(self.height))
            .padding((0., 0., 0., indent))
            .on_pointer_over(on_pointer_over)
            .on_pointer_out(on_pointer_out)
            .child(
                LongPress::new(on_long_press)
                    .enabled(!self.collapsed && !is_editing)
                    .child(button),
            )
    }

    fn render_key(&self) -> DiffKey {
        DiffKey::from(&self.tab_id)
    }
}
