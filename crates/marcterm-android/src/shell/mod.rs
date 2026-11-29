mod add_project;
mod entry;
mod navigation_bar;
mod panel;
mod routes;
mod session_tree;
mod sessions;
mod settings;
mod terminal;
mod terminal_controls;
mod top_bar;

use std::path::PathBuf;

use freya::prelude::*;
use freya::router::*;
use freya_page::PageTransition;
use marcterm_ui::remote::{ClientContext, ClientRuntime};
use marcterm_ui::workspace::ServerWorkspace;
use marcterm_ui::{AppBackdrop, AppTheme};

use navigation_bar::{NavDestination, NavigationBar};
use routes::Route;

#[derive(Clone, Copy)]
struct ShellEnvironment(State<AndroidEnvironment>);

impl ShellEnvironment {
    fn get() -> Self {
        consume_context()
    }
}

fn action_content(icon: Bytes, text: &'static str) -> Rect {
    rect()
        .horizontal()
        .cross_align(Alignment::Center)
        .spacing(6.)
        .child(
            SvgViewer::new(icon)
                .width(Size::px(18.))
                .height(Size::px(18.))
                .theme_stroke(),
        )
        .child(text)
}

#[derive(Clone)]
pub struct KeyboardControl(pub EventHandler<()>);

impl KeyboardControl {
    pub fn get() -> Option<Self> {
        try_consume_context()
    }
}

/// System events and logical pixel insets. Preview and headless callers can supply these without JNI.
#[derive(Clone)]
pub struct AndroidEnvironment {
    pub keyboard_height: Readable<f32>,
    pub safe_area: Readable<Gaps>,
    pub back_requests: Option<async_channel::Receiver<()>>,
}

impl PartialEq for AndroidEnvironment {
    fn eq(&self, other: &Self) -> bool {
        self.keyboard_height == other.keyboard_height
            && self.safe_area == other.safe_area
            && match (&self.back_requests, &other.back_requests) {
                (Some(left), Some(right)) => left.same_channel(right),
                (None, None) => true,
                _ => false,
            }
    }
}

impl Default for AndroidEnvironment {
    fn default() -> Self {
        Self {
            keyboard_height: 0_f32.into(),
            safe_area: Gaps::new_all(0.).into(),
            back_requests: None,
        }
    }
}

#[derive(Clone, PartialEq)]
pub struct AndroidShell {
    pub profile_path: PathBuf,
    pub environment: AndroidEnvironment,
}

impl Component for AndroidShell {
    fn render(&self) -> impl IntoElement {
        use_init_theme(AppTheme::touch);
        let environment = use_reactive(&self.environment);
        use_provide_context(move || ShellEnvironment(environment));
        ClientRuntime {
            profile_path: self.profile_path.clone(),
            only_active_worktrees_by_default: true,
            child: Router::<Route>::new(RouterConfig::default).into_element(),
        }
    }
}

#[derive(PartialEq)]
struct ClientView;

impl Component for ClientView {
    fn render(&self) -> impl IntoElement {
        let environment = use_hook(ShellEnvironment::get).0;
        let route = use_route::<Route>();
        let client = use_hook(ClientContext::get);
        let environment = environment.read();
        use_hook(|| {
            if let Some(back_requests) = environment.back_requests.clone() {
                let router = RouterContext::get();
                spawn(async move {
                    while back_requests.recv().await.is_ok() {
                        router.go_back();
                    }
                });
            }
        });

        let model = client.read();
        let workspace = model.current().and_then(|device| device.workspace.clone());
        let connected = model
            .current()
            .is_some_and(|device| device.connection.is_some());
        let keyboard_height = *environment.keyboard_height.read();
        let insets = *environment.safe_area.read();
        let theme = use_theme();
        let bar_background = *theme
            .read()
            .get_var::<Color>(ColorRole::SurfaceTertiary.key());
        let active = route.destination();
        let destinations: &'static [_] = if workspace.is_some()
            && (route.workspace() || active == Some(NavDestination::Settings))
        {
            &[NavDestination::Session, NavDestination::Settings]
        } else if connected {
            &[
                NavDestination::Devices,
                NavDestination::Sessions,
                NavDestination::Settings,
            ]
        } else {
            &[NavDestination::Devices, NavDestination::Settings]
        };
        let outlet = PageTransition::new(Outlet::<Route>::new())
            .key(route.to_string())
            .into_element();
        let on_select = move |destination: NavDestination| {
            if active == Some(destination) {
                return;
            }
            let router = RouterContext::get();
            let target = destination.route();

            if target == Route::Settings {
                router.push(target);
            } else if active == Some(NavDestination::Settings) {
                while router.current::<Route>().destination() == Some(NavDestination::Settings)
                    && router.can_go_back()
                {
                    router.go_back();
                }
                if router.current::<Route>().destination() != Some(destination) {
                    router.replace(target);
                }
            } else if target == Route::Devices && router.can_go_back() {
                router.go_back();
            } else if route == Route::Devices {
                router.push(target);
            } else {
                router.replace(target);
            }
        };
        let content = match workspace {
            Some(workspace) => ServerWorkspace {
                workspace,
                child: outlet,
            }
            .into_element(),
            None => outlet,
        };

        rect()
            .expanded()
            .theme_color()
            .child(AppBackdrop)
            .maybe(insets.top() > 0., |el| {
                el.child(
                    rect()
                        .width(Size::fill())
                        .height(Size::px(insets.top()))
                        .position(Position::new_absolute().top(0.).left(0.))
                        .interactive(false)
                        .background(bar_background),
                )
            })
            .maybe(
                insets.bottom() > 0. && keyboard_height <= insets.bottom(),
                |el| {
                    el.child(
                        rect()
                            .width(Size::fill())
                            .height(Size::px(insets.bottom()))
                            .position(Position::new_absolute().bottom(0.).left(0.))
                            .interactive(false)
                            .background(bar_background),
                    )
                },
            )
            .child(
                rect()
                    .key("client-shell")
                    .expanded()
                    .vertical()
                    .content(Content::flex())
                    .padding(Gaps::new(
                        insets.top(),
                        insets.right(),
                        insets.bottom().max(keyboard_height),
                        insets.left(),
                    ))
                    .map(model.error.clone(), |el, error| {
                        el.child(rect().padding(10.).background((90, 35, 35)).child(error))
                    })
                    .child(
                        rect()
                            .width(Size::fill())
                            .height(Size::flex(1.))
                            .overflow(Overflow::Clip)
                            .child(content),
                    )
                    .child(
                        rect()
                            .layer(Layer::OverlayLevel(3))
                            .child(ContextMenuViewer::new()),
                    )
                    .map(active, |el, active| {
                        el.child(NavigationBar {
                            destinations,
                            active,
                            on_select: on_select.into(),
                        })
                    }),
            )
    }
}
