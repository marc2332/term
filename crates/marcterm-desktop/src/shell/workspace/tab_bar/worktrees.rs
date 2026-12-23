use freya::icons::lucide;
use freya::material_design::RippleExt;
use freya::prelude::*;
use freya::radio::*;
use freya::router::RouterContext;
use freya_gestures::LongPress;
use marcterm_projects::Worktree;
use marcterm_ui::WorkspaceRow;

use crate::shell::routes::Route;
use crate::shell::workspace::tab_bar::menus::{project_menu, show_sidebar_menu, worktree_menu};
use marcterm_ui::state::{AppAction, AppChannel, AppState, ProjectId, TabId};

fn header_action(
    icon: SvgViewer,
    tooltip: &'static str,
    on_press: impl FnMut(Event<PressEventData>) + 'static,
) -> impl IntoElement {
    TooltipContainer::new(Tooltip::new_text(tooltip))
        .position(AttachedPosition::Top)
        .child(
            Button::new()
                .flat()
                .width(Size::px(20.))
                .height(Size::px(20.))
                .compact()
                .rounded_full()
                .on_press(on_press)
                .ripple()
                .child(
                    icon.width(Size::px(14.))
                        .height(Size::px(14.))
                        .stroke((150, 150, 150))
                        .a11y_alt(tooltip),
                ),
        )
}

#[derive(PartialEq, Clone)]
pub(crate) struct ProjectHeader {
    pub(crate) id: ProjectId,
    pub(crate) name: String,
    pub(crate) collapsed: bool,
    pub(crate) filtering: bool,
    pub(crate) only_active: bool,
    pub(crate) compact: bool,
}

impl Component for ProjectHeader {
    fn render(&self) -> impl IntoElement {
        let id = self.id;
        let filtering = self.filtering;
        let only_active = self.only_active;
        let mut radio = use_radio(AppChannel::Tabs);
        let mut hovered = use_state(|| false);
        let theme = use_theme();
        let hovering = *hovered.read();

        let chevron = if self.collapsed {
            lucide::chevron_right()
        } else {
            lucide::chevron_down()
        };

        let content = if self.compact {
            rect().expanded().center().child(
                SvgViewer::new(chevron)
                    .width(Size::px(14.))
                    .height(Size::px(14.))
                    .stroke((150, 150, 150)),
            )
        } else {
            rect()
                .width(Size::fill())
                .horizontal()
                .content(Content::flex())
                .cross_align(Alignment::Center)
                .spacing(6.)
                .child(
                    SvgViewer::new(chevron)
                        .width(Size::px(14.))
                        .height(Size::px(14.))
                        .stroke((150, 150, 150)),
                )
                .child(
                    SvgViewer::new(lucide::folder_git_2())
                        .width(Size::px(14.))
                        .height(Size::px(14.))
                        .stroke((150, 150, 150)),
                )
                .child(
                    label()
                        .text(self.name.clone())
                        .width(Size::flex(1.))
                        .max_lines(1)
                        .text_overflow(TextOverflow::Ellipsis),
                )
                .maybe(hovering, |el| {
                    el.child({
                        let (icon, tooltip) = if filtering {
                            (lucide::search_x(), "Stop filtering worktrees")
                        } else {
                            (lucide::search(), "Filter worktrees")
                        };
                        header_action(SvgViewer::new(icon), tooltip, move |e| {
                            e.stop_propagation();
                            AppAction::ToggleWorktreeFiltering { project: id }.dispatch(radio);
                        })
                    })
                    .child(header_action(
                        SvgViewer::new(lucide::circle_plus()),
                        "New tab",
                        move |e| {
                            e.stop_propagation();
                            radio.async_apply(AppAction::OpenPlainTab { project: Some(id) });
                        },
                    ))
                    .maybe(!filtering, |element| {
                        let (icon, tooltip) = if only_active {
                            (lucide::list(), "Show all worktrees")
                        } else {
                            (lucide::activity(), "Show only active worktrees")
                        };
                        element.child(header_action(SvgViewer::new(icon), tooltip, move |e| {
                            e.stop_propagation();
                            radio.write().toggle_only_active_worktrees(id);
                        }))
                    })
                })
        };

        let open_menu = move |from_down| {
            let separator_color = theme.peek().color(ColorRole::Border);

            show_sidebar_menu(project_menu(radio, id, separator_color), from_down);
        };

        let on_pointer_down = move |e: Event<PointerEventData>| {
            if let PointerEventData::Mouse(mouse) = e.data()
                && mouse.button == Some(MouseButton::Right)
            {
                open_menu(true);
            }
        };

        let on_press = move |_| radio.write().toggle_project_collapsed(id);

        let on_long_press = move |_| open_menu(false);

        let on_pointer_over = move |_| hovered.set_if_modified(true);

        let on_pointer_out = move |_| hovered.set_if_modified(false);

        rect()
            .width(Size::fill())
            .on_pointer_over(on_pointer_over)
            .on_pointer_out(on_pointer_out)
            .child(
                LongPress::new(on_long_press).height(Size::px(28.)).child(
                    Button::new()
                        .flat()
                        .width(Size::fill())
                        .height(Size::px(28.))
                        .compact()
                        .on_pointer_down(on_pointer_down)
                        .on_press(on_press)
                        .color((200, 200, 200))
                        .child(content),
                ),
            )
    }

    fn render_key(&self) -> DiffKey {
        DiffKey::from(&self.id.0)
    }
}

#[derive(PartialEq, Clone, Copy)]
pub(crate) struct OpenTab {
    pub(crate) id: TabId,
    pub(crate) index: usize,
    pub(crate) active: bool,
}

#[derive(PartialEq, Clone)]
pub(crate) struct WorktreeRow {
    pub(crate) project_id: ProjectId,
    pub(crate) index: usize,
    pub(crate) is_main: bool,
    pub(crate) worktree: Worktree,
    pub(crate) tab: Option<OpenTab>,
    pub(crate) content: WorkspaceRow,
    pub(crate) compact: bool,
    /// Member of a worktree group, indented under its header.
    pub(crate) in_group: bool,
}

impl WorktreeRow {
    pub(super) fn sidebar_content(content: WorkspaceRow) -> Rect {
        rect()
            .width(Size::fill())
            .padding((0., 0., 0., 6.))
            .child(content)
    }

    pub(crate) fn desktop_height(&self) -> f32 {
        if !self.compact && self.worktree.diff.is_some_and(|diff| !diff.is_clean()) {
            44.
        } else {
            28.
        }
    }
}

impl Component for WorktreeRow {
    fn render(&self) -> impl IntoElement {
        let project_id = self.project_id;
        let worktree = self.worktree.clone();
        let tab = self.tab;
        let tab_id = tab.map(|t| t.id);
        let mut radio = use_radio(AppChannel::Tabs);
        let router = use_hook(RouterContext::get);

        let theme = use_theme();
        let is_open = tab.is_some();
        let is_active = tab.is_some_and(|t| t.active);

        let background: Color = if is_active {
            theme.read().color(ColorRole::Active)
        } else {
            Color::TRANSPARENT
        };
        let text_color: Color = if is_active {
            Color::WHITE
        } else if is_open {
            theme.read().color(ColorRole::TextPrimary)
        } else {
            (110, 110, 110).into()
        };
        let icon = if self.is_main {
            SvgViewer::new(lucide::house()).stroke(text_color)
        } else {
            SvgViewer::new(lucide::git_branch()).stroke(text_color)
        };

        let on_press = {
            let path = worktree.path.clone();
            move |_: Event<PressEventData>| match tab {
                Some(tab) => router.push(Route::WorkspaceTab { tab_id: tab.id }),
                None => radio.async_apply(AppAction::OpenWorktree {
                    project: project_id,
                    path: path.clone(),
                }),
            }
        };

        let open_menu: EventHandler<bool> = {
            let is_main = self.is_main;
            (move |from_down: bool| {
                let separator_color = theme.peek().color(ColorRole::Border);

                show_sidebar_menu(
                    worktree_menu(
                        radio,
                        project_id,
                        &worktree,
                        is_main,
                        tab_id,
                        separator_color,
                    ),
                    from_down,
                )
            })
            .into()
        };

        let content = if self.compact {
            rect().expanded().center().child(match tab {
                Some(tab) => label()
                    .text(format!("{}", tab.index + 1))
                    .body()
                    .max_lines(1)
                    .into_element(),
                None => icon
                    .width(Size::px(14.))
                    .height(Size::px(14.))
                    .into_element(),
            })
        } else {
            Self::sidebar_content(self.content.clone())
        };

        let indent = if self.in_group && !self.compact {
            12.
        } else {
            0.
        };

        let touch_menu = open_menu.clone();
        let on_pointer_down = move |event: Event<PointerEventData>| {
            if let PointerEventData::Mouse(mouse) = event.data()
                && mouse.button == Some(MouseButton::Right)
            {
                open_menu.call(true);
            }
        };

        let on_long_press = move |_| touch_menu.call(false);

        rect()
            .width(Size::fill())
            .padding((0., 0., 0., indent))
            .child(
                LongPress::new(on_long_press).child(
                    Button::new()
                        .width(Size::fill())
                        .flat()
                        .height(Size::px(self.desktop_height()))
                        .compact()
                        .background(background)
                        .color(text_color)
                        .on_pointer_down(on_pointer_down)
                        .on_press(on_press)
                        .ripple()
                        .color((230, 230, 230))
                        .child(content.maybe(!is_open, |el| el.opacity(0.8))),
                ),
            )
    }

    fn render_key(&self) -> DiffKey {
        DiffKey::from(&self.worktree.path)
    }
}

/// Search existing worktrees and branch-only rows from the project header.
#[derive(PartialEq, Clone)]
pub(crate) struct WorktreeFilterRow {
    pub(crate) project_id: ProjectId,
}

impl Component for WorktreeFilterRow {
    fn render(&self) -> impl IntoElement {
        let radio = use_radio(AppChannel::Tabs);
        let id = self.project_id;
        let value = radio
            .slice_mut_current(move |state: &mut AppState| {
                state.worktree_filters.entry(id).or_default()
            })
            .into_writable();

        rect().width(Size::fill()).height(Size::px(34.)).child(
            Input::new(value)
                .flat()
                .width(Size::fill())
                .placeholder("Filter worktrees and branches")
                .auto_focus(true)
                .background(Color::TRANSPARENT)
                .focus_background(Color::TRANSPARENT)
                .border_fill(Color::TRANSPARENT)
                .focus_border_fill(Color::TRANSPARENT)
                .compact()
                .leading(
                    rect().width(Size::px(36.)).center().child(
                        SvgViewer::new(lucide::search())
                            .width(Size::px(14.))
                            .height(Size::px(14.))
                            .stroke((110, 110, 110)),
                    ),
                ),
        )
    }

    fn render_key(&self) -> DiffKey {
        DiffKey::from(&("worktree-filter", self.project_id.0))
    }
}
