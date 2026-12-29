//! Films: the right panel of the selected film.

use gpui_kit::component::text::TextView;
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, FontWeight, ObjectFit, div, img, px};
use idazmahai_core::Id;
use idazmahai_core::feeds::{FilmEntry, FilmEntryStatus};
use idazmahai_engine::data::Db;
use idazmahai_engine::modules::feeds::{FilmFacts, film_card};
use idazmahai_engine::screen::Item;

use super::episodes::Picker;
use super::{aside, entry, pair, sheet};
use crate::details::block;
use crate::shell::Shell;
use crate::theme::*;
use crate::widgets::*;

pub type Card = (FilmEntry, Option<FilmFacts>);

pub fn load(db: &Db, id: Id) -> Option<Card> {
    film_card(db, id).ok()?
}

pub fn panel(
    shell: &mut Shell,
    item: &Item,
    (e, facts): &Card,
    picker: &Picker,
    cx: &mut Context<Shell>,
) -> AnyElement {
    let year = facts.as_ref().and_then(|f| f.year).map(|y| y.to_string());
    let length = facts.as_ref().and_then(|f| Some((f.length()?, f.series)));
    let length = length.map(|(l, series)| if series { format!("{l} an episode") } else { l });
    let poster = facts.as_ref().and_then(|f| f.poster.clone());
    let genres = facts.as_ref().map(|f| f.genres.join(", ")).unwrap_or_default();
    let line_two = [year.clone(), length].into_iter().flatten().collect::<Vec<_>>().join(" · ");
    let title = div()
        .flex()
        .gap_3()
        .child(
            div()
                .flex()
                .flex_col()
                .flex_none()
                .items_center()
                .justify_center()
                .gap_1()
                .w(px(64.))
                .h(px(96.))
                .rounded(px(4.))
                .border_1()
                .border_color(line())
                .bg(raised())
                .overflow_hidden()
                .map(|d| match poster {
                    Some(p) => d.child(img(p).size_full().object_fit(ObjectFit::Cover)),
                    None => d
                        .child(icon("movie", 20., accent()))
                        .children(year.map(|y| div().font_family(MONO).text_size(px(12.)).text_color(dim()).child(y))),
                }),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap_1()
                .child(
                    div()
                        .text_size(px(15.))
                        .line_height(px(20.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(item.title.clone()),
                )
                .child(div().font_family(MONO).text_size(px(12.)).text_color(dim()).child(line_two))
                .child(div().text_size(px(12.)).text_color(dim()).child(genres))
                .when(facts.is_none(), |d| {
                    d.child(aside("Title, year and length come from OMDb once its key is set."))
                }),
        );
    let tz = shell.ws.clock().tz();
    let mut values = div().flex().flex_col().gap_1().pt_4().border_t_1().border_color(line());
    if let Some(r) = facts.as_ref().and_then(|f| f.imdb_rating.as_ref()) {
        values = values.child(pair("IMDb rating", format!("{r} / 10")));
    }
    let watched = e.status == FilmEntryStatus::Watched;
    if watched {
        values = values.child(pair("My rating", e.my_rating.map_or("—".into(), |r| format!("{r} / 10"))));
    }
    values = values
        .child(pair("Added", dates(&e.added_at.to_zoned(tz).date().to_string())))
        .child(pair("IMDb", e.imdb_id.as_str().to_string()));
    let mut blocks = vec![title.into_any_element()];
    if let Some(f) = facts.as_ref().filter(|f| !f.seasons.is_empty()) {
        blocks.push(picker.seasons(e, f, cx));
    }
    blocks.push(values.into_any_element());
    if let Some(n) = &e.notes {
        let notes = TextView::markdown("film-notes", n.as_str().to_string()).selectable(true);
        blocks.push(block("Notes").child(notes).into_any_element());
    }
    if watched {
        let rows = e.viewings.iter().rev().map(|v| {
            entry()
                .justify_between()
                .font_family(MONO)
                .child(dates(&v.on.to_string()))
                .child(div().text_color(accent()).child(v.rating.map_or("—".into(), |r| format!("{r} / 10"))))
        });
        blocks.push(block("Viewings").gap_0().children(rows).into_any_element());
    }
    blocks.extend(shell.attached_counts(cx).map(|b| b.into_any_element()));
    blocks.extend(shell.history().map(|b| b.into_any_element()));
    let head = shell.details_head(item, cx);
    sheet(shell, head, blocks)
}
