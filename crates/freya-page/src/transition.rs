use freya::animation::{AnimNum, Ease, Function, OnCreation, use_animation};
use freya::prelude::*;

/// Animates a page on entry. Change its key to animate a new destination.
#[derive(PartialEq)]
pub struct PageTransition {
    child: Element,
    key: DiffKey,
}

impl PageTransition {
    pub fn new(child: impl IntoElement) -> Self {
        Self {
            child: child.into_element(),
            key: DiffKey::default(),
        }
    }
}

impl KeyExt for PageTransition {
    fn key_mut(&mut self) -> &mut DiffKey {
        &mut self.key
    }
}

impl Component for PageTransition {
    fn render_key(&self) -> DiffKey {
        self.key.clone().or(self.default_key())
    }

    fn render(&self) -> impl IntoElement {
        let animation = use_animation(|config| {
            config.on_creation(OnCreation::Run);
            AnimNum::new(0., 1.)
                .time(240)
                .function(Function::Cubic)
                .ease(Ease::Out)
        });
        let remaining = 1. - animation.read().value();

        rect().expanded().overflow(Overflow::Clip).child(
            rect()
                .expanded()
                .offset_x(72. * remaining)
                .opacity(1. - 0.18 * remaining)
                .child(self.child.clone()),
        )
    }
}
