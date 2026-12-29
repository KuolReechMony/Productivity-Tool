//! Soccer: which matches are listed, and the score card of the selected one.

use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Div, FontWeight, div, px, relative};
use idazmahai_core::Id;
use idazmahai_core::feeds::{EventKind, MatchDetails, MatchEvent, MatchStatus, Side, TeamLineup, TrackingListKind};
use idazmahai_engine::action::Action;
use idazmahai_engine::data::Db;
use idazmahai_engine::modules::match_view::{MatchCard, TeamName, event_word, match_state};
use idazmahai_engine::screen::Tone;

use super::{aside, chip, entry, head, sheet};
use crate::details::block;
use crate::shell::Shell;
use crate::theme::*;
use crate::widgets::*;

pub type Card = MatchCard;

pub fn load(db: &Db, id: Id) -> Option<Card> {
    idazmahai_engine::modules::match_view::match_card(db, id).ok()?
}

/// The three choices, in the order [`Action::CycleMatches`] goes through them.
const FILTERS: [(&str, &str); 3] = [("All", "all matches"), ("Favourite", "favourite"), ("Others", "other matches")];

pub fn filter(shell: &Shell, cx: &mut Context<Shell>) -> Div {
    let now = shell.ws.view().title_extra().unwrap_or_default();
    let at = FILTERS.iter().position(|(_, x)| *x == now).unwrap_or(0);
    div().flex().gap_1().children(FILTERS.iter().enumerate().map(|(i, (label, _))| {
        chip(("filter", i), *label, i == at).on_click(cx.listener(move |s, _, window, cx| {
            for _ in 0..(i + FILTERS.len() - at) % FILTERS.len() {
                s.run(Action::CycleMatches, window, cx);
            }
            // The chip that lights up says it already.
            s.ws.toast = None;
            s.select(0, cx);
        }))
    }))
}

/// The colour of a side: the home team stands out.
fn side(s: Option<Side>) -> Tone {
    if s == Some(Side::Home) { Tone::Accent } else { Tone::Dim }
}

pub fn panel(shell: &Shell, c: &Card) -> AnyElement {
    let m = &c.game;
    let (state, t) = match_state(m);
    let stage = m.stage.as_ref().map(|s| format!(" · {}", s.as_str())).unwrap_or_default();
    let list = m.shown_under().map(|l| l.as_str()).unwrap_or_default();
    let head = head(
        div()
            .flex()
            .min_w_0()
            .items_center()
            .gap_2()
            .child(div().min_w_0().truncate().text_size(px(12.)).child(format!("{}{stage}", c.competition)))
            .child(badge(state, t)),
        div().flex_none().text_size(px(12.)).text_color(accent()).child(list),
    );
    let mut blocks = vec![score(shell, c).into_any_element()];
    match &c.details {
        Some(d) => blocks.extend(more(d, &c.home, &c.away)),
        None if m.status == MatchStatus::FullTime && m.tracked_by.contains(&TrackingListKind::Favourite) => {
            blocks.push(aside("The timeline and statistics come 30 minutes after full time.").into_any_element());
        }
        None if m.status == MatchStatus::FullTime => {
            blocks.push(aside("Timelines and statistics are only fetched for your favourite team.").into_any_element());
        }
        None => {}
    }
    sheet(shell, head, blocks)
}

/// Both teams with the score between them, and where and when under it.
fn score(shell: &Shell, c: &Card) -> Div {
    let m = &c.game;
    let live = matches!(m.status, MatchStatus::Live | MatchStatus::HalfTime);
    let team = |t: &TeamName, what: &'static str| {
        div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .children(t.picture.as_ref().map(|p| div().pb_2().child(picture(p, 36.))))
            .child(
                div().text_size(px(15.)).line_height(px(20.)).font_weight(FontWeight::SEMIBOLD).child(t.name.clone()),
            )
            .child(div().font_family(MONO).text_size(px(12.)).text_color(dim()).child(format!("{} · {what}", t.code)))
    };
    let kickoff = m.kickoff.to_zoned(shell.ws.clock().tz());
    let middle = match m.score {
        Some(s) => format!("{} - {}", s.home, s.away),
        None => kickoff.strftime("%H:%M").to_string(),
    };
    let pens = m.score.and_then(|s| s.penalties).map(|(h, a)| format!("{h} - {a} on penalties"));
    div()
        .flex()
        .flex_col()
        .gap_2()
        .child(
            div()
                .flex()
                .items_center()
                .gap_3()
                .p_3()
                .rounded(px(4.))
                .border_1()
                .border_color(line())
                .bg(raised())
                .child(team(&c.home, "Home"))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .flex_none()
                        .items_center()
                        .font_family(MONO)
                        .child(
                            div()
                                .text_size(px(28.))
                                .line_height(px(32.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(if live { ok() } else { fg() })
                                .child(middle),
                        )
                        .children(pens.map(|p| div().text_size(px(12.)).text_color(dim()).child(p))),
                )
                .child(team(&c.away, "Away").items_end().text_right()),
        )
        .child(
            div()
                .flex()
                .justify_between()
                .gap_3()
                .text_size(px(12.))
                .text_color(dim())
                .child(div().min_w_0().truncate().children(m.venue.as_ref().map(|v| v.as_str().to_string())))
                .child(
                    div().flex_none().font_family(MONO).child(dates(&kickoff.strftime("%Y-%m-%d %H:%M").to_string())),
                ),
        )
}

/// Timeline, statistics, lineups and who was missing.
fn more(d: &MatchDetails, home: &TeamName, away: &TeamName) -> Vec<AnyElement> {
    let mut timeline = block("Timeline").gap_0();
    if d.events.is_empty() {
        timeline = timeline.child(aside("No events from the provider."));
    }
    timeline = timeline.children(d.events.iter().map(|e| event(e, home, away)));
    if !d.full_events {
        timeline = timeline.child(aside("Goals only: cards and substitutions need a paid BigBallsData plan.").pt_2());
    }
    let mut out = vec![timeline.into_any_element()];
    if !d.stats.is_empty() {
        let bars = d.stats.iter().map(|s| stat_bars(&s.name, &s.home, &s.away));
        out.push(block("Team statistics").children(bars).into_any_element());
    }
    if let Some(l) = &d.lineups {
        let both = div().flex().gap_3().child(lineup(&home.code, Side::Home, &l.home)).child(lineup(
            &away.code,
            Side::Away,
            &l.away,
        ));
        out.push(block("Lineups").child(both).into_any_element());
    }
    if !d.injuries.is_empty() {
        let rows = d.injuries.iter().map(|i| {
            entry()
                .child(code(i.side, home, away))
                .child(div().flex_1().min_w_0().truncate().child(i.player.clone()))
                .child(div().text_color(dim()).child(i.reason.clone().unwrap_or_default()))
        });
        out.push(block("Missing").gap_0().children(rows).into_any_element());
    }
    out
}

fn code(s: Option<Side>, home: &TeamName, away: &TeamName) -> Div {
    let text = match s {
        Some(Side::Home) => home.code.clone(),
        Some(Side::Away) => away.code.clone(),
        None => String::new(),
    };
    div().w(px(28.)).flex_none().font_family(MONO).text_color(tone(side(s))).child(text)
}

fn event(e: &MatchEvent, home: &TeamName, away: &TeamName) -> Div {
    let minute = match (e.minute, e.added) {
        (Some(m), Some(a)) => format!("{m}+{a}'"),
        (Some(m), None) => format!("{m}'"),
        _ => String::new(),
    };
    let (word, t) = event_word(e.kind);
    let word = if word.is_empty() { e.detail.clone().unwrap_or_default() } else { word.to_string() };
    let related = e.related.as_ref().map(|r| match e.kind {
        EventKind::Substitution => format!("for {r}"),
        _ => format!("({r})"),
    });
    entry()
        .child(div().w(px(42.)).flex_none().font_family(MONO).text_color(dim()).child(minute))
        .child(code(e.side, home, away))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .gap_2()
                .child(div().flex_none().font_weight(FontWeight::MEDIUM).text_color(tone(t)).child(word))
                .child(div().flex_none().child(e.player.clone().unwrap_or_default()))
                .children(related.map(|r| div().min_w_0().truncate().text_color(dim()).child(r))),
        )
        .children(
            e.score.map(|(h, a)| div().font_family(MONO).font_weight(FontWeight::MEDIUM).child(format!("{h} - {a}"))),
        )
}

/// The number at the start of `58%` or `1.7`.
fn number(s: &str) -> f32 {
    let end = s.find(|c: char| !c.is_ascii_digit() && c != '.').unwrap_or(s.len());
    s[..end].parse().unwrap_or(0.)
}

/// How much of the two together each side has; nothing if both are zero.
fn shares(home: &str, away: &str) -> (f32, f32) {
    let (h, a) = (number(home), number(away));
    let sum = h + a;
    if sum > 0. { (h / sum, a / sum) } else { (0., 0.) }
}

/// One statistic: both values, and bars that grow from the middle.
fn stat_bars(name: &str, home: &str, away: &str) -> Div {
    let (h, a) = shares(home, away);
    let half = |share: f32, color| {
        div().flex_1().h(px(5.)).flex().bg(bar()).child(div().h_full().w(relative(share)).bg(color))
    };
    div()
        .flex()
        .flex_col()
        .gap_1()
        .text_size(px(12.))
        .child(
            div()
                .flex()
                .child(div().w(px(60.)).font_family(MONO).child(home.to_string()))
                .child(div().flex_1().text_center().text_color(dim()).child(name.to_string()))
                .child(div().w(px(60.)).text_right().font_family(MONO).text_color(dim()).child(away.to_string())),
        )
        .child(div().flex().gap_1().child(half(h, accent()).justify_end()).child(half(a, faint())))
}

fn lineup(code: &str, s: Side, l: &TeamLineup) -> Div {
    let names = |v: &[idazmahai_core::feeds::Player]| {
        v.iter()
            .map(|p| match p.number {
                Some(n) => format!("{n} {}", p.name.as_str()),
                None => p.name.as_str().to_string(),
            })
            .collect::<Vec<_>>()
            .join(", ")
    };
    div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap_2()
        .p_2()
        .rounded(px(4.))
        .border_1()
        .border_color(line())
        .bg(raised())
        .text_size(px(12.))
        .line_height(px(16.))
        .child(
            div()
                .flex()
                .justify_between()
                .pb_1()
                .border_b_1()
                .border_color(line())
                .font_family(MONO)
                .child(div().text_color(tone(side(Some(s)))).child(code.to_string()))
                .child(
                    div()
                        .text_color(dim())
                        .child(l.formation.as_ref().map(|f| f.as_str().to_string()).unwrap_or_default()),
                ),
        )
        .child(names(&l.starting))
        .when(!l.bench.is_empty(), |d| d.child(div().text_color(dim()).child(format!("Bench: {}", names(&l.bench)))))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn statistics_share_one_bar() {
        assert_eq!(shares("58%", "42%"), (0.58, 0.42));
        assert_eq!(shares("0", "0"), (0., 0.));
        assert_eq!(shares("", "3"), (0., 1.));
    }
}
