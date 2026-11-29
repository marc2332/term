use freya::prelude::*;

use crate::AppTheme;

#[derive(PartialEq)]
pub struct AppBackdrop;

impl Component for AppBackdrop {
    fn render(&self) -> impl IntoElement {
        let theme = use_theme();
        let theme = theme.read();
        let backdrop = theme
            .variables
            .try_get::<Fill>(AppTheme::BACKDROP)
            .cloned()
            .unwrap_or_else(|| (*theme.get_var::<Color>(ColorRole::Background.key())).into());

        rect()
            .position(Position::new_absolute().left(0.).top(0.))
            .a11y_alt("Application backdrop")
            .interactive(false)
            .expanded()
            .background(backdrop)
    }
}
