pub use super::shell::error;
use super::{
    Request,
    shell::{Model, TICK},
};
use gpui_kit::prelude::FluentBuilder;
use gpui_kit::{
    component::{label::Label, scroll::ScrollableElement},
    *,
};
use std::io;

struct Diagnostics {
    model: Model,
    pick: FocusHandle,
    close: FocusHandle,
}

impl Diagnostics {
    fn watch(&self, cx: &mut Context<Self>) {
        if !self.model.busy() {
            return;
        }
        cx.spawn(async move |view, cx| {
            loop {
                cx.background_executor().timer(TICK).await;
                let busy = view.update(cx, |this, cx| {
                    if this.model.poll() {
                        cx.notify();
                    }
                    this.model.busy()
                });
                if !matches!(busy, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }

    fn choose(&mut self, cx: &mut Context<Self>) {
        if self.model.busy() {
            return;
        }
        self.model.choose();
        self.watch(cx);
        cx.notify();
    }
}

fn rect(x: f32, y: f32, w: f32, h: f32) -> Div {
    div().absolute().left(px(x)).top(px(y)).w(px(w)).h(px(h))
}

fn action(
    id: &'static str,
    x: f32,
    w: f32,
    title: &'static str,
    focus: &FocusHandle,
    busy: bool,
) -> Stateful<Div> {
    rect(x, 366., w, 40.)
        .id(id)
        .track_focus(focus)
        .tab_index(if x == 370. { 1 } else { 2 })
        .flex()
        .items_center()
        .justify_center()
        .bg(rgb(0xf7f7f7))
        .border_1()
        .rounded(px(4.))
        .border_color(rgb(if busy {
            0xcccccc
        } else if x == 370. {
            0x0067c0
        } else {
            0x999999
        }))
        .text_color(rgb(if busy { 0x888888 } else { 0x192d40 }))
        .when(!busy, |d| {
            d.focus(|s| s.border_2().border_color(rgb(0x0067c0)))
                .hover(|s| s.bg(rgb(0xe6f3ff)))
                .active(|s| s.bg(rgb(0xcce4f7)))
        })
        .child(title)
}

impl Render for Diagnostics {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let m = &self.model;
        div()
            .relative()
            .size_full()
            .bg(rgb(0xffffff))
            .font_family("Microsoft YaHei UI")
            .text_size(px(15.))
            .line_height(px(21.))
            .text_color(rgb(0x455565))
            .on_key_down(cx.listener(|this, e: &KeyDownEvent, window, cx| {
                match e.keystroke.key.as_str() {
                    "escape" => window.remove_window(),
                    "tab" if e.keystroke.modifiers.shift => window.focus_prev(cx),
                    "tab" => window.focus_next(cx),
                    "enter" | "space" if this.close.is_focused(window) => window.remove_window(),
                    "enter" | "space" => this.choose(cx),
                    _ => return,
                }
                cx.stop_propagation();
            }))
            .child(
                rect(26., 20., 598., 26.)
                    .text_size(px(14.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(0x006655))
                    .child(m.source.clone()),
            )
            .child(
                rect(25., 51., 600., 40.)
                    .text_size(px(23.))
                    .line_height(px(32.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(rgb(0x192d40))
                    .truncate()
                    .child(m.file.clone()),
            )
            .child(rect(26., 101., 598., 26.).child(m.status.clone()))
            .child(
                rect(26., 138., 598., 204.)
                    .border_1()
                    .border_color(rgb(0x808080))
                    .rounded(px(3.))
                    .overflow_hidden()
                    .child(
                        div()
                            .relative()
                            .size_full()
                            .id("report")
                            .tab_index(0)
                            .px(px(12.))
                            .py(px(9.))
                            .child(Label::new(m.details.clone()).selectable(true))
                            .overflow_y_scrollbar(),
                    ),
            )
            .child(rect(26., 374., 339., 28.).child("本机处理   ·   只读诊断，原件保持不变"))
            .child(
                action("pick", 370., 144., "选择文件…", &self.pick, m.busy())
                    .on_click(cx.listener(|this, _, _, cx| this.choose(cx))),
            )
            .child(
                action("close", 526., 98., "关闭", &self.close, false)
                    .on_click(|_, window, _| window.remove_window()),
            )
    }
}

pub fn run(job: Request) -> io::Result<()> {
    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            cx.on_window_closed(|cx, _| {
                if cx.windows().is_empty() {
                    cx.quit()
                }
            })
            .detach();
            let bounds = Bounds::centered(None, size(px(650.), px(430.)), cx);
            let opts = WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                titlebar: Some(TitlebarOptions {
                    title: Some("xlfix  ·  工作簿诊断".into()),
                    ..Default::default()
                }),
                is_resizable: false,
                ..Default::default()
            };
            let task = gpui_kit::open_window(opts, cx, move |window, cx| {
                cx.new(|cx| {
                    let view = Diagnostics {
                        model: Model::new(job),
                        pick: cx.focus_handle(),
                        close: cx.focus_handle(),
                    };
                    view.pick.focus(window, cx);
                    view.watch(cx);
                    view
                })
            });
            cx.spawn(async move |cx| {
                if task.await.is_err() {
                    error();
                    cx.update(|cx| cx.quit());
                }
            })
            .detach();
        });
    Ok(())
}
