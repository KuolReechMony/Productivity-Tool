//! Feeds → Following: the four soccer tracking lists (Favourite, England, Europe, National)
//! and their competitions. Teams and competitions can only come from a
//! provider search (**TL7**, **TL8**). `n` add a team, `c` add a competition, `D` add the
//! default competitions, `x` remove, `r` sync.

use std::cell::RefCell;

use idazmahai_core::Id;
use idazmahai_core::feeds::{CompetitionCandidate, MatchRule, TeamCandidate, TrackingList, TrackingListKind};
use idazmahai_store::StoreResult;
use idazmahai_store::feeds::{retrack_matches, tracking_lists};

use crate::feeds::jobs;
use crate::tui::form::{Kind, Opt, plain};
use crate::tui::screen::*;

/// The Following sub-view.
#[derive(Default)]
pub struct Following {
    /// The list chosen for the add in progress.
    list: RefCell<Option<TrackingListKind>>,
    /// Search results offered in the picker.
    teams: RefCell<Vec<TeamCandidate>>,
    comps: RefCell<Vec<CompetitionCandidate>>,
    /// The competition picked, waiting for its rule.
    comp: RefCell<Option<CompetitionCandidate>>,
}

/// One row: a team or competition on a list.
struct Entry {
    list: TrackingListKind,
    team: bool,
    provider_id: String,
    name: String,
    rule: Option<MatchRule>,
}

fn entries(lists: &[TrackingList]) -> Vec<Entry> {
    let mut v = vec![];
    for l in lists {
        for t in &l.teams {
            v.push(Entry {
                list: l.kind,
                team: true,
                provider_id: t.provider_id.as_str().into(),
                name: t.name.as_str().into(),
                rule: None,
            });
        }
        for c in &l.competitions {
            v.push(Entry {
                list: l.kind,
                team: false,
                provider_id: c.competition.provider_id.as_str().into(),
                name: c.competition.name.as_str().into(),
                rule: Some(c.rule),
            });
        }
    }
    v.sort_by_key(|e| (e.list.rank(), !e.team, e.name.to_lowercase()));
    v
}

fn entry_id(e: &Entry) -> Id {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (e.list.as_str(), e.team, &e.provider_id).hash(&mut h);
    Id(uuid::Uuid::from_u64_pair(0x666f_6c6c_6f77, h.finish()))
}

fn rule_text(r: MatchRule) -> &'static str {
    match r {
        MatchRule::AnyListTeam => "any match of a list team",
        MatchRule::BothListTeams => "only list team vs list team",
    }
}

fn list_opts() -> Vec<Opt> {
    vec![
        Opt::new("Favourite", "Favourite (one team, every match incl. friendlies)"),
        Opt::new("England", "England (clubs)"),
        Opt::new("Europe", "Europe (clubs)"),
        Opt::new("National", "National teams"),
    ]
}

fn lists(cx: &Ctx<'_>) -> StoreResult<Vec<TrackingList>> {
    cx.db.read(async |c| tracking_lists(c).await)
}

/// Saves a changed list and re-runs matching over the stored fixtures.
fn save(cx: &Ctx<'_>, action: &'static str, before: &TrackingList, after: &TrackingList, ok: String) -> Act {
    let r = cx.db.write(async |tx| {
        tx.save_tracking_list(action, before, after).await?;
        let all = tracking_lists(tx.conn()).await?;
        retrack_matches(tx.conn(), &all).await?;
        Ok(())
    });
    Act::from(r, ok)
}

impl View for Following {
    fn name(&self) -> &'static str {
        "Following"
    }
    fn columns(&self) -> Vec<Col> {
        vec![
            col("LIST", W::Fixed(10), 0),
            col("NAME", W::Flex(16), 0),
            col("", W::Fixed(12), 0),
            col("RULE", W::Fixed(28), 80),
        ]
    }
    fn load(&self, cx: &Ctx<'_>, _archived: bool) -> StoreResult<Vec<Item>> {
        let ls = lists(cx)?;
        Ok(entries(&ls)
            .iter()
            .map(|e| {
                let what = if e.team { "team" } else { "competition" };
                let mut d = vec![Detail::Heading(e.name.clone()), Detail::Gap];
                d.push(kv("List", e.list.as_str()));
                d.push(kv("Kind", what));
                if let Some(r) = e.rule {
                    d.push(kv("Rule", rule_text(r)));
                }
                d.push(Detail::Kv("Provider id".into(), e.provider_id.clone(), Tone::Dim));
                Item {
                    id: entry_id(e),
                    record: "",
                    glyph: if e.team { ("◆", Tone::Accent) } else { ("◇", Tone::Fg) },
                    cells: vec![
                        Cell::text(e.list.as_str()),
                        Cell::text(e.name.clone()),
                        Cell::text(what).dim(),
                        Cell::text(e.rule.map(rule_text).unwrap_or("")).dim(),
                    ],
                    status: e.list.as_str().into(),
                    title: e.name.clone(),
                    details: d,
                    archived: false,
                }
            })
            .collect())
    }
    fn keys(&self) -> Vec<(&'static str, &'static str)> {
        vec![("n", "add team"), ("c", "add competition"), ("D", "default competitions"), ("x", "remove"), ("r", "sync")]
    }
    fn empty(&self) -> &'static str {
        "follow soccer: [n] add a team, [D] default competitions, then [r] sync (needs the BigBallsData Soccer key)"
    }
    fn lifecycle(&self) -> bool {
        false
    }
    fn act(&self, cx: &Ctx<'_>, key: char, it: Option<&Item>) -> Act {
        match key {
            'r' => Act::App(AppCmd::Sync(Some(crate::feeds::call::Source::Soccer))),
            'n' => Act::Ask(Ask::new("add a team to", Kind::Choice, "team_list").opts(list_opts())),
            'c' => {
                Act::Ask(Ask::new("add a competition to", Kind::Choice, "comp_list").opts(list_opts()[1..].to_vec()))
            }
            'D' => match cx.net {
                None => Act::Err("unlock first".into()),
                Some(net) => match jobs::apply_default_scopes(cx.db, net) {
                    Ok(0) => Act::Ok("default competitions already there (or none found)".into()),
                    Ok(n) => Act::Ok(format!("added {n} competitions; [r] to sync")),
                    Err(e) => Act::Err(e),
                },
            },
            'x' => {
                let Some(it) = it else { return Act::Unhandled };
                let ls = match lists(cx) {
                    Ok(l) => l,
                    Err(e) => return Act::Err(store_msg(&e)),
                };
                let Some(e) = entries(&ls).into_iter().find(|e| entry_id(e) == it.id) else { return Act::Unhandled };
                let Some(before) = ls.iter().find(|l| l.kind == e.list) else { return Act::Unhandled };
                let r = if e.team {
                    before.clone().try_remove_team(cx.clock, &e.provider_id)
                } else {
                    before.clone().try_remove_competition(cx.clock, &e.provider_id)
                };
                match r {
                    Ok(after) => save(
                        cx,
                        if e.team { "remove_team" } else { "remove_competition" },
                        before,
                        &after,
                        format!("removed {}", e.name),
                    ),
                    Err(err) => Act::Err(plain(&err)),
                }
            }
            _ => Act::Unhandled,
        }
    }
    fn answer(&self, cx: &Ctx<'_>, tag: &'static str, _it: Option<&Item>, text: &str) -> Act {
        let Some(net) = cx.net else { return Act::Err("unlock first".into()) };
        match tag {
            "team_list" | "comp_list" => {
                let Ok(kind) = TrackingListKind::parse(text) else { return Act::Err("pick a list".into()) };
                *self.list.borrow_mut() = Some(kind);
                if tag == "team_list" {
                    let label = if kind == TrackingListKind::National { "national team name" } else { "club name" };
                    return Act::Ask(Ask::new(label, Kind::Text, "team_query"));
                }
                match jobs::competitions(cx.db, net) {
                    Ok(cs) if cs.is_empty() => Act::Err("the provider returned no competitions".into()),
                    Ok(cs) => {
                        let opts = cs
                            .iter()
                            .enumerate()
                            .map(|(i, c)| {
                                Opt::new(
                                    i.to_string(),
                                    format!("{} ({})", c.competition.name.as_str(), jobs::kind_word(c.kind)),
                                )
                            })
                            .collect();
                        *self.comps.borrow_mut() = cs;
                        Act::Ask(Ask::new("competition", Kind::Choice, "comp_pick").opts(opts))
                    }
                    Err(e) => Act::Err(e),
                }
            }
            "team_query" => {
                let Some(kind) = *self.list.borrow() else { return Act::Unhandled };
                match jobs::search_teams(cx.db, net, text, kind == TrackingListKind::National) {
                    Ok(c) if c.is_empty() => Act::Err(format!("the provider knows no team called \"{}\"", text.trim())),
                    Ok(c) => {
                        let opts = c
                            .iter()
                            .enumerate()
                            .map(|(i, t)| {
                                Opt::new(i.to_string(), format!("{} ({})", t.team.name.as_str(), t.country.as_str()))
                            })
                            .collect();
                        *self.teams.borrow_mut() = c;
                        Act::Ask(Ask::new("team", Kind::Choice, "team_pick").opts(opts))
                    }
                    Err(e) => Act::Err(e),
                }
            }
            "team_pick" => {
                let Some(kind) = *self.list.borrow() else { return Act::Unhandled };
                let Some(cand) = text.parse::<usize>().ok().and_then(|i| self.teams.borrow().get(i).cloned()) else {
                    return Act::Err("pick a team from the list".into());
                };
                let ls = match lists(cx) {
                    Ok(l) => l,
                    Err(e) => return Act::Err(store_msg(&e)),
                };
                let Some(before) = ls.iter().find(|l| l.kind == kind) else { return Act::Unhandled };
                let name = cand.team.name.as_str().to_string();
                let r = if kind == TrackingListKind::Favourite {
                    before.clone().try_set_favourite(cx.clock, cand)
                } else {
                    before.clone().try_add_team(cx.clock, cand)
                };
                match r {
                    Ok(after) => {
                        save(cx, "add_team", before, &after, format!("{name} added to {}; [r] to sync", kind.as_str()))
                    }
                    Err(e) => Act::Err(plain(&e)),
                }
            }
            "comp_pick" => {
                let Some(c) = text.parse::<usize>().ok().and_then(|i| self.comps.borrow().get(i).cloned()) else {
                    return Act::Err("pick a competition from the list".into());
                };
                *self.comp.borrow_mut() = Some(c);
                let opts = vec![
                    Opt::new("AnyListTeam", "every match with at least one list team"),
                    Opt::new("BothListTeams", "only matches between two list teams"),
                ];
                Act::Ask(Ask::new("which matches", Kind::Choice, "comp_rule").opts(opts))
            }
            "comp_rule" => {
                let (Some(kind), Some(c)) = (*self.list.borrow(), self.comp.borrow_mut().take()) else {
                    return Act::Unhandled;
                };
                let rule = if text == "AnyListTeam" { MatchRule::AnyListTeam } else { MatchRule::BothListTeams };
                let ls = match lists(cx) {
                    Ok(l) => l,
                    Err(e) => return Act::Err(store_msg(&e)),
                };
                let Some(before) = ls.iter().find(|l| l.kind == kind) else { return Act::Unhandled };
                let name = c.competition.name.as_str().to_string();
                match before.clone().try_add_competition(cx.clock, c, rule) {
                    Ok(after) => {
                        save(cx, "add_competition", before, &after, format!("{name} added to {}", kind.as_str()))
                    }
                    Err(e) => Act::Err(plain(&e)),
                }
            }
            _ => Act::Unhandled,
        }
    }
}
