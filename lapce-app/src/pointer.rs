use std::{
    cell::Cell,
    rc::Rc,
    time::{Duration, Instant},
};

use floem::{
    View, ViewId,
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
    keep_back_clicks(view, move |cx, press| {
        let Some(editor) = active_editor.get_untracked() else {
            return false;
        };
        let text = editor.editor.editor_view_id.get_untracked();
        let hit = cx.hit_path.as_ref().and_then(|path| path.last());
        let is_on_it = hit.is_some_and(|hit| Some(hit.owning_id()) == text);
        !is_on_it && editor.go_on_with_click(press)
    })
}

/// Whether a click has done what it is to do, so that the later presses of a double click right
/// after it are for nothing that it brought under the pointer.
#[derive(Clone, Default)]
pub struct DoneClick(Rc<Cell<Option<(ViewId, Instant)>>>);

/// The longest time from a click to the next of a double click, as floem has it.
const CLICK_INTERVAL: Duration = Duration::from_millis(500);

impl DoneClick {
    /// Says so of the click that is at work now in the window of `view`.
    pub fn is_done(&self, view: ViewId) {
        self.0.set(Some((view.root(), view.now())));
    }

    /// Whether a press in the window of `view`, the one of `count` in a row there, is of such a
    /// click.
    pub fn has_also(&self, view: ViewId, count: u8) -> bool {
        let Some((window, time)) = self.0.get() else {
            return false;
        };
        // Each window counts for itself, and the click can have brought this one to the front.
        let goes_on = count > 1
            || window != view.root() && window.now() < time + CLICK_INTERVAL;
        if !goes_on {
            self.0.set(None);
        }
        goes_on
    }
}

/// Keeps each press that `takes` takes from what is under it in `view`, and the clicks that come of
/// it.
pub fn keep_back_clicks(
    view: impl View + 'static,
    takes: impl Fn(&EventCx, &PointerButtonEvent) -> bool + 'static,
) -> impl View {
    let before_all = EventCallbackConfig {
        phases: Phases::CAPTURE,
    };
    // The clicks still to come of a press that was taken. A key makes clicks too.
    let to_come = Rc::new(Cell::new(0));
    let is_of_it = {
        let to_come = to_come.clone();
        move || match to_come.get() {
            0 => EventPropagation::Continue,
            left => {
                to_come.set(left - 1);
                EventPropagation::Stop
            }
        }
    };
    let is_double_of_it = is_of_it.clone();
    let no_more = to_come.clone();
    view.on_event_with_config(listener::PointerDown, before_all, move |cx, press| {
        to_come.set(0);
        if !takes(cx, press) {
            return EventPropagation::Continue;
        }
        // The second press of three is a double click too.
        to_come.set(if press.state.count == 2 { 2 } else { 1 });
        // A press that is stopped still moves the focus to what is under it.
        cx.prevent_default();
        EventPropagation::Stop
    })
    .on_event_with_config(listener::Click, before_all, move |_, _| is_of_it())
    .on_event_with_config(listener::DoubleClick, before_all, move |_, _| {
        is_double_of_it()
    })
    // A press that moved away before its release makes no click.
    .on_event_with_config(listener::KeyDown, before_all, move |_, _| {
        no_more.set(0);
        EventPropagation::Continue
    })
}

#[cfg(test)]
mod tests {
    use super::{DoneClick, offset_state};
    use floem::{
        View,
        headless::{HeadlessHarness, TestRoot},
        kurbo::Vec2,
        ui_events::pointer::PointerState,
        views::Empty,
    };

    #[test]
    fn a_double_click_after_a_done_click_counts_again() {
        let root = TestRoot::new();
        let view = Empty::new();
        let id = view.id();
        let _harness = HeadlessHarness::new(root, view);
        let done = DoneClick::default();
        done.is_done(id);
        assert!(done.has_also(id, 2), "its own second press");
        assert!(!done.has_also(id, 1));
        assert!(!done.has_also(id, 2), "the second press of another");
    }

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
