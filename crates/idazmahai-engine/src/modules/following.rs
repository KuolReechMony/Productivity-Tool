//! Feeds → Following: the built-in soccer lists (**TL1**, **TL7**) and their teams, read-only.
//! A team the provider hasn't been matched to yet shows as "not found" and is tried again at
//! the next sync.

use idazmahai_core::Id;
use idazmahai_core::feeds::{TrackingList, TrackingListKind, default_teams};
use idazmahai_store::StoreResult;
use idazmahai_store::feeds::tracking_lists;

use crate::action::Action;
use crate::screen::*;

/// The Following sub-view.
#[derive(Default)]
pub struct Following;

/// What each list follows, for its rows' details.
fn about(kind: TrackingListKind) -> &'static str {
    use TrackingListKind::*;
    match kind {
        Favourite => "every match, friendlies included, with full details once it ends",
        England | Germany | Spain | Italy | France => "league matches and domestic cup finals between two listed clubs",
        Europe => "Champions League matches (the final included) between two listed clubs",
        National => "official tournaments and qualifiers between two listed national teams",
    }
}

/// One row: a built-in team on a list, found at the provider or not.
struct Entry {
    list: TrackingListKind,
    name: String,
    code: &'static str,
    provider_id: Option<String>,
}

fn entries(lists: &[TrackingList]) -> Vec<Entry> {
    let mut v = vec![];
    let mut sorted: Vec<&TrackingList> = lists.iter().collect();
    sorted.sort_by_key(|l| l.kind.rank());
    for l in sorted {
        for d in default_teams(l.kind) {
            let missing = l.missing.iter().any(|m| m.as_str() == d.name);
            let found = l.teams.iter().find(|t| d.score(t.name.as_str()) > 0);
            v.push(Entry {
                list: l.kind,
                name: found.filter(|_| !missing).map_or(d.name.to_string(), |t| t.name.as_str().to_string()),
                code: d.code,
                provider_id: found.filter(|_| !missing).map(|t| t.provider_id.as_str().to_string()),
            });
        }
        if l.kind == TrackingListKind::Europe {
            v.push(Entry { list: l.kind, name: "every club on the lists above".into(), code: "", provider_id: None });
        }
    }
    v
}

fn entry_id(e: &Entry) -> Id {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    (e.list.as_str(), &e.name).hash(&mut h);
    Id(uuid::Uuid::from_u64_pair(0x666f_6c6c_6f77, h.finish()))
}

impl View for Following {
    fn name(&self) -> &'static str {
        "Following"
    }
    fn columns(&self) -> Vec<Col> {
        vec![
            col("LIST", W::Fixed(10), 0),
            col("TEAM", W::Flex(16), 0),
            col("CODE", W::Fixed(5), 60),
            col("", W::Fixed(22), 0),
        ]
    }
    fn load(&self, cx: &Ctx<'_>, _archived: bool) -> StoreResult<Vec<Item>> {
        let ls = cx.db.read(async |c| tracking_lists(c).await)?;
        Ok(entries(&ls)
            .iter()
            .map(|e| {
                let union = e.list == TrackingListKind::Europe;
                let found = e.provider_id.is_some();
                let mut d = vec![Detail::Heading(e.name.clone()), Detail::Gap];
                d.push(kv("List", e.list.as_str()));
                d.push(kv("Follows", about(e.list)));
                match &e.provider_id {
                    Some(id) => d.push(Detail::Kv("Provider id".into(), id.clone(), Tone::Dim)),
                    None if !union => d.push(Detail::Kv(
                        "Provider".into(),
                        "not found yet: tried again at the next soccer sync".into(),
                        Tone::Warn,
                    )),
                    None => {}
                }
                let state = match (union, found) {
                    (true, _) => Cell::text("union").dim(),
                    (false, true) => Cell::text("found").tone(Tone::Ok),
                    (false, false) => Cell::text("not found yet").tone(Tone::Warn),
                };
                Item {
                    id: entry_id(e),
                    record: "",
                    glyph: if e.list == TrackingListKind::Favourite {
                        ("★", Tone::Accent)
                    } else {
                        ("◆", Tone::Fg)
                    },
                    cells: vec![
                        Cell::text(e.list.as_str()),
                        Cell::text(e.name.clone()),
                        Cell::text(e.code).dim(),
                        state,
                    ],
                    status: e.list.as_str().into(),
                    title: e.name.clone(),
                    details: d,
                    archived: false,
                }
            })
            .collect())
    }
    fn actions(&self) -> Vec<(Action, &'static str)> {
        vec![(Action::Sync, "sync")]
    }
    fn lifecycle(&self) -> bool {
        false
    }
    fn empty(&self) -> &'static str {
        "the built-in lists appear here once the app has started the sync worker"
    }
    fn act(&self, _cx: &Ctx<'_>, action: Action, _it: Option<&Item>) -> Act {
        match action {
            Action::Sync => Act::Sync(Some(crate::feeds::call::Source::Soccer)),
            _ => Act::Unhandled,
        }
    }
}
