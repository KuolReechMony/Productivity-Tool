//! Feeds: soccer, F1, the calendar of both, films and weather. The tables are the shared ones
//! with a bar of filters above them; matches, race weekends and films have a right panel of their
//! own, and Weather a forecast instead of the table.

mod episodes;
mod f1;
mod film_form;
mod films;
mod groups;
mod soccer;
mod weather;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::{Duration, Instant};

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, FontWeight, SharedString, Stateful, Window, div, px};
use idazmahai_core::time::Timestamp;
use idazmahai_engine::action::Action;
use idazmahai_engine::feeds::call::Source;
use idazmahai_engine::form::Form;
use idazmahai_engine::modules::feeds::updated;
use idazmahai_engine::modules::weather::places;
use idazmahai_engine::screen::Item;

use super::{ModuleUi, Setting};
use crate::form::OwnInput;
use crate::keys;
use crate::shell::Shell;
use crate::theme::*;
use crate::widgets::*;

/// How long "Updated 4 min ago" is kept before it is looked up again.
const FRESH: Duration = Duration::from_secs(2);

/// What a right panel was drawn from, kept while the row it belongs to stays the same.
struct Memo<T>(RefCell<Option<(Item, Rc<T>)>>);

impl<T> Default for Memo<T> {
    fn default() -> Self {
        Self(RefCell::new(None))
    }
}

impl<T> Memo<T> {
    /// The data for `item`, read with `load` if the row isn't the one it was last read for.
    fn get(&self, item: &Item, load: impl FnOnce() -> Option<T>) -> Option<Rc<T>> {
        if let Some((_, t)) = self.0.borrow().as_ref().filter(|(i, _)| i == item) {
            return Some(t.clone());
        }
        let t = Rc::new(load()?);
        *self.0.borrow_mut() = Some((item.clone(), t.clone()));
        Some(t)
    }

    fn clear(&self) {
        *self.0.borrow_mut() = None;
    }
}

/// When a tab's feeds were last updated, and when that was looked up.
type Updated = Option<(&'static str, Instant, Option<Timestamp>)>;

/// Feeds, on top of the shared layout.
#[derive(Default)]
pub struct Ui {
    game: Memo<soccer::Card>,
    weekend: Memo<f1::Card>,
    film: Memo<films::Card>,
    episodes: episodes::Picker,
    updated: RefCell<Updated>,
    groups: groups::Scroll,
}

impl ModuleUi for Ui {
    fn icon(&self) -> &'static str {
        "rss_feed"
    }
    fn title(&self) -> &'static str {
        "Feeds"
    }
    fn main(&self, shell: &mut Shell, _: &mut Window, cx: &mut Context<Shell>) -> Option<AnyElement> {
        match shell.view_name() {
            "Weather" => Some(weather::forecast(shell, cx)),
            "Calendar" | "Following" => groups::table(shell, &self.groups, cx),
            _ => None,
        }
    }
    fn toolbar(&self, shell: &mut Shell, _: &mut Window, cx: &mut Context<Shell>) -> Option<AnyElement> {
        let count = |n: usize, one: &str| format!("{n} {one}{}", if n == 1 { "" } else { "s" });
        let rows = shell.ws.rows.len();
        let left = match shell.view_name() {
            "Soccer" => soccer::filter(shell, cx),
            "Calendar" => by_status(shell, &["Soccer", "F1"], cx),
            "Films" => by_status(shell, &["To watch", "Watching", "Watched"], cx),
            "Weather" => weather::units(shell, cx),
            "Following" => note(count(rows, "team")),
            "F1" => note(format!("{} season · {}", shell.ws.clock().today().year(), count(rows, "round"))),
            _ => return None,
        };
        let right = if shell.view_name() == "Films" {
            press("add-film", "Add film", Action::New, cx)
        } else {
            let at = self.updated(shell).map(|t| div().font_family(MONO).text_color(dim()).child(ago(shell, t)));
            div().flex().items_center().gap_3().children(at).child(press("sync", "Sync", Action::Sync, cx))
        };
        Some(
            div()
                .flex()
                .flex_none()
                .items_center()
                .justify_between()
                .gap_4()
                .h(px(44.))
                .px_4()
                .border_b_1()
                .border_color(line())
                .text_size(px(12.))
                .child(left)
                .child(right)
                .into_any_element(),
        )
    }
    fn details(&self, shell: &mut Shell, item: &Item, _: &mut Window, cx: &mut Context<Shell>) -> Option<AnyElement> {
        let db = shell.ws.db();
        match shell.view_name() {
            "Soccer" => {
                let card = self.game.get(item, || soccer::load(db, item.id))?;
                Some(soccer::panel(shell, &card))
            }
            "F1" => {
                let card = self.weekend.get(item, || f1::load(db, item.id))?;
                Some(f1::panel(shell, &card))
            }
            "Films" => {
                let card = self.film.get(item, || films::load(db, item.id))?;
                Some(films::panel(shell, item, &card, &self.episodes, cx))
            }
            "Weather" => Some(weather::panel(shell, item)),
            _ => None,
        }
    }
    fn run(&self, shell: &mut Shell, a: Action, _: &mut Window, cx: &mut Context<Shell>) -> bool {
        let film = shell.ws.selected().filter(|_| shell.view_name() == "Films").cloned();
        let Some((_, Some(facts))) = film.as_ref().and_then(|i| films::load(shell.ws.db(), i.id)) else { return false };
        match (a, film) {
            (Action::PickEpisodes, Some(i)) => self.episodes.open(i.id, None, shell),
            (Action::OpenTrailer, _) => cx.open_url(&facts.trailer_link()),
            _ => return false,
        }
        true
    }
    fn bottom(&self, shell: &mut Shell, _: &mut Window, cx: &mut Context<Shell>) -> Option<AnyElement> {
        self.episodes.bottom(shell, cx)
    }
    fn bottom_key(&self, shell: &mut Shell, key: &str, _: &mut Window, _: &mut Context<Shell>) -> Option<bool> {
        self.episodes.key(shell, key)
    }
    fn input(&self, form: &Form, i: usize, window: &mut Window, cx: &mut Context<Shell>) -> Option<Rc<dyn OwnInput>> {
        film_form::input(form, i, window, cx)
    }
    fn form_body(&self, shell: &Shell, cx: &mut Context<Shell>) -> Option<AnyElement> {
        film_form::body(shell, cx)
    }
    fn settings(&self, shell: &Shell) -> Vec<Setting> {
        let used = places(&shell.ws.cx()).unwrap_or_default().into_iter().find(|p| p.used);
        vec![Setting {
            name: "Weather place",
            about: "The saved place the forecast is for. Places are kept in Me → Places.",
            value: used.map_or_else(|| "Not set".into(), |p| p.name),
        }]
    }
    fn press_setting(&self, shell: &mut Shell, _: usize, window: &mut Window, cx: &mut Context<Shell>) {
        let next = shell.ws.ask_weather_place();
        shell.follow(next, window, cx);
    }
    fn locked(&self) {
        self.game.clear();
        self.weekend.clear();
        self.film.clear();
        self.episodes.close();
    }
    fn key(&self, shell: &mut Shell, key: &str, window: &mut Window, cx: &mut Context<Shell>) -> bool {
        match (shell.view_name(), key) {
            // In the other tabs `f` goes through the statuses; matches are chosen by list.
            ("Soccer", "f") => shell.run(Action::CycleMatches, window, cx),
            // The days are side by side, so left and right move between them.
            ("Weather", "h" | "k") => shell.select(shell.ws.cursor.saturating_sub(1), cx),
            ("Weather", "l" | "j") => shell.select(shell.ws.cursor + 1, cx),
            _ => return false,
        }
        true
    }
}

impl Ui {
    /// When the feeds behind the current tab last came in.
    fn updated(&self, shell: &Shell) -> Option<Timestamp> {
        let tab = shell.view_name();
        let mut kept = self.updated.borrow_mut();
        if let Some((_, _, t)) = kept.filter(|(k, at, _)| *k == tab && at.elapsed() < FRESH) {
            return t;
        }
        let of: &[Source] = match tab {
            "F1" => &[Source::F1],
            "Calendar" => &[Source::Soccer, Source::F1],
            "Weather" => &[Source::Weather],
            _ => &[Source::Soccer],
        };
        let t = updated(shell.ws.db(), of);
        *kept = Some((tab, Instant::now(), t));
        t
    }
}

/// `Updated 4 min ago`.
fn ago(shell: &Shell, t: Timestamp) -> String {
    let mins = (shell.ws.clock().now().as_second() - t.as_second()).max(0) / 60;
    match mins {
        0 => "Updated just now".into(),
        1..60 => format!("Updated {mins} min ago"),
        60..2880 => format!("Updated {} h ago", mins / 60),
        _ => format!("Updated {} days ago", mins / 1440),
    }
}

/// `text`, small and dim, at the left of the toolbar.
fn note(text: String) -> Div {
    div().font_family(MONO).text_color(dim()).child(text)
}

/// A button that runs `a`, with its key.
fn press(id: &'static str, label: &'static str, a: Action, cx: &mut Context<Shell>) -> Div {
    div().child(
        button(id, label, &keys::shown(keys::key(a)), Btn::Plain)
            .on_click(cx.listener(move |s, _, window, cx| s.run(a, window, cx))),
    )
}

/// One of a few choices, of which one is on.
fn chip(id: (&'static str, usize), label: impl Into<SharedString>, on: bool) -> Stateful<Div> {
    div()
        .id(id)
        .flex_none()
        .px_2()
        .py(px(3.))
        .rounded(px(4.))
        .border_1()
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer()
        .map(|d| {
            if on {
                d.bg(accent()).border_color(accent()).text_color(bg())
            } else {
                d.bg(raised()).border_color(line()).text_color(dim()).hover(|s| s.text_color(fg()))
            }
        })
        .child(label.into())
}

/// All, or only the rows with one of these statuses.
fn by_status(shell: &Shell, statuses: &[&'static str], cx: &mut Context<Shell>) -> Div {
    let now = shell.ws.status_filter.clone();
    let all = std::iter::once(None).chain(statuses.iter().copied().map(Some));
    div().flex().gap_1().children(all.enumerate().map(|(i, s)| {
        chip(("filter", i), s.unwrap_or("All"), now.as_deref() == s).on_click(cx.listener(move |shell, _, _, cx| {
            if shell.ws.form.is_none() {
                shell.ws.set_status_filter(s.map(String::from));
                shell.select(0, cx);
            }
        }))
    }))
}

/// The bar at the top of a right panel.
fn head(left: impl IntoElement, right: impl IntoElement) -> Div {
    div()
        .flex()
        .flex_none()
        .items_center()
        .justify_between()
        .gap_3()
        .h(px(51.))
        .px_4()
        .bg(bar())
        .border_b_1()
        .border_color(line())
        .child(left)
        .child(right)
}

/// A right panel: its bar, and blocks that scroll under it.
fn sheet(shell: &Shell, head: Div, blocks: impl IntoIterator<Item = AnyElement>) -> AnyElement {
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
                .children(blocks),
        )
        .into_any_element()
}

/// A label with its value to the right of it.
fn pair(label: impl Into<SharedString>, value: impl Into<SharedString>) -> Div {
    let value = value.into();
    div()
        .flex()
        .gap_2()
        .text_size(px(12.))
        .child(div().w(px(114.)).flex_none().text_color(dim()).child(label.into()))
        .child(div().flex_1().min_w_0().when(is_figure(&value), |d| d.font_family(MONO)).child(value))
}

/// A line of a list in a right panel.
fn entry() -> Div {
    div().flex().items_center().gap_3().min_h(px(25.)).border_b_1().border_color(line()).text_size(px(12.))
}

/// Something said in place of data that isn't there.
fn aside(text: impl Into<SharedString>) -> Div {
    div().text_size(px(12.)).text_color(faint()).child(text.into())
}
