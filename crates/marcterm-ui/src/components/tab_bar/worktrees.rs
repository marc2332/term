use std::time::Duration;

use freya::icons::lucide;
use freya::material_design::ButtonRippleExt;
use freya::prelude::*;
use freya::radio::*;
use rio_vt::event::ProgressReport;

use crate::ProgramIcon;
use marcterm_projects::{PullRequestInfo, PullRequestStatus, Worktree};

use crate::components::app::WorkspaceViewport;
use crate::components::tab_bar::menus::{project_menu, show_sidebar_menu, worktree_menu};
use crate::components::terminal_progress::TerminalProgress;
use crate::gestures::LongPress;
use crate::state::{AppAction, AppChannel, AppState, ProjectId, TabId};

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
        let mobile = use_hook(WorkspaceViewport::get).compact;
        let id = self.id;
        let filtering = self.filtering;
        let only_active = self.only_active;
        let mut radio = use_radio(AppChannel::Tabs);
        let mut hovered = use_state(|| false);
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
                .maybe(mobile || hovering, |el| {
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

        rect()
            .width(Size::fill())
            .on_pointer_over(move |_| hovered.set_if_modified(true))
            .on_pointer_out(move |_| hovered.set_if_modified(false))
            .child(
                LongPress::new(move |_| show_sidebar_menu(project_menu(radio, id), false))
                    .height(if mobile { Size::auto() } else { Size::px(28.) })
                    .child(
                        Button::new()
                            .flat()
                            .width(Size::fill())
                            .maybe(!mobile, |el| el.height(Size::px(28.)).compact())
                            .on_pointer_down(move |e: Event<PointerEventData>| {
                                if let PointerEventData::Mouse(mouse) = e.data()
                                    && mouse.button == Some(MouseButton::Right)
                                {
                                    show_sidebar_menu(project_menu(radio, id), true)
                                }
                            })
                            .on_press(move |_| {
                                let mut state = radio.write();
                                if let Some(project) = state.project_mut(id) {
                                    project.collapsed = !project.collapsed;
                                }
                            })
                            .color((200, 200, 200))
                            .child(content),
                    ),
            )
    }

    fn render_key(&self) -> DiffKey {
        DiffKey::from(&self.id.0)
    }
}

fn pull_request_badge(pull_request: &PullRequestInfo) -> impl IntoElement {
    let (background, color) = match pull_request.status {
        PullRequestStatus::Open => ((65, 80, 72), (160, 220, 175)),
        PullRequestStatus::Draft => ((72, 72, 78), (185, 185, 195)),
        PullRequestStatus::Merged => ((77, 62, 95), (200, 170, 230)),
        PullRequestStatus::Closed => ((88, 60, 62), (230, 165, 165)),
    };

    rect()
        .padding((2., 6.))
        .corner_radius(CornerRadius::new_all(10.))
        .background(background)
        .child(
            label()
                .text(format!("#{}", pull_request.number))
                .caption()
                .color(color),
        )
}

#[derive(PartialEq, Clone, Copy)]
pub(crate) struct OpenTab {
    pub(crate) id: TabId,
    pub(crate) index: usize,
    pub(crate) active: bool,
    pub(crate) program_icon: ProgramIcon,
    pub(crate) progress: Option<ProgressReport>,
}

#[derive(PartialEq, Clone)]
pub(crate) struct WorktreeRow {
    pub(crate) project_id: ProjectId,
    pub(crate) index: usize,
    pub(crate) is_main: bool,
    pub(crate) worktree: Worktree,
    pub(crate) tab: Option<OpenTab>,
    /// Time since the tab's last output, or since the last commit when asleep, like "1h".
    pub(crate) age: Option<String>,
    pub(crate) compact: bool,
    /// Member of a worktree group, indented under its header.
    pub(crate) in_group: bool,
}

impl WorktreeRow {
    pub(crate) fn desktop_height(&self) -> f32 {
        if !self.compact && self.worktree.diff.is_some_and(|diff| !diff.is_clean()) {
            44.
        } else {
            28.
        }
    }
}

/// Branch name with the leading segment in bold, like "feat" in "feat/lalala".
fn worktree_name_label(worktree: &Worktree) -> impl IntoElement {
    let name = &worktree.name;
    let prefix = worktree.branch_prefix();
    let at = if prefix.len() < name.len() {
        prefix.len()
    } else {
        0
    };
    paragraph()
        .width(Size::flex(1.))
        .max_lines(1)
        .text_overflow(TextOverflow::Ellipsis)
        .span(Span::new(name[..at].to_string()).font_weight(FontWeight::BOLD))
        .span(name[at..].to_string())
}

/// Compact elapsed time like "now", "5m", "1h", "3d" or "2w".
pub(crate) fn format_age(elapsed: Duration) -> String {
    let seconds = elapsed.as_secs();
    if seconds < 60 {
        "now".to_string()
    } else if seconds < 3600 {
        format!("{}m", seconds / 60)
    } else if seconds < 86400 {
        format!("{}h", seconds / 3600)
    } else if seconds < 604800 {
        format!("{}d", seconds / 86400)
    } else {
        format!("{}w", seconds / 604800)
    }
}

impl Component for WorktreeRow {
    fn render(&self) -> impl IntoElement {
        let mobile = use_hook(WorkspaceViewport::get).compact;
        let project_id = self.project_id;
        let worktree = self.worktree.clone();
        let tab = self.tab;
        let tab_id = tab.map(|t| t.id);
        let mut radio = use_radio(AppChannel::Tabs);

        let theme = use_theme();
        let is_open = tab.is_some();
        let is_active = tab.is_some_and(|t| t.active);

        let background: Color = if is_active {
            *theme.read().get_var::<Color>(ColorRole::Active.key())
        } else {
            Color::TRANSPARENT
        };
        let text_color: Color = if is_active {
            (230, 230, 230).into()
        } else if is_open {
            (170, 170, 170).into()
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
                Some(tab) => {
                    radio.write().switch_to_tab(tab.id);
                }
                None => radio.async_apply(AppAction::OpenWorktree {
                    project: project_id,
                    path: path.clone(),
                }),
            }
        };

        let open_menu: EventHandler<bool> = {
            let is_main = self.is_main;
            (move |from_down: bool| {
                show_sidebar_menu(
                    worktree_menu(radio, project_id, &worktree, is_main, tab_id),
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
            let diff = self.worktree.diff.filter(|d| !d.is_clean());

            let name_block = rect()
                .width(Size::flex(1.))
                .vertical()
                .main_align(Alignment::Center)
                .child(
                    rect()
                        .width(Size::fill())
                        .horizontal()
                        .content(Content::flex())
                        .cross_align(Alignment::Center)
                        .spacing(1.)
                        .child(worktree_name_label(&self.worktree))
                        .map(self.worktree.pull_request.as_ref(), |el, pull_request| {
                            el.child(pull_request_badge(pull_request))
                        })
                        .map(tab.and_then(|tab| tab.progress), |el, report| {
                            el.child(TerminalProgress { report })
                        })
                        .map(
                            self.age
                                .clone()
                                .filter(|_| tab.is_none_or(|tab| tab.progress.is_none())),
                            |el, age| {
                                el.child(
                                    label()
                                        .text(age)
                                        .width(Size::px(30.))
                                        .text_align(TextAlign::Center)
                                        .caption()
                                        .color((130, 130, 130)),
                                )
                            },
                        ),
                )
                .map(diff, |el, diff| {
                    el.child(
                        rect()
                            .width(Size::fill())
                            .horizontal()
                            .spacing(6.)
                            .child(
                                label()
                                    .text(format!("+{}", diff.added))
                                    .caption()
                                    .color((108, 203, 129)),
                            )
                            .child(
                                label()
                                    .text(format!("−{}", diff.removed))
                                    .caption()
                                    .color((240, 113, 120)),
                            ),
                    )
                });

            let leading = rect().width(Size::px(28.)).center().child(match tab {
                Some(tab) => tab.program_icon.into_element(),
                None => icon
                    .width(Size::px(14.))
                    .height(Size::px(14.))
                    .into_element(),
            });

            rect()
                .width(Size::fill())
                .horizontal()
                .theme_font_size(TextRole::Control)
                .content(Content::flex())
                .cross_align(Alignment::Center)
                .spacing(6.)
                .child(leading)
                .child(name_block)
        };

        let indent = if self.in_group && !self.compact {
            12.
        } else {
            0.
        };

        rect()
            .width(Size::fill())
            .padding((0., 0., 0., indent))
            .child(
                LongPress::new({
                    let open_menu = open_menu.clone();
                    move |_| open_menu.call(false)
                })
                .maybe(mobile, |el| el.height(Size::auto()))
                .child(
                    Button::new()
                        .width(Size::fill())
                        .flat()
                        .maybe(!mobile, |el| {
                            el.height(Size::px(self.desktop_height())).compact()
                        })
                        .background(background)
                        .color(text_color)
                        .on_pointer_down(move |event: Event<PointerEventData>| {
                            if let PointerEventData::Mouse(mouse) = event.data()
                                && mouse.button == Some(MouseButton::Right)
                            {
                                open_menu.call(true);
                            }
                        })
                        .on_press(on_press)
                        .ripple()
                        .color((230, 230, 230))
                        .child(content),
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

        let mobile = use_hook(WorkspaceViewport::get).compact;
        rect()
            .width(Size::fill())
            .maybe(!mobile, |el| el.height(Size::px(34.)))
            .child(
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
