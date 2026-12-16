use gpui::{prelude::*, *};

pub fn cell(width: f32, right: bool) -> Div {
    div()
        .w(px(width))
        .flex_shrink_0()
        .px(px(10.))
        .overflow_hidden()
        .whitespace_nowrap()
        .when(right, |d| d.text_right())
}

pub fn handle() -> Stateful<Div> {
    resize_handle("column-resize", false)
}

pub fn handle_left() -> Stateful<Div> {
    resize_handle("detail-resize", true)
}

fn pin_to_edge<E: Styled>(element: E, left: bool) -> E {
    if left {
        element.left_0()
    } else {
        element.right_0()
    }
}

fn resize_handle(id: &'static str, left: bool) -> Stateful<Div> {
    pin_to_edge(div().id(id).absolute(), left)
        .top_0()
        .h_full()
        .w(px(7.))
        .cursor(CursorStyle::ResizeColumn)
        .child(
            pin_to_edge(div().absolute(), left)
                .top(px(5.))
                .bottom(px(5.))
                .w(px(1.))
                .bg(rgba(0x88888880)),
        )
        .on_click(|_, _, cx| cx.stop_propagation())
}

pub fn events<T: 'static>(
    cx: &Context<T>,
    _dragging: bool,
    measure: impl Fn(&mut T, &f32, &mut Window, &mut Context<T>) + 'static,
    movement: impl Fn(&mut T, &MouseMoveEvent, &mut Window, &mut Context<T>) + 'static,
    finish: impl Fn(&mut T, &MouseUpEvent, &mut Window, &mut Context<T>) + 'static,
) -> impl IntoElement {
    let measure = cx.listener(measure);
    let movement = cx.listener(movement);
    let finish = cx.listener(finish);
    canvas(
        |_, _, _| {},
        move |bounds, _, window, cx| {
            measure(&f32::from(bounds.size.width), window, cx);
            let movement = std::rc::Rc::new(movement);
            window.on_mouse_event(move |event: &MouseMoveEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture
                    && event.pressed_button == Some(MouseButton::Left)
                {
                    movement(event, window, cx);
                }
            });
            let finish = std::rc::Rc::new(finish);
            window.on_mouse_event(move |event: &MouseUpEvent, phase, window, cx| {
                if phase == DispatchPhase::Capture {
                    finish(event, window, cx);
                }
            });
        },
    )
    .absolute()
    .size_full()
}

#[cfg(test)]
mod tests {
    mod rendered {
        use super::super::{events, handle, handle_left};
        use gpui::{
            div, point, prelude::*, px, Context, Modifiers, MouseButton, TestAppContext, Window,
        };

        struct Handles;

        impl Render for Handles {
            fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
                div()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .relative()
                            .w(px(200.))
                            .h(px(20.))
                            .debug_selector(|| "right-parent".into())
                            .child(handle().debug_selector(|| "right-handle".into())),
                    )
                    .child(
                        div()
                            .relative()
                            .w(px(200.))
                            .h(px(20.))
                            .debug_selector(|| "left-parent".into())
                            .child(handle_left().debug_selector(|| "left-handle".into())),
                    )
            }
        }

        #[gpui::test]
        async fn resize_handles_sit_on_their_named_edge(cx: &mut TestAppContext) {
            let (_, visual) = cx.add_window_view(|_, _| Handles);
            visual.update(|window, cx| window.draw(cx).clear(cx));
            let right_parent = visual.debug_bounds("right-parent").unwrap();
            let right = visual.debug_bounds("right-handle").unwrap();
            assert_eq!(right.size.width, px(7.));
            assert_eq!(right.right(), right_parent.right());
            let left_parent = visual.debug_bounds("left-parent").unwrap();
            let left = visual.debug_bounds("left-handle").unwrap();
            assert_eq!(left.size.width, px(7.));
            assert_eq!(left.left(), left_parent.left());
        }

        #[derive(Default)]
        struct Drag {
            measured: f32,
            moves: usize,
            releases: usize,
        }

        impl Render for Drag {
            fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
                div()
                    .relative()
                    .w(px(300.))
                    .h(px(100.))
                    .child(events(
                        cx,
                        false,
                        |this: &mut Self, width, _, _| this.measured = *width,
                        |this, _, _, _| this.moves += 1,
                        |this, _, _, _| this.releases += 1,
                    ))
                    .child(
                        div()
                            .id("consumes-mouse")
                            .absolute()
                            .size_full()
                            .on_mouse_move(|_, _, cx| cx.stop_propagation())
                            .on_mouse_up(MouseButton::Left, |_, _, cx| cx.stop_propagation()),
                    )
            }
        }

        #[gpui::test]
        async fn drag_events_reach_the_table_before_elements_that_consume_them(
            cx: &mut TestAppContext,
        ) {
            let (view, visual) = cx.add_window_view(|_, _| Drag::default());
            visual.update(|window, cx| window.draw(cx).clear(cx));
            let inside = point(px(150.), px(50.));
            visual.simulate_mouse_move(inside, None, Modifiers::default());
            view.read_with(visual, |drag, _| {
                assert_eq!(drag.measured, 300.);
                assert_eq!(
                    drag.moves, 0,
                    "a move without a pressed button does not drag"
                );
            });
            visual.simulate_mouse_move(inside, Some(MouseButton::Left), Modifiers::default());
            view.read_with(visual, |drag, _| assert_eq!(drag.moves, 1));
            visual.simulate_mouse_up(inside, MouseButton::Left, Modifiers::default());
            view.read_with(visual, |drag, _| assert_eq!(drag.releases, 1));
        }
    }
}
