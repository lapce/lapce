use floem::{
    View,
    event::listener,
    peniko::Color,
    style::CursorStyle,
    views::{Decorators, Label},
};

use crate::{command::InternalCommand, listener::Listener};

pub fn web_link(
    text: impl Fn() -> String + 'static,
    uri: impl Fn() -> String + 'static,
    color: impl Fn() -> Color + 'static,
    internal_command: Listener<InternalCommand>,
) -> impl View {
    Label::new(text)
        .on_event_stop(listener::Click, move |_, _| {
            internal_command.send(InternalCommand::OpenWebUri { uri: uri() });
        })
        .style(move |s| {
            s.color(color())
                .hover(move |s| s.cursor(CursorStyle::Pointer))
        })
}
