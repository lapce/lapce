use floem::{
    event::{EventCx, EventPropagation},
    kurbo::Vec2,
    reactive::SignalGet,
    ui_events::pointer::{PointerButtonEvent, PointerState},
    views::editor::Editor,
};

/// Gives the wheel to the scroll view of `editor`'s text, as if the pointer were
/// over the text.
pub fn wheel_to_text(cx: &mut EventCx, editor: &Editor) -> EventPropagation {
    let text = editor.editor_view_id.get_untracked();
    match text.and_then(|text| text.parent()) {
        Some(scroll) => cx.pass_to(scroll),
        None => EventPropagation::Continue,
    }
}

/// Moves the pointer's position by `offset` logical pixels.
pub fn offset_state(state: &mut PointerState, offset: Vec2) {
    state.position.x += offset.x * state.scale_factor;
    state.position.y += offset.y * state.scale_factor;
}

/// Sends the pointer's later moves and its release to this view, wherever
/// they happen.
pub fn capture_pointer(cx: &mut EventCx, event: &PointerButtonEvent) {
    if let Some(pointer_id) = event.pointer.pointer_id {
        cx.request_pointer_capture(pointer_id);
    }
}

#[cfg(test)]
mod tests {
    use super::offset_state;
    use floem::{kurbo::Vec2, ui_events::pointer::PointerState};

    /// A pointer state at physical `(x, y)`.
    fn state_at(x: f64, y: f64, scale_factor: f64) -> PointerState {
        let mut state = PointerState {
            scale_factor,
            ..Default::default()
        };
        state.position.x = x;
        state.position.y = y;
        state
    }

    #[test]
    fn offset_state_moves_the_logical_point() {
        let mut state = state_at(20.0, 40.0, 2.0);
        offset_state(&mut state, Vec2::new(10.0, 6.0));
        assert_eq!(state.logical_point(), floem::kurbo::Point::new(20.0, 26.0));
    }
}
