use crate::theme;
use gpui::{div, prelude::*, px, AnyView, App, Context, Window};

pub struct TextTooltip {
    text: String,
    shortcut: Option<String>,
}

impl TextTooltip {
    pub fn new(text: impl Into<String>, shortcut: Option<impl Into<String>>) -> Self {
        Self {
            text: text.into(),
            shortcut: shortcut.map(Into::into),
        }
    }
}

impl Render for TextTooltip {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(8.0))
            .py(px(5.0))
            .rounded(px(6.0))
            .bg(theme::bg_elevated())
            .border_1()
            .border_color(theme::border_subtle())
            .flex()
            .items_center()
            .gap(px(6.0))
            .text_size(px(12.0))
            .text_color(theme::text_primary())
            .child(self.text.clone())
            .when_some(self.shortcut.clone(), |el, key| {
                el.child(
                    div()
                        .px(px(4.0))
                        .py(px(1.0))
                        .rounded(px(3.0))
                        .bg(theme::bg_base())
                        .text_size(px(11.0))
                        .text_color(theme::text_muted())
                        .child(key),
                )
            })
    }
}

pub fn tip(text: &'static str) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    move |_window, cx| cx.new(|_| TextTooltip::new(text, None::<&str>)).into()
}

pub fn tip_key(
    text: &'static str,
    shortcut: &'static str,
) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    move |_window, cx| cx.new(|_| TextTooltip::new(text, Some(shortcut))).into()
}
