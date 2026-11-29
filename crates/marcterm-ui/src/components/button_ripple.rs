use freya::animation::{AnimNum, Ease, Function, OnCreation, ReadAnimatedValue, use_animation};
use freya::prelude::*;

pub trait RoundedRippleExt {
    /// Adds press feedback without changing the button's content layout.
    fn rounded_ripple(self) -> RoundedRippleButton;
}

impl RoundedRippleExt for Button {
    fn rounded_ripple(self) -> RoundedRippleButton {
        RoundedRippleButton(self)
    }
}

#[derive(Clone, PartialEq)]
pub struct RoundedRippleButton(Button);

impl ChildrenExt for RoundedRippleButton {
    fn children_mut(&mut self) -> &mut Vec<Element> {
        self.0.children_mut()
    }
}

impl ComponentOwned for RoundedRippleButton {
    fn render_key(&self) -> DiffKey {
        self.0.render_key()
    }

    fn render(self) -> impl IntoElement {
        let mut press = use_state(|| None::<(u64, CursorPoint)>);
        let accent = *use_theme()
            .read()
            .get_var::<Color>(ColorRole::Primary.key());

        let on_pointer_down = move |event: Event<PointerEventData>| {
            if event.is_primary() {
                let sequence = press.peek().map_or(0, |(sequence, _)| sequence + 1);
                press.set(Some((sequence, event.element_location())));
            }
        };

        self.0
            .on_pointer_down(on_pointer_down)
            .maybe_child((*press.read()).map(|(sequence, origin)| PressRipple {
                sequence,
                origin,
                accent,
            }))
    }
}

#[derive(PartialEq)]
struct PressRipple {
    sequence: u64,
    origin: CursorPoint,
    accent: Color,
}

impl Component for PressRipple {
    fn render_key(&self) -> DiffKey {
        DiffKey::U64(self.sequence)
    }

    fn render(&self) -> impl IntoElement {
        let mut area = use_state(Area::zero);
        let animation = use_animation(|config| {
            config.on_creation(OnCreation::Run);
            (
                AnimNum::new(0., 1.)
                    .time(340)
                    .function(Function::Cubic)
                    .ease(Ease::Out),
                AnimNum::new(0.16, 0.).time(340).function(Function::Linear),
            )
        });
        let (progress, opacity) = animation.read().value();
        let area_size = area.read().size;
        let x = self.origin.x as f32;
        let y = self.origin.y as f32;
        let radius = x
            .max(area_size.width - x)
            .hypot(y.max(area_size.height - y))
            * progress;

        let on_sized = move |event: Event<SizedEventData>| area.set_if_modified(event.area);

        rect()
            .position(Position::new_absolute().left(0.).top(0.))
            .expanded()
            .interactive(false)
            .on_sized(on_sized)
            .maybe(opacity > 0., |el| {
                el.child(
                    rect()
                        .interactive(false)
                        .position(Position::new_absolute().left(x - radius).top(y - radius))
                        .width(Size::px(radius * 2.))
                        .height(Size::px(radius * 2.))
                        .corner_radius(radius)
                        .background(self.accent.with_af32(opacity)),
                )
            })
    }
}
