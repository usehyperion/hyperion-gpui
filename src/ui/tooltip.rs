use gpui_kit::base;
use gpui_kit::*;

use crate::theme::Theme;

/// A plain text tooltip, for an element's `.tooltip()`.
pub fn text(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView {
    let text = text.into();

    move |_, cx| cx.new(|_| TextTooltip(text.clone())).into()
}

struct TextTooltip(SharedString);

impl Render for TextTooltip {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::for_appearance(window.appearance());

        base::Tooltip::new("tooltip")
            .px_2()
            .py_1()
            .rounded_md()
            .border_1()
            .border_color(theme.line_strong)
            .bg(theme.surface_3)
            .text_color(theme.fg)
            .text_sm()
            .shadow_md()
            .child(self.0.clone())
    }
}
