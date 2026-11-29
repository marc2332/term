use freya::prelude::*;

pub struct AppTheme;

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

    pub(crate) const BACKDROP: &str = "marcterm.backdrop";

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

        let backdrop = LinearGradient::new()
            .dither(true)
            .angle(315.)
            .stop((*theme.get_var::<Color>(TextInverse.key()) * 0.8, 0.))
            .stop((*theme.get_var::<Color>(Background.key()), 50.))
            .stop((*theme.get_var::<Color>(SurfaceSecondary.key()), 100.));
        theme.set_var(Self::BACKDROP, Fill::from(backdrop));
        theme.set_var("marcterm.control_hover", Color::from_argb(120, 80, 78, 86));
        theme.set_var(
            "marcterm.select_background",
            Color::from_argb(110, 62, 60, 66),
        );
        theme.set_var("marcterm.popup_background", Color::from_rgb(24, 24, 28));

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
                    background_button: Preference::Reference("marcterm.select_background"),
                    hover_background: Preference::Reference("marcterm.control_hover"),
                    ..select
                },
            );
        }
        if let Some(popup) = theme.get_theme::<PopupThemePreference>("popup").cloned() {
            theme.set_theme(
                "popup",
                PopupThemePreference {
                    background: Preference::Reference("marcterm.popup_background"),
                    color: Preference::Reference(TextPrimary.key()),
                    ..popup
                },
            );
        }
        if let Some(tooltip) = theme
            .get_theme::<TooltipThemePreference>("tooltip")
            .cloned()
        {
            theme.set_theme(
                "tooltip",
                TooltipThemePreference {
                    border_fill: Preference::Reference(Border.key()),
                    ..tooltip
                },
            );
        }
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

    pub fn touch() -> Theme {
        use ColorRole::*;

        const BACKGROUND: Color = Color::from_rgb(31, 31, 31);
        const SURFACE: Color = Color::from_rgb(57, 57, 57);
        const TEXT: Color = Color::from_rgb(226, 226, 226);
        const DIMMED_TEXT: Color = Color::from_rgb(198, 198, 198);

        let mut theme = Self::dark();
        for (role, color) in [
            (Primary, TEXT),
            (Secondary, DIMMED_TEXT),
            (Tertiary, Color::from_rgb(174, 174, 174)),
            (Background, BACKGROUND),
            (SurfacePrimary, SURFACE),
            (SurfaceSecondary, Color::from_rgb(68, 68, 68)),
            (SurfaceTertiary, Color::from_rgb(39, 39, 39)),
            (SurfaceInverse, TEXT),
            (SurfaceInverseSecondary, DIMMED_TEXT),
            (SurfaceInverseTertiary, Color::from_rgb(174, 174, 174)),
            (Border, Color::from_rgb(77, 77, 77)),
            (BorderFocus, Color::from_rgb(142, 142, 142)),
            (BorderDisabled, Color::from_rgb(48, 48, 48)),
            (TextPrimary, TEXT),
            (TextSecondary, DIMMED_TEXT),
            (TextPlaceholder, Color::from_rgb(158, 158, 158)),
            (TextInverse, BACKGROUND),
            (TextHighlight, Color::from_rgb(80, 80, 80)),
            (Focus, Color::from_rgb(68, 68, 68)),
            (Active, Color::from_rgb(80, 80, 80)),
            (Disabled, Color::from_rgb(48, 48, 48)),
            (Overlay, Color::from_argb(160, 18, 18, 18)),
            (Shadow, Color::from_argb(100, 10, 10, 10)),
        ] {
            theme.set_var(role.key(), color);
        }
        theme.set_var(Self::BACKDROP, Fill::from(BACKGROUND));
        theme.set_var("marcterm.navigation_accent", Color::from_rgb(145, 165, 220));
        theme.set_var("marcterm.control_hover", Color::from_argb(120, 86, 86, 86));
        theme.set_var("marcterm.select_background", SURFACE);
        theme.set_var("marcterm.popup_background", SURFACE);

        TypographyScale {
            base_size: 17.,
            ..TypographyScale::default()
        }
        .apply_to(&mut theme.variables);

        Density { factor: 1.15 }.apply_to(&mut theme.variables);
        CornerRadiusScale {
            base_radius: 10.,
            ..CornerRadiusScale::default()
        }
        .apply_to(&mut theme.variables);
        theme
    }
}
