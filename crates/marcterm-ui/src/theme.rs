use freya::prelude::*;

use crate::MobileLayout;

pub(crate) struct AppTheme;

impl AppTheme {
    pub fn device_accent(index: usize) -> Color {
        const ACCENTS: [Color; 8] = [
            Color::from_rgb(130, 171, 255),
            Color::from_rgb(82, 208, 169),
            Color::from_rgb(232, 147, 197),
            Color::from_rgb(243, 188, 108),
            Color::from_rgb(179, 153, 244),
            Color::from_rgb(109, 204, 225),
            Color::from_rgb(241, 151, 132),
            Color::from_rgb(193, 212, 128),
        ];
        ACCENTS[index % ACCENTS.len()]
    }

    pub fn dark() -> Theme {
        use ColorRole::*;

        let mut theme = dark_theme();
        theme.name = "marcterm";
        for (role, color) in [
            (Primary, Color::from_rgb(145, 165, 220)),
            (Secondary, Color::from_rgb(175, 155, 205)),
            (Tertiary, Color::from_rgb(125, 180, 190)),
            (Success, Color::from_rgb(88, 166, 122)),
            (Warning, Color::from_rgb(215, 175, 105)),
            (Error, Color::from_rgb(215, 115, 125)),
            (Info, Color::from_rgb(135, 165, 215)),
            (Background, Color::from_rgb(32, 32, 36)),
            (SurfacePrimary, Color::from_rgb(40, 40, 47)),
            (SurfaceSecondary, Color::from_rgb(49, 49, 58)),
            (SurfaceTertiary, Color::from_rgb(35, 35, 41)),
            (SurfaceInverse, Color::from_rgb(225, 225, 232)),
            (SurfaceInverseSecondary, Color::from_rgb(195, 195, 207)),
            (SurfaceInverseTertiary, Color::from_rgb(170, 170, 182)),
            (Border, Color::from_rgb(66, 66, 76)),
            (BorderFocus, Color::from_rgb(115, 115, 130)),
            (BorderDisabled, Color::from_rgb(48, 48, 55)),
            (TextPrimary, Color::from_rgb(225, 225, 232)),
            (TextSecondary, Color::from_rgb(175, 175, 188)),
            (TextPlaceholder, Color::from_rgb(140, 140, 155)),
            (TextInverse, Color::from_rgb(24, 24, 29)),
            (TextHighlight, Color::from_rgb(70, 80, 110)),
            (Focus, Color::from_rgb(49, 49, 58)),
            (Active, Color::from_argb(160, 62, 60, 66)),
            (Disabled, Color::from_rgb(48, 48, 55)),
            (Overlay, Color::from_argb(160, 18, 18, 24)),
            (Shadow, Color::from_argb(100, 10, 10, 16)),
        ] {
            theme.set_var(role.key(), color);
        }

        let mobile = MobileLayout::get().0;
        TypographyScale {
            base_size: if mobile { 16. } else { 14. },
            title: TypographySize::Relative(2.),
            subtitle: TypographySize::Relative(1.3),
            ..TypographyScale::default()
        }
        .apply_to(&mut theme.variables);

        if mobile {
            Density { factor: 1.75 }.apply_to(&mut theme.variables);
            CornerRadiusScale {
                base_radius: 10.,
                ..CornerRadiusScale::default()
            }
            .apply_to(&mut theme.variables);
        }

        theme.set_var("marcterm.control_hover", Color::from_argb(120, 80, 78, 86));
        for (key, border_fill) in [
            ("button", Color::TRANSPARENT.into()),
            ("flat_button", Color::TRANSPARENT.into()),
            ("outline_button", Preference::Reference(Border.key())),
        ] {
            theme.set_theme(
                key,
                ButtonColorsThemePreference {
                    background: Color::TRANSPARENT.into(),
                    hover_background: Preference::Reference("marcterm.control_hover"),
                    border_fill,
                    focus_border_fill: Preference::Reference(BorderFocus.key()),
                    color: Preference::Reference(TextPrimary.key()),
                },
            );
        }
        if let Some(select) = theme.get_theme::<SelectThemePreference>("select").cloned() {
            theme.set_theme(
                "select",
                SelectThemePreference {
                    background_button: Color::from_argb(110, 62, 60, 66).into(),
                    hover_background: Preference::Reference("marcterm.control_hover"),
                    ..select
                },
            );
        }
        if let Some(popup) = theme.get_theme::<PopupThemePreference>("popup").cloned() {
            theme.set_theme(
                "popup",
                PopupThemePreference {
                    background: Color::from_rgb(24, 24, 28).into(),
                    color: Preference::Reference(TextPrimary.key()),
                    ..popup
                },
            );
        }
        theme.set_theme(
            "tooltip",
            TooltipThemePreference {
                background: Preference::Reference(SurfaceTertiary.key()),
                color: Preference::Reference(TextPrimary.key()),
                border_fill: Preference::Reference(Border.key()),
                font_size: Preference::Reference(TextRole::Control.key()),
                padding: PaddingRole::TIGHT_WIDE.into(),
                corner_radius: Preference::Reference(CornerRadiusRole::Md.key()),
            },
        );
        theme.set_theme(
            "resizable_handle",
            ResizableHandleThemePreference {
                background: Color::TRANSPARENT.into(),
                hover_background: Color::TRANSPARENT.into(),
                corner_radius: CornerRadius::new_all(0.).into(),
            },
        );
        theme
    }
}
