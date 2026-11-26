use std::rc::Rc;
use std::time::{SystemTime, UNIX_EPOCH};

use freya::icons::lucide;
use freya::prelude::*;
use marcterm_client::{Connection, WorkspaceSessionInfo};

use crate::components::tab_bar::{menu_item, menu_separator, use_rename};
use crate::components::welcome::welcome_button;
use crate::gestures::LongPress;
use crate::remote::{ClientContext, DevicePicker};
use crate::state::{AppAction, WorkspaceClient};
use crate::workspace::WorkspaceContext;

impl ClientContext {
    pub fn leave_session(mut self) {
        let (id, workspace) = {
            let mut model = self.0.write();
            let Some(id) = model.selected.clone() else {
                return;
            };
            let Some(device) = model.device_mut(&id) else {
                return;
            };
            device.generation += 1;
            (id, device.workspace.take())
        };
        if let Some(workspace) = workspace {
            workspace.disconnect();
        }
        self.refresh(id);
    }

    fn session_connection(self, device_id: &str) -> Result<Connection, String> {
        self.0
            .peek()
            .device(device_id)
            .and_then(|device| device.connection.clone())
            .ok_or_else(|| "Server disconnected".into())
    }

    async fn open_session(
        mut self,
        id: String,
        session_id: &str,
    ) -> Result<Option<Rc<WorkspaceContext>>, String> {
        let (connection, generation) = {
            let mut model = self.0.write();
            if model.selected.as_ref() != Some(&id) || model.home {
                return Ok(None);
            }
            let device = model.device_mut(&id).ok_or("Server unavailable")?;
            let connection = device.connection.clone().ok_or("Server disconnected")?;
            device.generation += 1;
            (connection, device.generation)
        };
        let scoped = connection.for_workspace_session(session_id)?;
        let files = scoped.workspace_files().await?;
        let mut model = self.0.write();
        if model.selected.as_ref() != Some(&id) || model.home {
            return Ok(None);
        }
        let Some(device) = model.device_mut(&id).filter(|device| {
            device.generation == generation && device.connection.as_ref() == Some(&connection)
        }) else {
            return Ok(None);
        };
        let workspace = WorkspaceContext::new(scoped, files);
        if let Some(previous) = device.workspace.replace(workspace.clone()) {
            previous.disconnect();
        }
        Ok(Some(workspace))
    }

    async fn new_session(self, id: String) -> Result<(), String> {
        let connection = self.session_connection(&id)?;
        let session = connection
            .create_workspace_session("Unnamed session")
            .await?;
        let result = self.open_session(id.clone(), &session.id).await;
        self.refresh(id);
        if let Some(workspace) = result? {
            WorkspaceClient::start(workspace.station, workspace.backend.clone());
            workspace
                .backend
                .dispatch(AppAction::OpenPlainTab { project: None });
        }
        Ok(())
    }

    async fn rename_session(
        self,
        device_id: String,
        session_id: &str,
        name: &str,
    ) -> Result<(), String> {
        let connection = self.session_connection(&device_id)?;
        connection
            .rename_workspace_session(session_id, name)
            .await?;
        self.refresh(device_id);
        Ok(())
    }

    async fn remove_session(self, device_id: String, session_id: &str) -> Result<(), String> {
        self.session_connection(&device_id)?
            .remove_workspace_session(session_id)
            .await?;
        self.refresh(device_id);
        Ok(())
    }
}

#[derive(PartialEq)]
pub struct SessionHome {
    pub context: ClientContext,
}

impl Component for SessionHome {
    fn render_key(&self) -> DiffKey {
        self.context
            .0
            .peek()
            .current()
            .map(|device| DiffKey::from(&device.profile.id))
            .unwrap_or(DiffKey::None)
    }

    fn render(&self) -> impl IntoElement {
        let context = self.context;
        let mut busy = use_state(|| false);
        let mut error = use_state(|| None::<String>);
        let mut removal = use_state(|| None::<(String, String)>);
        let model = context.0.read();
        let Some(device) = model.current() else {
            return rect().into_element();
        };
        let id = device.profile.id.clone();
        let remove_device_id = id.clone();
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|duration| duration.as_secs())
            .unwrap_or(0);

        rect()
            .expanded()
            .center()
            .child(
                rect()
                    .position(Position::new_global())
                    .child(ContextMenuViewer::new()),
            )
            .child(
                rect()
                    .width(Size::fill())
                    .max_width(Size::px(520.))
                    .height(Size::percent(80.))
                    .child(
                        ScrollView::new().expanded().child(
                            rect()
                                .width(Size::fill())
                                .padding(12.)
                                .spacing(20.)
                                .child(DevicePicker::Standard)
                                .child(
                                    rect()
                                        .width(Size::fill())
                                        .horizontal()
                                        .cross_align(Alignment::Center)
                                        .main_align(Alignment::SpaceBetween)
                                        .child(
                                            label()
                                                .text("Sessions")
                                                .caption()
                                                .color((120, 120, 120)),
                                        )
                                        .child(welcome_button(
                                            SvgViewer::new(lucide::plus()),
                                            "New session",
                                            true,
                                            !*busy.read(),
                                            move |_| {
                                                let id = id.clone();
                                                busy.set(true);
                                                spawn(async move {
                                                    error.set(context.new_session(id).await.err());
                                                    busy.set(false);
                                                });
                                            },
                                        )),
                                )
                                .maybe(device.sessions.is_empty(), |el| {
                                    el.child("No sessions yet.")
                                })
                                .child(rect().width(Size::fill()).spacing(2.).children(
                                    device.sessions.iter().map(|session| SessionRow {
                                        context,
                                        device_id: device.profile.id.clone(),
                                        id: session.id.clone(),
                                        name: session.name.clone(),
                                        age: SessionRow::age(session, now),
                                        busy,
                                        error,
                                        removal,
                                    }),
                                ))
                                .map(error.read().clone(), |el, message| el.child(message)),
                        ),
                    ),
            )
            .map(removal.read().clone(), |el, (id, name)| {
                let enabled = !*busy.read();
                el.child(
                    Popup::new()
                        .width(Size::window_percent(90.))
                        .max_width(Size::px(420.))
                        .on_close_request(move |_| {
                            if !*busy.peek() {
                                removal.set(None);
                            }
                        })
                        .child(PopupTitle::new("Remove session?".to_owned()))
                        .child(PopupContent::new().child(format!(
                            "Remove {name}? This permanently deletes the saved session and stops its terminals. Project files are kept."
                        )))
                        .child(
                            PopupButtons::new()
                                .child(Button::new().enabled(enabled).on_press(move |_| removal.set(None)).child("Cancel"))
                                .child(Button::new().filled().enabled(enabled).on_press(move |_| {
                                    let device_id = remove_device_id.clone();
                                    let id = id.clone();
                                    busy.set(true);
                                    spawn(async move {
                                        error.set(context.remove_session(device_id, &id).await.err());
                                        busy.set(false);
                                        removal.set(None);
                                    });
                                }).child("Remove")),
                        ),
                )
            })
            .into_element()
    }
}

#[derive(PartialEq)]
struct SessionRow {
    context: ClientContext,
    device_id: String,
    id: String,
    name: String,
    age: Option<String>,
    busy: State<bool>,
    error: State<Option<String>>,
    removal: State<Option<(String, String)>>,
}

impl SessionRow {
    fn age(session: &WorkspaceSessionInfo, now: u64) -> Option<String> {
        (session.saved_at > 0).then(|| match now.saturating_sub(session.saved_at) {
            0..60 => "just now".to_owned(),
            elapsed @ 60..3600 => format!("{}m ago", elapsed / 60),
            elapsed @ 3600..86_400 => format!("{}h ago", elapsed / 3600),
            elapsed => format!("{}d ago", elapsed / 86_400),
        })
    }
}

impl Component for SessionRow {
    fn render_key(&self) -> DiffKey {
        DiffKey::from(&self.id)
    }

    fn render(&self) -> impl IntoElement {
        let context = self.context;
        let mut busy = self.busy;
        let mut error = self.error;
        let rename = use_rename({
            let device_id = self.device_id.clone();
            let id = self.id.clone();
            move |name| {
                let device_id = device_id.clone();
                let id = id.clone();
                busy.set(true);
                spawn(async move {
                    error.set(context.rename_session(device_id, &id, &name).await.err());
                    busy.set(false);
                });
            }
        });
        let editing = rename.is_editing();
        let enabled = !*busy.read();
        let separator_color = *use_theme().read().get_var::<Color>(ColorRole::Border.key());
        let menu = {
            let id = self.id.clone();
            let name = self.name.clone();
            let mut removal = self.removal;
            move || {
                let rename_name = name.clone();
                let target = (id.clone(), name.clone());
                Menu::new()
                    .child(menu_item(
                        SvgViewer::new(lucide::pencil()),
                        "Rename",
                        move || {
                            rename.begin(rename_name.clone());
                        },
                    ))
                    .child(menu_separator(separator_color))
                    .child(menu_item(
                        SvgViewer::new(lucide::trash_2()),
                        "Remove",
                        move || {
                            removal.set(Some(target.clone()));
                        },
                    ))
            }
        };
        let touch_menu = menu.clone();
        let device_id = self.device_id.clone();
        let id = self.id.clone();

        LongPress::new(move |_| ContextMenu::open(touch_menu()))
            .height(Size::auto())
            .enabled(enabled && !editing)
            .child(
                Button::new()
                    .flat()
                    .width(Size::fill())
                    .rounded_lg()
                    .hover_background(Color::from_argb(120, 80, 78, 86))
                    .color((200, 200, 200))
                    .enabled(enabled)
                    .on_secondary_down(move |event: Event<PressEventData>| {
                        if enabled && !editing {
                            event.stop_propagation();
                            ContextMenu::open_from_down(menu());
                        }
                    })
                    .on_press({
                        let id = id.clone();
                        move |_| {
                            if rename.is_editing_untracked() || *busy.peek() {
                                return;
                            }
                            let device_id = device_id.clone();
                            let id = id.clone();
                            busy.set(true);
                            spawn(async move {
                                error.set(context.open_session(device_id, &id).await.err());
                                busy.set(false);
                            });
                        }
                    })
                    .child(
                        rect()
                            .a11y_alt(format!("Open session {id}"))
                            .width(Size::fill())
                            .horizontal()
                            .content(Content::flex())
                            .cross_align(Alignment::Center)
                            .spacing(8.)
                            .child(
                                SvgViewer::new(lucide::terminal())
                                    .width(Size::px(14.))
                                    .height(Size::px(14.))
                                    .stroke((150, 150, 150)),
                            )
                            .child(if editing {
                                rename.input().into_element()
                            } else {
                                label()
                                    .width(Size::flex(1.))
                                    .text(self.name.clone())
                                    .body()
                                    .max_lines(1)
                                    .text_overflow(TextOverflow::Ellipsis)
                                    .into_element()
                            })
                            .map(self.age.clone(), |el, age| {
                                el.child(label().text(age).caption().color((120, 120, 120)))
                            }),
                    ),
            )
    }
}
