//! F1: the selected race weekend, with its sessions and results.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Div, FontWeight, div, px};
use idazmahai_core::Id;
use idazmahai_core::feeds::{F1SessionKind, F1Weekend, F1WeekendStatus, ResultKind, ResultRow, SessionResults};
use idazmahai_engine::data::Db;
use idazmahai_engine::form::split_camel;
use idazmahai_engine::modules::feeds::{f1_points, lap, place, race_results, weekend_card};
use idazmahai_engine::screen::Tone;

use super::{aside, entry, head, sheet};
use crate::details::block;
use crate::shell::Shell;
use crate::theme::*;
use crate::widgets::*;

pub type Card = (F1Weekend, Vec<SessionResults>);

pub fn load(db: &Db, id: Id) -> Option<Card> {
    weekend_card(db, id).ok()?
}

fn name(k: F1SessionKind) -> String {
    match k {
        F1SessionKind::Practice1 => "Practice 1".into(),
        F1SessionKind::Practice2 => "Practice 2".into(),
        F1SessionKind::Practice3 => "Practice 3".into(),
        k => split_camel(&format!("{k:?}")),
    }
}

pub fn panel(shell: &Shell, (w, results): &Card) -> AnyElement {
    let tz = shell.ws.clock().tz();
    let now = shell.ws.clock().now();
    let sprint = w.sessions.iter().any(|s| s.kind == F1SessionKind::Sprint);
    let race = w.sessions.iter().find(|s| s.kind == F1SessionKind::Race);
    let day = race.map(|r| r.start.to_zoned(tz.clone()).date().to_string()).map(|d| dates(&d)).unwrap_or_default();
    let head = head(
        div()
            .flex()
            .items_center()
            .gap_2()
            .child(div().font_family(MONO).text_size(px(12.)).text_color(accent()).child(format!("Round {}", w.round)))
            .when(sprint, |d| d.child(badge("Sprint weekend", Tone::Accent)))
            .when(w.status == F1WeekendStatus::Cancelled, |d| d.child(badge("Cancelled", Tone::Error))),
        div().font_family(MONO).text_size(px(12.)).text_color(dim()).child(day),
    );
    let mut blocks = vec![
        div()
            .flex()
            .flex_col()
            .gap_1()
            .child(
                div()
                    .text_size(px(15.))
                    .line_height(px(20.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child(w.name.as_str().to_string()),
            )
            .children(
                Some(place(w)).filter(|p| !p.is_empty()).map(|p| div().text_size(px(12.)).text_color(dim()).child(p)),
            )
            .into_any_element(),
    ];
    let next = w.sessions.iter().find(|s| s.start > now).map(|s| s.kind);
    let sessions = w.sessions.iter().map(|s| {
        let at = s.start.to_zoned(tz.clone());
        entry()
            .justify_between()
            .when(s.kind == F1SessionKind::Race, |d| d.font_weight(FontWeight::MEDIUM))
            .child(name(s.kind))
            .child(
                div()
                    .font_family(MONO)
                    .text_color(if next == Some(s.kind) { accent() } else { dim() })
                    .child(at.strftime("%a %-d %b · %H:%M").to_string()),
            )
    });
    blocks.push(block("Sessions (your time)").gap_0().children(sessions).into_any_element());
    let race = race_results(results);
    if let Some(r) = race {
        let title =
            if r.kind == ResultKind::Classification { "Race classification" } else { "Race, order at the flag" };
        blocks.push(table(title.into(), r));
    } else if w.status != F1WeekendStatus::Cancelled {
        blocks.push(aside("The race results appear here after the race.").into_any_element());
    }
    for s in w.sessions.iter().rev().filter(|s| s.kind != F1SessionKind::Race) {
        let r = results.iter().find(|r| r.session == s.kind && r.kind == ResultKind::Session && !r.rows.is_empty());
        blocks.extend(r.map(|r| table(name(s.kind), r)));
    }
    sheet(shell, head, blocks)
}

/// What a driver's line says besides the place: the gap or laps of a race, else the best lap.
fn time(r: &ResultRow, raced: bool) -> String {
    match (r.position, r.gap_seconds) {
        _ if r.dnf => "DNF".into(),
        _ if !raced => r.best_lap_seconds.map(lap).unwrap_or_default(),
        (Some(1), _) => r.laps.map(|l| format!("{l} laps")).unwrap_or_default(),
        (_, Some(g)) => format!("+{g:.3}"),
        _ => String::new(),
    }
}

fn table(title: String, r: &SessionResults) -> AnyElement {
    let raced = matches!(r.session, F1SessionKind::Race | F1SessionKind::Sprint);
    let row = |pos: String, driver: String, team: String, time: String, points: String| -> [Div; 5] {
        [
            div().w(px(24.)).flex_none().font_family(MONO).child(pos),
            div().flex_1().min_w_0().truncate().child(driver),
            div().w(px(110.)).flex_none().truncate().child(team),
            div().w(px(72.)).flex_none().text_right().font_family(MONO).child(time),
            div().w(px(26.)).flex_none().text_right().font_family(MONO).child(points),
        ]
    };
    let shown = if raced { 5 } else { 4 };
    let top = row(
        "Pos".into(),
        "Driver".into(),
        "Team".into(),
        (if raced { "Gap" } else { "Best lap" }).into(),
        "Pts".into(),
    );
    div()
        .flex()
        .flex_col()
        .pt_4()
        .border_t_1()
        .border_color(line())
        .child(heading(title).pb_2())
        .child(entry().text_color(dim()).children(top.into_iter().take(shown)))
        .children(r.rows.iter().map(|x| {
            let points = x.position.filter(|_| !x.dnf).map_or(0, |p| f1_points(r.session, p));
            let points = if points == 0 { String::new() } else { points.to_string() };
            let pos = x.position.map_or("–".into(), |p| p.to_string());
            let [pos, driver, team, gap, points] =
                row(pos, x.driver.clone(), x.team.clone().unwrap_or_default(), time(x, raced), points);
            let first = x.position == Some(1);
            entry()
                .child(pos.text_color(if first { accent() } else { dim() }))
                .child(driver.when(first, |d| d.font_weight(FontWeight::MEDIUM)))
                .child(team.text_color(dim()))
                .child(gap.text_color(if x.dnf { error() } else { dim() }))
                .when(raced, |d| d.child(points))
        }))
        .into_any_element()
}
