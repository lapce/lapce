use floem::{
    ViewId,
    kurbo::{Point, Rect, Size},
    taffy,
    view::{FinalizeFn, LayoutNodeCx, MeasureFn},
};

/// Sizes the view `id` from its content.
///
/// `measure` gets the sizes taffy already knows and the space available, and
/// returns the content's size. `finalize` gets the view's final size and its
/// content box, in the view's own coordinates.
pub fn set_measure(
    id: ViewId,
    mut measure: impl FnMut(
        taffy::Size<Option<f32>>,
        taffy::Size<taffy::AvailableSpace>,
    ) -> taffy::Size<f32>
    + 'static,
    finalize: impl Fn(Size, Rect) + 'static,
) {
    let measure: Box<MeasureFn> =
        Box::new(move |known, available, node, _style, cx| {
            cx.needs_finalization(node);
            measure(known, available)
        });
    let finalize: Box<FinalizeFn> = Box::new(move |_node, layout| {
        let origin = Point::new(
            (layout.border.left + layout.padding.left) as f64,
            (layout.border.top + layout.padding.top) as f64,
        );
        let size = Size::new(
            layout.content_box_width() as f64,
            layout.content_box_height() as f64,
        );
        let full = Size::new(layout.size.width as f64, layout.size.height as f64);
        finalize(full, Rect::from_origin_size(origin, size));
    });
    // `taffy_node` borrows the tree, so it is read before the mutable borrow.
    let node = id.taffy_node();
    let _ = id.taffy().borrow_mut().set_node_context(
        node,
        Some(LayoutNodeCx::Custom {
            measure,
            finalize: Some(finalize),
            baseline: None,
        }),
    );
}
