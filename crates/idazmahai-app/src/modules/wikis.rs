//! Wikis: a page is read over half of the window, and written in Markdown in the form, with
//! buttons for its signs and a preview.

use std::cell::Cell;
use std::ops::Range;
use std::rc::Rc;

use gpui_kit::component::input::{Editor, EditorState, InputEvent};
use gpui_kit::component::text::{TextView, TextViewStyle};
use gpui_kit::prelude::*;
use gpui_kit::{
    AnyElement, Context, Div, Entity, FontWeight, ScrollHandle, StyleRefinement, Subscription, Window, div, px,
    relative,
};
use idazmahai_core::settings::Module;
use idazmahai_engine::action::Action;
use idazmahai_engine::form::{Field, Form};
use idazmahai_engine::modules::wikis;
use idazmahai_engine::screen::{Detail, Item, Tone};

use super::{DETAILS, ModuleUi};
use crate::form::{Look, OwnInput};
use crate::keys;
use crate::shell::Shell;
use crate::theme::*;
use crate::widgets::*;

/// The form's field with the page itself.
const NOTES: usize = 1;
/// How far an arrow key scrolls the preview.
const SCROLL: f32 = 40.;

/// What the editor shows.
#[derive(Clone, Copy, PartialEq, Eq, Default)]
enum Mode {
    /// The Markdown.
    #[default]
    Edit,
    /// The Markdown and the page side by side.
    Split,
    /// The page.
    Preview,
}

const MODES: [(Mode, &str); 3] = [(Mode::Edit, "Edit"), (Mode::Split, "Split"), (Mode::Preview, "Preview")];

/// A button of the editor.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Sign {
    Heading,
    Bold,
    Italic,
    Code,
    List,
    Link,
    Table,
}

const SIGNS: [(Sign, &str, &str); 7] = [
    (Sign::Heading, "H2", "alt-h"),
    (Sign::Bold, "B", "ctrl-b"),
    (Sign::Italic, "I", "ctrl-i"),
    (Sign::Code, "</>", "alt-c"),
    (Sign::List, "List", "alt-l"),
    (Sign::Link, "Link", "alt-k"),
    (Sign::Table, "Table", "alt-t"),
];
/// Goes to the next [`Mode`].
const MODE_KEY: &str = "alt-p";

const TABLE: &str = "| Column | Column |\n| --- | --- |\n|  |  |\n";

/// Puts a sign around or before `sel` of `text`, or takes it away if it is there already.
/// Returns what to replace, by what, and what to select in the result.
fn write(text: &str, sel: Range<usize>, sign: Sign) -> (Range<usize>, String, Range<usize>) {
    let chosen = &text[sel.clone()];
    let around = |open: &str, close: &str, empty: &str| {
        let (before, after) = (&text[..sel.start], &text[sel.end..]);
        // `*` inside `**` is bold, not italic.
        let bold = open == "*" && before.ends_with("**") && !before.ends_with("***");
        if !chosen.is_empty() && before.ends_with(open) && after.starts_with(close) && !bold {
            let start = sel.start - open.len();
            return (start..sel.end + close.len(), chosen.to_string(), start..start + chosen.len());
        }
        let inner = if chosen.is_empty() { empty } else { chosen };
        let start = sel.start + open.len();
        (sel.clone(), format!("{open}{inner}{close}"), start..start + inner.len())
    };
    let before_lines = |mark: &str| {
        let start = text[..sel.start].rfind('\n').map_or(0, |i| i + 1);
        let end = text[sel.end..].find('\n').map_or(text.len(), |i| sel.end + i);
        let lines: Vec<&str> = text[start..end].split('\n').collect();
        let there = lines.iter().all(|l| l.starts_with(mark));
        let new: Vec<String> = lines
            .iter()
            .map(|l| {
                if there {
                    l[mark.len()..].to_string()
                } else {
                    format!("{mark}{}", l.trim_start_matches('#').trim_start())
                }
            })
            .collect();
        let new = new.join("\n");
        let end_of = start + new.len();
        // One line: keep typing at its end. More: keep them selected.
        let select = if lines.len() == 1 { end_of..end_of } else { start..end_of };
        (start..end, new, select)
    };
    match sign {
        Sign::Heading => before_lines("## "),
        Sign::List => before_lines("- "),
        Sign::Bold => around("**", "**", "bold"),
        Sign::Italic => around("*", "*", "italic"),
        Sign::Code if chosen.contains('\n') => around("```\n", "\n```", ""),
        Sign::Code => around("`", "`", "code"),
        Sign::Link => {
            let name = if chosen.is_empty() { "text" } else { chosen };
            let url = sel.start + name.len() + 3;
            (sel.clone(), format!("[{name}](https://)"), url..url + "https://".len())
        }
        Sign::Table => {
            let end = text[sel.end..].find('\n').map_or(text.len(), |i| sel.end + i);
            let line = text[..end].rfind('\n').map_or(0, |i| i + 1);
            // A table needs an empty line above it.
            let gap = if text[line..end].trim().is_empty() { "" } else { "\n\n" };
            let first = end + gap.len() + 2;
            (end..end, format!("{gap}{TABLE}"), first..first + "Column".len())
        }
    }
}

/// How a page looks.
fn page_style() -> TextViewStyle {
    TextViewStyle::default().table_head(StyleRefinement::default().text_color(dim()))
}

/// The page editor.
struct Page {
    state: Entity<EditorState>,
    /// Set by [`Ui`] before the form opens.
    mode: Rc<Cell<Mode>>,
    scroll: ScrollHandle,
    _changes: Subscription,
}

impl Page {
    fn new(f: &Field, mode: Rc<Cell<Mode>>, window: &mut Window, cx: &mut Context<Shell>) -> Self {
        let text = f.value().unwrap_or_default().to_string();
        let state = cx.new(|cx| {
            EditorState::new(window, cx)
                .line_number(true)
                .soft_wrap(true)
                .placeholder("Write in Markdown")
                .default_value(text)
        });
        let changes = cx.subscribe_in(&state, window, |s: &mut Shell, state, e: &InputEvent, window, cx| match e {
            InputEvent::Focus => {
                s.reach_field(NOTES);
                cx.notify();
            }
            InputEvent::Change => {
                let text = state.read(cx).value().to_string();
                s.type_field(NOTES, &text, window, cx);
            }
            _ => {}
        });
        Self { state, mode, scroll: ScrollHandle::new(), _changes: changes }
    }

    fn show(&self, mode: Mode, window: &mut Window, cx: &mut Context<Shell>) {
        self.mode.set(mode);
        self.focus(window, cx);
        cx.notify();
    }

    fn sign(state: &Entity<EditorState>, sign: Sign, window: &mut Window, cx: &mut Context<Shell>) {
        state.update(cx, |s, cx| {
            let (range, new, select) = write(&s.value(), s.selected_range(), sign);
            s.set_selected_range(range, cx);
            s.replace(new, window, cx);
            s.set_selected_range(select, cx);
            s.focus(window, cx);
        });
    }

    fn bar(&self, cx: &mut Context<Shell>) -> Div {
        let mode = self.mode.get();
        let signs = SIGNS.iter().map(|&(sign, name, key)| {
            let state = self.state.clone();
            div()
                .id(("sign", sign as usize))
                .flex()
                .flex_none()
                .items_center()
                .gap_1()
                .px(px(6.))
                .py(px(2.))
                .rounded(px(3.))
                .cursor_pointer()
                .hover(|s| s.bg(raised()))
                .child(
                    div()
                        .when(sign == Sign::Bold, |d| d.font_weight(FontWeight::BOLD))
                        .when(sign == Sign::Italic, |d| d.italic())
                        .child(name),
                )
                .child(div().font_family(MONO).text_size(px(10.)).text_color(faint()).child(keys::shown(key)))
                .on_click(cx.listener(move |s, _, window, cx| {
                    s.reach_field(NOTES);
                    Self::sign(&state, sign, window, cx);
                }))
        });
        let modes = MODES.iter().enumerate().map(|(i, &(m, name))| {
            let (cell, state) = (self.mode.clone(), self.state.clone());
            div()
                .id(("mode", i))
                .px_2()
                .py(px(1.))
                .rounded(px(3.))
                .cursor_pointer()
                .map(|d| if m == mode { d.bg(selected()).text_color(accent()) } else { d.text_color(dim()) })
                .child(name)
                .on_click(cx.listener(move |s, _, window, cx| {
                    cell.set(m);
                    s.reach_field(NOTES);
                    if m == Mode::Preview {
                        window.blur(cx);
                    } else {
                        state.update(cx, |s, cx| s.focus(window, cx));
                    }
                    cx.notify();
                }))
        });
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_between()
            .gap_2()
            .px_1()
            .py(px(3.))
            .bg(bar())
            .border_b_1()
            .border_color(line())
            .text_size(px(12.))
            .child(div().flex().flex_wrap().when(mode != Mode::Preview, |d| d.children(signs)))
            .child(
                div()
                    .flex()
                    .flex_none()
                    .items_center()
                    .gap(px(2.))
                    .child(
                        div()
                            .pr_1()
                            .font_family(MONO)
                            .text_size(px(10.))
                            .text_color(faint())
                            .child(keys::shown(MODE_KEY)),
                    )
                    .children(modes),
            )
    }
}

impl OwnInput for Page {
    fn render(&self, _: &Shell, _: usize, look: Look, cx: &mut Context<Shell>) -> AnyElement {
        let mode = self.mode.get();
        let text = self.state.read(cx).value().to_string();
        let editor = (mode != Mode::Preview).then(|| {
            div()
                .flex_1()
                .min_w_0()
                .h_full()
                .font_family(MONO)
                .child(Editor::new(&self.state).appearance(false).bordered(false).h(relative(1.)))
        });
        let page = (mode != Mode::Edit).then(|| {
            div()
                .id("preview")
                .flex_1()
                .min_w_0()
                .h_full()
                .overflow_y_scroll()
                .track_scroll(&self.scroll)
                .p_3()
                .bg(panel())
                .when(mode == Mode::Split, |d| d.border_l_1().border_color(line()))
                .child(TextView::markdown("preview-text", text).selectable(true).style(page_style()))
        });
        div()
            .flex_1()
            .min_h(px(180.))
            .flex()
            .flex_col()
            .overflow_hidden()
            .rounded(px(4.))
            .border_1()
            .border_color(look.border())
            .bg(if look.bad { error_bg() } else { raised() })
            .child(self.bar(cx))
            .child(div().flex_1().min_h_0().flex().children(editor).children(page))
            .into_any_element()
    }

    fn focus(&self, window: &mut Window, cx: &mut Context<Shell>) {
        if self.mode.get() == Mode::Preview {
            window.blur(cx);
        } else {
            self.state.update(cx, |s, cx| s.focus(window, cx));
        }
    }

    fn key(&self, _: &mut Shell, _: usize, key: &str, window: &mut Window, cx: &mut Context<Shell>) -> bool {
        let mode = self.mode.get();
        if key == MODE_KEY {
            let i = MODES.iter().position(|m| m.0 == mode).unwrap_or_default();
            self.show(MODES[(i + 1) % MODES.len()].0, window, cx);
            return true;
        }
        if mode == Mode::Preview {
            let by = match key {
                "up" | "k" => SCROLL,
                "down" | "j" => -SCROLL,
                "pageup" => SCROLL * 10.,
                "pagedown" | "space" => -SCROLL * 10.,
                _ => return false,
            };
            let mut at = self.scroll.offset();
            at.y = (at.y + px(by)).clamp(-self.scroll.max_offset().y, px(0.));
            self.scroll.set_offset(at);
            return true;
        }
        match SIGNS.iter().find(|s| s.2 == key) {
            Some(s) => Self::sign(&self.state, s.0, window, cx),
            None => return false,
        }
        true
    }
}

/// Wikis, on top of the shared layout.
#[derive(Default)]
pub struct Ui {
    mode: Rc<Cell<Mode>>,
}

impl ModuleUi for Ui {
    fn icon(&self) -> &'static str {
        "menu_book"
    }
    fn title(&self) -> &'static str {
        "Wikis"
    }

    fn run(&self, shell: &mut Shell, a: Action, _: &mut Window, _: &mut Context<Shell>) -> bool {
        // A form opens in the chosen mode.
        if matches!(a, Action::New | Action::Edit) {
            let chosen = shell.ws.options.get(Module::Wikis, wikis::EDITOR).unwrap_or_default();
            self.mode.set(MODES.iter().find(|m| m.1 == chosen).map_or(Mode::Edit, |m| m.0));
        }
        false
    }

    fn details_share(&self, shell: &Shell) -> f32 {
        // Half of the window to read; as usual beside the form.
        if shell.view_name() == "Pages" && shell.ws.form.is_none() { 0.5 } else { DETAILS }
    }

    fn details(&self, shell: &mut Shell, item: &Item, _: &mut Window, cx: &mut Context<Shell>) -> Option<AnyElement> {
        if shell.view_name() != "Pages" {
            return None;
        }
        let page = item.details.iter().find_map(|d| match d {
            Detail::Markdown(m) => Some(m.clone()),
            _ => None,
        })?;
        let figures = item.details.iter().filter_map(|d| match d {
            Detail::Kv(k, v, _) => Some(figure(k.clone(), v.clone(), Tone::Fg)),
            _ => None,
        });
        let actions = [(Action::Edit, "edit"), (Action::New, "new")];
        let head = shell.head(item, None, &actions, Some(Action::Edit), cx);
        Some(
            div()
                .size_full()
                .flex()
                .flex_col()
                .child(head)
                .child(
                    div()
                        .id("details")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .track_scroll(&shell.details_scroll)
                        .p_4()
                        .flex()
                        .flex_col()
                        .gap_4()
                        .child(
                            div()
                                .text_size(px(18.))
                                .line_height(px(24.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(item.title.clone()),
                        )
                        .child(
                            TextView::markdown(("page", item.id.0.as_u128() as usize), page)
                                .selectable(true)
                                .style(page_style()),
                        )
                        .child(div().flex().gap_3().pt_4().border_t_1().border_color(line()).children(figures))
                        .children(shell.attached_counts(cx))
                        .children(shell.history()),
                )
                .into_any_element(),
        )
    }

    fn input(&self, form: &Form, i: usize, window: &mut Window, cx: &mut Context<Shell>) -> Option<Rc<dyn OwnInput>> {
        (i == NOTES).then(|| Rc::new(Page::new(&form.fields[i], self.mode.clone(), window, cx)) as Rc<dyn OwnInput>)
    }

    fn form_body(&self, shell: &Shell, cx: &mut Context<Shell>) -> Option<AnyElement> {
        let mut field = |i: usize| shell.form_field(i, cx);
        Some(
            div()
                .flex_1()
                // A long page scrolls in the editor, not with the form.
                .min_h(px(340.))
                .flex()
                .flex_col()
                .gap_2()
                .child(field(0))
                .child(field(NOTES).flex_1().min_h_0())
                .child(div().flex().gap_3().children([2, 3].map(|i| div().flex_1().min_w_0().child(field(i)))))
                .into_any_element(),
        )
    }

    fn form_share(&self, _: &Shell) -> Option<f32> {
        Some(0.78)
    }
}

#[cfg(test)]
mod tests {
    use super::{Sign, write};

    /// `text` after `sign`, with what is selected before and after between `‹` and `›`.
    fn after(text: &str, sign: Sign) -> String {
        let start = text.find('‹').unwrap();
        let end = text.find('›').unwrap() - '‹'.len_utf8();
        let text = text.replace(['‹', '›'], "");
        let (range, new, sel) = write(&text, start..end, sign);
        let mut out = text;
        out.replace_range(range, &new);
        out.insert(sel.end, '›');
        out.insert(sel.start, '‹');
        out
    }

    #[test]
    fn signs_go_on_and_off() {
        assert_eq!(after("a ‹b› c", Sign::Bold), "a **‹b›** c");
        assert_eq!(after("a **‹b›** c", Sign::Bold), "a ‹b› c");
        assert_eq!(after("a **‹b›** c", Sign::Italic), "a ***‹b›*** c");
        assert_eq!(after("a ‹›", Sign::Italic), "a *‹italic›*");
        assert_eq!(after("x\nHea‹›ding\ny", Sign::Heading), "x\n## Heading‹›\ny");
        assert_eq!(after("## Head‹›ing", Sign::Heading), "Heading‹›");
        assert_eq!(after("‹one\ntwo›", Sign::List), "‹- one\n- two›");
        assert_eq!(after("‹- one\n- two›", Sign::List), "‹one\ntwo›");
        assert_eq!(after("‹let a;\nlet b;›", Sign::Code), "```\n‹let a;\nlet b;›\n```");
        assert_eq!(after("see ‹docs›", Sign::Link), "see [docs](‹https://›)");
        assert_eq!(after("‹›", Sign::Table), "| ‹Column› | Column |\n| --- | --- |\n|  |  |\n");
        assert!(after("é‹›", Sign::Table).starts_with("é\n\n| ‹Column›"));
    }
}
