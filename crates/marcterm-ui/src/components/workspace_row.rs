use std::time::Duration;

use freya::icons::lucide;
use freya::prelude::*;
use marcterm_projects::{DiffStats, PullRequestInfo, PullRequestStatus, Worktree};
use rio_vt::event::ProgressReport;

use crate::TerminalProgress;
use crate::state::Tab;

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
}

impl WorkspaceRow {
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
        }
    }

    pub fn for_tab(tab: &Tab) -> Self {
        Self::new(tab.display_title(), tab.program_icon())
            .age(Some(tab.last_output.elapsed()))
            .progress(tab.progress())
    }

    pub fn for_worktree(worktree: &Worktree, tab: Option<&Tab>) -> Self {
        let icon = if let Some(tab) = tab {
            tab.program_icon().into_element()
        } else {
            SvgViewer::new(if worktree.is_main {
                lucide::house()
            } else {
                lucide::git_branch()
            })
            .width(Size::px(14.))
            .height(Size::px(14.))
            .theme_stroke()
            .into_element()
        };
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

    pub fn format_age(elapsed: Duration) -> String {
        match elapsed.as_secs() {
            0..60 => "now".into(),
            seconds @ 60..3600 => format!("{}m", seconds / 60),
            seconds @ 3600..86400 => format!("{}h", seconds / 3600),
            seconds @ 86400..604800 => format!("{}d", seconds / 86400),
            seconds => format!("{}w", seconds / 604800),
        }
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
        let muted_color = self.muted_title.then(|| {
            *theme
                .read()
                .get_var::<Color>(ColorRole::TextPlaceholder.key())
        });

        let title = self.title_editor.unwrap_or_else(|| {
            if let Some(prefix) = self.title_prefix {
                paragraph()
                    .width(Size::flex(1.))
                    .max_lines(1)
                    .text_overflow(TextOverflow::Ellipsis)
                    .span(Span::new(self.title[..prefix].to_owned()).font_weight(FontWeight::BOLD))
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
                            .spacing(4.)
                            .child(title)
                            .map(self.pull_request, |el, pull_request| {
                                el.child(Self::pull_request_badge(pull_request))
                            })
                            .map(self.progress, |el, report| {
                                el.child(TerminalProgress { report })
                            })
                            .map(self.age.filter(|_| self.progress.is_none()), |el, age| {
                                el.child(
                                    label()
                                        .text(Self::format_age(age))
                                        .width(Size::px(30.))
                                        .text_align(TextAlign::Center)
                                        .caption()
                                        .color((130, 130, 130)),
                                )
                            })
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
                    }),
            )
    }
}
