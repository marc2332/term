use std::time::Duration;

use freya::icons::lucide;
use freya::prelude::*;
use marcterm_projects::{DiffStats, PullRequestInfo, PullRequestStatus, Worktree};
use marcterm_protocol::AgentCatalog;
use rio_vt::event::ProgressReport;

use crate::state::Tab;
use crate::{BotIcon, TerminalProgress};

/// Shared row content. The shell supplies the button, selection styling, and gestures.
#[derive(PartialEq, Clone)]
pub struct WorkspaceRow {
    title: String,
    title_prefix: Option<usize>,
    muted_title: bool,
    title_editor: Option<Element>,
    icon: Element,
    age: Option<Duration>,
    diff: Option<DiffStats>,
    pull_request: Option<PullRequestInfo>,
    progress: Option<ProgressReport>,
    trailing: Option<Element>,
    desktop_worktree: bool,
}

impl WorkspaceRow {
    pub const WORKTREE_TITLE_SIZE: f32 = 13.;

    pub fn new(title: impl Into<String>, icon: impl IntoElement) -> Self {
        Self {
            title: title.into(),
            title_prefix: None,
            muted_title: false,
            title_editor: None,
            icon: icon.into_element(),
            age: None,
            diff: None,
            pull_request: None,
            progress: None,
            trailing: None,
            desktop_worktree: false,
        }
    }

    pub fn for_tab(tab: &Tab, catalog: Option<&AgentCatalog>) -> Self {
        let icon = tab
            .panels
            .agent()
            .filter(|agent| !agent.is_profile_bot())
            .and_then(|agent| BotIcon::for_agent(agent, catalog))
            .map_or_else(
                || tab.program_icon().into_element(),
                |icon| icon.badge(15.).into_element(),
            );
        Self::new(tab.display_title_with_catalog(catalog), icon)
            .age(Some(tab.last_output.elapsed()))
            .progress(tab.progress())
    }

    pub fn for_worktree(worktree: &Worktree, tab: Option<&Tab>) -> Self {
        let open = tab.is_some();
        let icon = SvgViewer::new(if open {
            lucide::folder_git_2()
        } else if worktree.is_main {
            lucide::house()
        } else {
            lucide::git_branch()
        })
        .width(Size::px(14.))
        .height(Size::px(14.))
        .theme_stroke()
        .maybe(open, |icon| icon.a11y_alt("Git worktree"));
        let mut row = Self::new(&worktree.name, icon)
            .age(tab.map_or_else(
                || worktree.last_commit.and_then(|time| time.elapsed().ok()),
                |tab| Some(tab.last_output.elapsed()),
            ))
            .progress(tab.and_then(Tab::progress))
            .diff(worktree.diff)
            .pull_request(worktree.pull_request.clone());
        row.muted_title = tab.is_none();
        let prefix = worktree.branch_prefix().len();
        row.title_prefix = Some(if prefix < worktree.name.len() {
            prefix
        } else {
            0
        });
        row
    }

    pub fn for_desktop_worktree(worktree: &Worktree, tab: Option<&Tab>) -> Self {
        let mut row = Self::for_worktree(worktree, tab).progress(None);
        row.age = worktree.last_commit.and_then(|time| time.elapsed().ok());
        row.desktop_worktree = true;
        row
    }

    pub fn for_branch(name: &str, icon: impl IntoElement) -> Self {
        let mut row = Self::new(name, icon);
        row.title_prefix = Some(0);
        row
    }

    pub fn age(mut self, age: Option<Duration>) -> Self {
        self.age = age;
        self
    }

    pub fn progress(mut self, progress: Option<ProgressReport>) -> Self {
        self.progress = progress;
        self
    }

    pub fn diff(mut self, diff: Option<DiffStats>) -> Self {
        self.diff = diff.filter(|diff| !diff.is_clean());
        self
    }

    pub fn pull_request(mut self, pull_request: Option<PullRequestInfo>) -> Self {
        self.pull_request = pull_request;
        self
    }

    pub fn title_editor(mut self, editor: Option<Element>) -> Self {
        self.title_editor = editor;
        self
    }

    pub fn trailing(mut self, element: impl IntoElement) -> Self {
        self.trailing = Some(element.into_element());
        self
    }

    fn format_age(elapsed: Duration) -> String {
        match elapsed.as_secs() {
            0..60 => "now".into(),
            seconds @ 60..3600 => format!("{}m", seconds / 60),
            seconds @ 3600..86400 => format!("{}h", seconds / 3600),
            seconds @ 86400..604800 => format!("{}d", seconds / 86400),
            seconds => format!("{}w", seconds / 604800),
        }
    }

    fn desktop_metadata(&self, width: f32, scale: f32) -> Rect {
        let age = self.age.map(Self::format_age);
        let diff = self.diff;
        let pull_request = self.pull_request.clone();
        let details = [
            diff.map(|diff| format!("+{} / −{}", diff.added, diff.removed)),
            age.as_ref().map(|age| format!("Last commit: {age}")),
            pull_request.as_ref().map(|pull_request| {
                format!("PR #{} {:?}", pull_request.number, pull_request.status)
            }),
        ]
        .into_iter()
        .flatten()
        .collect::<Vec<_>>()
        .join(", ");
        let metrics = width / scale;
        let show_age = metrics >= 145.;
        let show_pr = metrics >= 192.;
        let muted = (130, 130, 130);
        let metadata = rect()
            .horizontal()
            .cross_align(Alignment::Center)
            .spacing(2.)
            .maybe(show_pr, |row| {
                row.maybe_child(pull_request.map(Self::pull_request_badge))
            })
            .maybe(show_age, |row| {
                row.maybe_child(age.map(|age| {
                    label()
                        .text(age)
                        .font_size(11. * scale)
                        .width(Size::px(22. * scale))
                        .text_align(TextAlign::End)
                        .color(muted)
                }))
            });
        rect().maybe(!details.is_empty(), |row| {
            row.a11y_alt(details).child(metadata)
        })
    }

    fn pull_request_badge(pull_request: PullRequestInfo) -> impl IntoElement {
        let (background, color) = match pull_request.status {
            PullRequestStatus::Open => ((65, 80, 72), (160, 220, 175)),
            PullRequestStatus::Draft => ((72, 72, 78), (185, 185, 195)),
            PullRequestStatus::Merged => ((77, 62, 95), (200, 170, 230)),
            PullRequestStatus::Closed => ((88, 60, 62), (230, 165, 165)),
        };

        rect()
            .padding((2., 6.))
            .corner_radius(10.)
            .background(background)
            .child(
                label()
                    .text(format!("#{}", pull_request.number))
                    .caption()
                    .color(color),
            )
    }
}

impl ComponentOwned for WorkspaceRow {
    fn render(self) -> impl IntoElement {
        let theme = use_theme();
        let mut width = use_state(|| 0.);
        let desktop_worktree = self.desktop_worktree;
        let desktop_metadata = desktop_worktree.then(|| {
            let scale = *theme.read().get_var::<f32>(TextRole::Caption.key()) / 12.;
            self.desktop_metadata(width(), scale.max(0.5))
        });
        let on_sized =
            move |event: Event<SizedEventData>| width.set_if_modified(event.area.width());
        let muted_color = self.muted_title.then(|| {
            theme.read().color(if desktop_worktree {
                ColorRole::TextSecondary
            } else {
                ColorRole::TextPlaceholder
            })
        });

        let title = self.title_editor.unwrap_or_else(|| {
            if let Some(prefix) = self.title_prefix {
                let mut prefix_span =
                    Span::new(self.title[..prefix].to_owned()).font_weight(FontWeight::BOLD);
                if desktop_worktree {
                    prefix_span = prefix_span.color(theme.read().color(ColorRole::TextPlaceholder));
                }

                paragraph()
                    .font_size(Self::WORKTREE_TITLE_SIZE)
                    .width(Size::flex(1.))
                    .max_lines(1)
                    .text_overflow(TextOverflow::Ellipsis)
                    .span(prefix_span)
                    .span(self.title[prefix..].to_owned())
                    .map(muted_color, |el, color| el.color(color))
                    .into_element()
            } else {
                label()
                    .text(self.title)
                    .width(Size::flex(1.))
                    .max_lines(1)
                    .text_overflow(TextOverflow::Ellipsis)
                    .into_element()
            }
        });

        rect()
            .width(Size::fill())
            .horizontal()
            .theme_font_size(TextRole::Control)
            .content(Content::flex())
            .cross_align(Alignment::Center)
            .spacing(6.)
            .maybe(desktop_worktree, |row| row.on_sized(on_sized))
            .child(rect().width(Size::px(28.)).center().child(self.icon))
            .child(
                rect()
                    .width(Size::flex(1.))
                    .child(
                        rect()
                            .width(Size::fill())
                            .horizontal()
                            .content(Content::flex())
                            .cross_align(Alignment::Center)
                            .spacing(if desktop_worktree { 2. } else { 4. })
                            .child(title)
                            .maybe_child(desktop_metadata)
                            .map(
                                self.pull_request.filter(|_| !desktop_worktree),
                                |el, pull_request| el.child(Self::pull_request_badge(pull_request)),
                            )
                            .map(self.progress, |el, report| {
                                el.child(TerminalProgress { report })
                            })
                            .map(
                                self.age
                                    .filter(|_| !desktop_worktree && self.progress.is_none()),
                                |el, age| {
                                    el.child(
                                        label()
                                            .text(Self::format_age(age))
                                            .width(Size::px(30.))
                                            .text_align(TextAlign::Center)
                                            .caption()
                                            .color((130, 130, 130)),
                                    )
                                },
                            )
                            .maybe_child(self.trailing),
                    )
                    .map(self.diff, |el, diff| {
                        el.child(
                            rect()
                                .width(Size::fill())
                                .horizontal()
                                .content(Content::flex())
                                .cross_align(Alignment::Center)
                                .spacing(6.)
                                .maybe(!desktop_worktree || diff.added > 0, |row| {
                                    row.child(
                                        label()
                                            .text(format!("+{}", diff.added))
                                            .caption()
                                            .color((108, 203, 129)),
                                    )
                                })
                                .maybe(!desktop_worktree || diff.removed > 0, |row| {
                                    row.child(
                                        label()
                                            .text(format!("−{}", diff.removed))
                                            .caption()
                                            .color((240, 113, 120)),
                                    )
                                }),
                        )
                    }),
            )
    }
}
