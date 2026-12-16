use gpui_kit::component::oklch;
use gpui_kit::*;

#[derive(Clone, Copy)]
pub struct Theme {
    pub surface: Hsla,
    pub surface_2: Hsla,
    pub surface_3: Hsla,
    pub line: Hsla,
    pub line_strong: Hsla,
    pub fg: Hsla,
    pub fg_muted: Hsla,
    pub fg_inverse: Hsla,
    pub danger: Hsla,
    pub focus: Hsla,
    pub raised_highlight: Hsla,
    pub raised_shadow: Hsla,
}

impl Theme {
    pub fn for_appearance(appearance: WindowAppearance) -> Self {
        match appearance {
            WindowAppearance::Dark | WindowAppearance::VibrantDark => Self::dark(),
            WindowAppearance::Light | WindowAppearance::VibrantLight => Self::light(),
        }
    }

    fn light() -> Self {
        Self {
            surface: oklch(0.975, 0.002, 286.),
            surface_2: oklch(0.962, 0.002, 286.),
            surface_3: oklch(0.928, 0.003, 286.),
            line: oklch(0.2, 0.01, 286.).opacity(0.09),
            line_strong: oklch(0.2, 0.01, 286.).opacity(0.16),
            fg: oklch(0.21, 0.006, 286.),
            fg_muted: oklch(0.48, 0.008, 286.),
            fg_inverse: oklch(0.985, 0., 0.),
            danger: oklch(0.55, 0.21, 27.),
            focus: oklch(0.55, 0.01, 286.),
            raised_highlight: oklch(1., 0., 0.).opacity(0.8),
            raised_shadow: oklch(0., 0., 0.).opacity(0.06),
        }
    }

    fn dark() -> Self {
        Self {
            surface: oklch(0.145, 0.004, 286.),
            surface_2: oklch(0.212, 0.004, 286.),
            surface_3: oklch(0.262, 0.005, 286.),
            line: oklch(1., 0., 0.).opacity(0.07),
            line_strong: oklch(1., 0., 0.).opacity(0.13),
            fg: oklch(0.94, 0.002, 286.),
            fg_muted: oklch(0.7, 0.006, 286.),
            fg_inverse: oklch(0.16, 0.004, 286.),
            danger: oklch(0.7, 0.18, 25.),
            focus: oklch(0.72, 0.006, 286.),
            raised_highlight: oklch(1., 0., 0.).opacity(0.06),
            raised_shadow: oklch(0., 0., 0.).opacity(0.4),
        }
    }
}
