use std::rc::Rc;

use gpui_kit::base;
use gpui_kit::*;

use crate::theme::Theme;

type Content = Rc<dyn Fn(&Theme) -> AnyElement>;

/// A plain text tooltip, for an element's `.tooltip()`.
pub fn text(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView {
    let text = text.into();

    custom(move |_| text.clone().into_any_element())
}

/// A tooltip showing whatever `content` builds, for an element's `.tooltip()`.
pub fn custom(
    content: impl Fn(&Theme) -> AnyElement + 'static,
) -> impl Fn(&mut Window, &mut App) -> AnyView {
    let content: Content = Rc::new(content);

    move |_, cx| cx.new(|_| Tooltip(content.clone())).into()
}

struct Tooltip(Content);

impl Render for Tooltip {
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
            .child((self.0)(&theme))
    }
}
