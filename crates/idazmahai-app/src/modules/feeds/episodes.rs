//! Films: the seasons of a series with how much of each was watched, and the box of numbered
//! circles to pick the watched episodes of one from.

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, App, ClickEvent, Context, FontWeight, Window, div, px};
use idazmahai_core::Id;
use idazmahai_core::feeds::{Episode, FilmEntry, Season};
use idazmahai_engine::modules::feeds::{FilmFacts, film_card};

use super::chip;
use crate::details::block;
use crate::shell::Shell;
use crate::theme::*;
use crate::widgets::*;

/// How wide a circle is, with the space after it.
const CIRCLE: f32 = 30.;

/// What pressing something does to the box.
type Change = Box<dyn Fn(&Picker, &mut Shell)>;
/// It, ready for `on_click`.
type Press = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// The open box.
#[derive(Clone)]
struct Open {
    film: Id,
    title: String,
    seasons: Vec<Season>,
    /// Which of `seasons` is shown.
    at: usize,
    /// The episode the keys are on, from 1.
    cursor: u16,
    /// What was watched of the season shown, by episode.
    watched: Vec<bool>,
}

impl Open {
    fn read(&mut self, e: &FilmEntry) {
        let s = self.seasons[self.at];
        self.watched = (1..=s.episodes).map(|episode| e.has_watched(Episode { season: s.number, episode })).collect();
    }
    fn done(&self) -> usize {
        self.watched.iter().filter(|w| **w).count()
    }
}

/// Which box is open, if one is.
#[derive(Default, Clone)]
pub struct Picker(Rc<RefCell<Option<Open>>>);

impl Picker {
    /// Opens the box for a season of the series `film`: the one asked for by number, or the first
    /// that isn't finished.
    pub fn open(&self, film: Id, season: Option<u16>, shell: &Shell) {
        let Some((e, Some(f))) = film_card(shell.ws.db(), film).ok().flatten() else { return };
        if f.seasons.is_empty() {
            return;
        }
        let progress = e.progress(&f.seasons);
        let at = match season {
            Some(n) => progress.iter().position(|p| p.season == n),
            None => progress.iter().position(|p| p.watched < p.total),
        };
        let mut o = Open { film, title: f.title, seasons: f.seasons, at: at.unwrap_or(0), cursor: 1, watched: vec![] };
        o.read(&e);
        o.cursor = o.watched.iter().position(|w| !w).map_or(1, |i| i as u16 + 1);
        *self.0.borrow_mut() = Some(o);
    }

    pub fn close(&self) {
        *self.0.borrow_mut() = None;
    }

    /// Changes the shown season with `f` and saves it.
    fn change(&self, shell: &mut Shell, f: impl FnOnce(&mut Open)) {
        let Some(mut o) = self.0.borrow().clone() else { return };
        f(&mut o);
        let watched: Vec<u16> = (1..).zip(&o.watched).filter(|(_, w)| **w).map(|(n, _)| n).collect();
        match shell.ws.set_episodes(o.film, o.seasons[o.at].number, &watched) {
            Ok(()) => *self.0.borrow_mut() = Some(o),
            Err(e) => shell.ws.toast(e, true),
        }
    }

    fn show(&self, shell: &Shell, at: usize) {
        let open = self.0.borrow().as_ref().map(|o| (o.film, o.seasons.get(at).map(|s| s.number)));
        if let Some((film, Some(season))) = open {
            self.open(film, Some(season), shell);
        }
    }

    /// The seasons in the right panel, each with how much of it was watched. Pressing one opens
    /// its box.
    pub fn seasons(&self, e: &FilmEntry, f: &FilmFacts, cx: &mut Context<Shell>) -> AnyElement {
        let film = e.meta.id;
        let shown = self.0.borrow().as_ref().filter(|o| o.film == film).map(|o| o.seasons[o.at].number);
        let rows = e.progress(&f.seasons).into_iter().enumerate().map(|(i, p)| {
            let (me, done) = (self.clone(), p.watched >= p.total);
            let share = f32::from(p.watched) / f32::from(p.total.max(1));
            let color = if done { ok() } else { fg() };
            div()
                .id(("season", i))
                .flex()
                .items_center()
                .gap_3()
                .min_h(px(27.))
                .px_2()
                .border_b_1()
                .border_color(line())
                .text_size(px(12.))
                .cursor_pointer()
                .when(shown == Some(p.season), |d| d.bg(selected()))
                .hover(|s| s.bg(raised()))
                .child(div().w(px(70.)).flex_none().child(format!("Season {}", p.season)))
                .child(div().flex_1().child(meter(share, idazmahai_engine::screen::Tone::Ok)))
                .child(div().font_family(MONO).text_color(color).child(format!("{}/{}", p.watched, p.total)))
                .on_click(cx.listener(move |s, _, _, cx| {
                    if s.ws.form.is_none() {
                        me.open(film, Some(p.season), s);
                        cx.notify();
                    }
                }))
        });
        block("Episodes watched").gap_0().children(rows).into_any_element()
    }

    pub fn key(&self, shell: &mut Shell, key: &str) -> Option<bool> {
        let o = self.0.borrow().clone().filter(|_| shell.view_name() == "Films")?;
        let last = o.watched.len() as u16;
        let step = |to: u16| {
            if let Some(o) = self.0.borrow_mut().as_mut() {
                o.cursor = to.clamp(1, last.max(1));
            }
        };
        match key {
            "left" | "h" => step(o.cursor.saturating_sub(1)),
            "right" | "l" => step(o.cursor + 1),
            "home" => step(1),
            "end" | "G" => step(last),
            "up" | "k" => self.show(shell, o.at.saturating_sub(1)),
            "down" | "j" => self.show(shell, o.at + 1),
            "space" => self.change(shell, |o| toggle(o, o.cursor)),
            "enter" => self.change(shell, |o| o.watched.iter_mut().take(o.cursor.into()).for_each(|w| *w = true)),
            "a" => self.change(shell, all),
            "escape" | "s" => self.close(),
            // The box has the keys, but the window's own still work.
            k => return Some(!k.starts_with("ctrl-")),
        }
        Some(true)
    }

    fn press(&self, f: Change, cx: &Context<Shell>) -> Press {
        let me = self.clone();
        Box::new(cx.listener(move |s, _, _, cx| {
            f(&me, s);
            cx.notify();
        }))
    }

    /// The box itself.
    pub fn bottom(&self, shell: &Shell, cx: &mut Context<Shell>) -> Option<AnyElement> {
        let o = self.0.borrow().clone().filter(|_| shell.view_name() == "Films")?;
        let cx = &*cx;
        let seasons = o.seasons.iter().enumerate().map(|(i, s)| {
            chip(("box-season", i), format!("Season {}", s.number), i == o.at)
                .on_click(self.press(Box::new(move |me, s| me.show(s, i)), cx))
        });
        let circles = (1..).zip(&o.watched).map(|(n, w): (u16, &bool)| {
            div()
                .id(("episode", usize::from(n)))
                .flex()
                .items_center()
                .justify_center()
                .size(px(CIRCLE))
                .rounded_full()
                .border_1()
                .font_family(MONO)
                .text_size(px(12.))
                .cursor_pointer()
                .map(|d| match w {
                    true => d.bg(ok()).border_color(ok()).text_color(bg()),
                    false => d.bg(raised()).border_color(line()).text_color(dim()).hover(|s| s.border_color(ok())),
                })
                .when(n == o.cursor, |d| d.border_color(fg()).border_2())
                .child(n.to_string())
                .on_click(self.press(
                    Box::new(move |me, s| {
                        me.change(s, |o| {
                            o.cursor = n;
                            toggle(o, n);
                        });
                    }),
                    cx,
                ))
        });
        let every = o.done() == o.watched.len();
        Some(
            div()
                .flex_none()
                .flex()
                .flex_col()
                .gap_3()
                .px_4()
                .py_3()
                .bg(bar())
                .border_t_1()
                .border_color(line())
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .gap_4()
                        .child(
                            div()
                                .flex()
                                .min_w_0()
                                .items_center()
                                .gap_3()
                                .child(
                                    div()
                                        .min_w_0()
                                        .truncate()
                                        .text_size(px(15.))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(o.title.clone()),
                                )
                                .child(
                                    div()
                                        .flex_none()
                                        .font_family(MONO)
                                        .text_color(if every { ok() } else { dim() })
                                        .child(format!("{}/{}", o.done(), o.watched.len())),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .flex_none()
                                .gap_2()
                                .child(
                                    button("box-all", if every { "None" } else { "All" }, "a", Btn::Plain)
                                        .on_click(self.press(Box::new(|me, s| me.change(s, all)), cx)),
                                )
                                .child(
                                    button("box-close", "Done", "Esc", Btn::Main)
                                        .on_click(self.press(Box::new(|me, _| me.close()), cx)),
                                ),
                        ),
                )
                .child(
                    div()
                        .id("box-seasons")
                        .flex()
                        .flex_wrap()
                        .gap_1()
                        .text_size(px(12.))
                        .max_h(px(80.))
                        .overflow_y_scroll()
                        .children(seasons),
                )
                .child(
                    div()
                        .id("box-episodes")
                        .flex()
                        .flex_wrap()
                        .gap_2()
                        .max_h(px(190.))
                        .overflow_y_scroll()
                        .children(circles),
                )
                .into_any_element(),
        )
    }
}

fn toggle(o: &mut Open, n: u16) {
    if let Some(w) = usize::from(n).checked_sub(1).and_then(|i| o.watched.get_mut(i)) {
        *w = !*w;
    }
}

/// All of the season, or none of it if all was watched.
fn all(o: &mut Open) {
    let on = o.done() < o.watched.len();
    o.watched.fill(on);
}
