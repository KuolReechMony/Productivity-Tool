use gpui_kit::*;
struct A;
impl Render for A {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().bg(rgb(0x0e0e10)).text_color(rgb(0xffffff)).child("hello")
    }
}
fn main() {
    gpui_kit::application().with_assets(gpui_kit::assets::Assets).run(|cx| {
        gpui_kit::init(cx);
        gpui_kit::open_window(WindowOptions::default(), cx, |_, cx| cx.new(|_| A)).detach_and_log_err(cx);
    });
}
