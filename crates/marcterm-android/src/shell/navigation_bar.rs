use freya::animation::{AnimNum, Ease, Function, use_animation_transition};
use freya::icons::lucide;
use freya::prelude::*;
use marcterm_ui::RoundedRippleExt;

use crate::shell::routes::Route;

#[derive(Clone, Copy, PartialEq)]
pub(super) enum NavDestination {
    Devices,
    Sessions,
    Session,
    Settings,
}

impl NavDestination {
    pub(super) fn route(self) -> Route {
        match self {
            Self::Devices => Route::Devices,
            Self::Sessions => Route::Sessions,
            Self::Session => Route::Session,
            Self::Settings => Route::Settings,
        }
    }

    pub(super) fn label(self) -> &'static str {
        match self {
            Self::Devices => "Devices",
            Self::Sessions => "Sessions",
            Self::Session => "Session",
            Self::Settings => "Settings",
        }
    }

    fn icon(self) -> Bytes {
        match self {
            Self::Devices => lucide::laptop(),
            Self::Sessions => lucide::history(),
            Self::Session => lucide::list_tree(),
            Self::Settings => lucide::settings(),
        }
    }
}

#[derive(PartialEq)]
pub(super) struct NavigationBar {
    pub destinations: &'static [NavDestination],
    pub active: NavDestination,
    pub on_select: EventHandler<NavDestination>,
}

impl Component for NavigationBar {
    fn render(&self) -> impl IntoElement {
        let theme = use_theme();
        let theme = theme.read();

        rect()
            .width(Size::fill())
            .padding(8.)
            .background(*theme.get_var::<Color>(ColorRole::SurfaceTertiary.key()))
            .horizontal()
            .content(Content::flex())
            .spacing(4.)
            .a11y_alt("Bottom navigation")
            .children(self.destinations.iter().map(|&destination| NavItem {
                destination,
                selected: self.active == destination,
                on_select: self.on_select.clone(),
            }))
    }
}

#[derive(PartialEq)]
struct NavItem {
    destination: NavDestination,
    selected: bool,
    on_select: EventHandler<NavDestination>,
}

impl Component for NavItem {
    fn render_key(&self) -> DiffKey {
        DiffKey::from(&self.destination.label())
    }

    fn render(&self) -> impl IntoElement {
        let selection = use_animation_transition(self.selected, |from: bool, to| {
            AnimNum::new(if from { 1. } else { 0. }, if to { 1. } else { 0. })
                .time(180)
                .function(Function::Cubic)
                .ease(Ease::Out)
        });
        let progress = selection.read().value();
        let theme = use_theme();
        let theme = theme.read();
        let accent = *theme.get_var::<Color>("marcterm.navigation_accent");
        let color = if self.selected {
            accent
        } else {
            *theme.get_var::<Color>(ColorRole::TextSecondary.key())
        };
        let destination = self.destination;
        let on_select = self.on_select.clone();

        let on_press = move |_| on_select.call(destination);

        let button = Button::new()
            .flat()
            .rounded_full()
            .width(Size::fill())
            .height(Size::px(56.))
            .padding(0.)
            .on_press(on_press)
            .rounded_ripple()
            .child(
                rect()
                    .expanded()
                    .center()
                    .spacing(3.)
                    .child(
                        rect()
                            .width(Size::px(32. + 24. * progress))
                            .height(Size::px(28.))
                            .center()
                            .corner_radius(14.)
                            .background(accent.with_af32(0.18 * progress))
                            .child(
                                SvgViewer::new(destination.icon())
                                    .width(Size::px(20.))
                                    .height(Size::px(20.))
                                    .stroke(color),
                            ),
                    )
                    .child(
                        label()
                            .text(destination.label())
                            .caption()
                            .color(color)
                            .max_lines(1),
                    ),
            );

        rect().width(Size::flex(1.)).center().child(
            rect()
                .width(Size::fill())
                .max_width(Size::px(96.))
                .child(button),
        )
    }
}
