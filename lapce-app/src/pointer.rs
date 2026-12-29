use std::{cell::Cell, rc::Rc};

use floem::{
    View,
    event::{EventCallbackConfig, EventCx, EventPropagation, Phases, listener},
    kurbo::Vec2,
    reactive::SignalGet,
    ui_events::pointer::{PointerButtonEvent, PointerState},
    views::{Decorators, editor::Editor},
};

use crate::editor::EditorData;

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

/// Gives the later presses of a click to the text in `view` that had the first one, where that one
/// closed a comment and has brought something else under the pointer.
pub fn goes_on_with_clicks(
    view: impl View + 'static,
    active_editor: impl SignalGet<Option<EditorData>> + 'static,
) -> impl View {
    let before_all = EventCallbackConfig {
        phases: Phases::CAPTURE,
    };
    // The clicks still to come of a press that was given to the text.
    let of_text = Rc::new(Cell::new(0));
    let is_of_text = {
        let of_text = of_text.clone();
        move || match of_text.get() {
            0 => EventPropagation::Continue,
            left => {
                of_text.set(left - 1);
                EventPropagation::Stop
            }
        }
    };
    let is_double_of_text = is_of_text.clone();
    view.on_event_with_config(listener::PointerDown, before_all, move |cx, press| {
        of_text.set(0);
        let Some(editor) = active_editor.get_untracked() else {
            return EventPropagation::Continue;
        };
        let text = editor.editor.editor_view_id.get_untracked();
        let hit = cx.hit_path.as_ref().and_then(|path| path.last());
        let is_on_it = hit.is_some_and(|hit| Some(hit.owning_id()) == text);
        if is_on_it || !editor.go_on_with_click(press) {
            return EventPropagation::Continue;
        }
        // The second press of three is a double click too.
        of_text.set(if press.state.count == 2 { 2 } else { 1 });
        // A press that is stopped still moves the focus to what is under it.
        cx.prevent_default();
        EventPropagation::Stop
    })
    .on_event_with_config(listener::Click, before_all, move |_, _| is_of_text())
    .on_event_with_config(listener::DoubleClick, before_all, move |_, _| {
        is_double_of_text()
    })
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
