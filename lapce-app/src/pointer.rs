use floem::{
    event::{EventCx, PointerScrollEventExt},
    kurbo::{Size, Vec2},
    ui_events::pointer::{PointerButtonEvent, PointerScrollEvent, PointerState},
};

/// Pixels scrolled per wheel line.
const WHEEL_LINE: f64 = 60.0;

/// How far a wheel event scrolls content, in logical pixels: positive moves
/// the content's view down and right.
pub fn wheel_delta(event: &PointerScrollEvent) -> Vec2 {
    -event.resolve_to_points(Some(Size::new(WHEEL_LINE, WHEEL_LINE)), None)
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
    use floem::{
        kurbo::Vec2,
        ui_events::{
            ScrollDelta,
            pointer::{
                PointerInfo, PointerScrollEvent, PointerState, PointerType,
            },
        },
    };
    use super::{offset_state, wheel_delta};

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

    fn scroll(delta: ScrollDelta, scale_factor: f64) -> PointerScrollEvent {
        PointerScrollEvent {
            pointer: PointerInfo {
                pointer_id: None,
                persistent_device_id: None,
                pointer_type: PointerType::Mouse,
            },
            delta,
            state: PointerState {
                scale_factor,
                ..Default::default()
            },
        }
    }

    /// The conversion Lapce had on its earlier floem: lines scaled by 60, pixels
    /// made logical, both negated.
    #[test]
    fn wheel_delta_matches_the_earlier_conversion() {
        assert_eq!(
            wheel_delta(&scroll(ScrollDelta::LineDelta(1.0, -2.0), 2.0)),
            Vec2::new(-60.0, 120.0)
        );
        assert_eq!(
            wheel_delta(&scroll(
                ScrollDelta::PixelDelta(state_at(30.0, -10.0, 2.0).position),
                2.0
            )),
            Vec2::new(-15.0, 5.0)
        );
    }

    #[test]
    fn offset_state_moves_the_logical_point() {
        let mut state = state_at(20.0, 40.0, 2.0);
        offset_state(&mut state, Vec2::new(10.0, 6.0));
        assert_eq!(state.logical_point(), floem::kurbo::Point::new(20.0, 26.0));
    }
}
