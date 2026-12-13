use std::rc::Rc;

use floem::{
    context::LayoutChangedListener,
    kurbo::{Rect, Size, Vec2},
    reactive::{RwSignal, SignalGet, SignalUpdate},
    views::{Decorators, Scroll, scroll::ScrollChangedListener},
};

pub trait OnViewport {
    /// Calls `action` with the visible part of the scroll's content, in content
    /// coordinates, whenever its size or scroll offset changes.
    fn on_viewport(self, action: impl Fn(Rect) + 'static) -> Self;
}

impl OnViewport for Scroll {
    fn on_viewport(self, action: impl Fn(Rect) + 'static) -> Self {
        let size = RwSignal::new(Size::ZERO);
        let offset = RwSignal::new(Vec2::ZERO);
        let action = Rc::new(action);
        let on_layout = action.clone();
        self.on_event_stop(LayoutChangedListener, move |_, e| {
            let new_size = e.new_box.size();
            if size.get_untracked() != new_size {
                size.set(new_size);
                on_layout(Rect::from_origin_size(
                    offset.get_untracked().to_point(),
                    new_size,
                ));
            }
        })
        .on_event_cont(ScrollChangedListener, move |_, e| {
            if offset.get_untracked() != e.offset {
                offset.set(e.offset);
                action(Rect::from_origin_size(
                    e.offset.to_point(),
                    size.get_untracked(),
                ));
            }
        })
    }
}
