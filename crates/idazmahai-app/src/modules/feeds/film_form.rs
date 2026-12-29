//! Adding a film: a search by title that waits for the provider on another thread, with what it
//! found under it.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::component::input::{Input, InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{AnyElement, Context, Entity, Subscription, Task, Window, div, px};
use idazmahai_engine::feeds::omdb::Hit;
use idazmahai_engine::form::Form;
use idazmahai_engine::modules::feeds::{film_field as at, imdb_id};

use crate::form::{Look, OwnInput};
use crate::shell::Shell;
use crate::theme::*;
use crate::widgets::*;

/// How long typing must pause before a search starts, so that not every letter is a call.
const PAUSE: Duration = Duration::from_millis(400);
/// The shortest title worth searching for.
const SHORTEST: usize = 3;
/// How many films are listed.
const LISTED: usize = 5;

/// The search, for the first field of the form for a new film.
pub fn input(form: &Form, i: usize, window: &mut Window, cx: &mut Context<Shell>) -> Option<Rc<dyn OwnInput>> {
    (i == at::FILM && form.fields.first()?.film_search).then(|| Rc::new(FilmSearch::new(i, window, cx)) as _)
}

/// The search on the left with its results under it, the rest on the right.
pub fn body(shell: &Shell, cx: &mut Context<Shell>) -> Option<AnyElement> {
    let form = shell.ws.form.as_ref()?;
    if !form.fields.first()?.film_search {
        return None;
    }
    let watched = form.shown(at::ON);
    let half = || div().flex_1().min_w_0().flex().flex_col().gap_2();
    let first = div().flex().gap_3().child(shell.form_field(at::STATUS, cx).flex_none()).when(watched, |d| {
        d.child(shell.form_field(at::ON, cx).flex_1().min_w_0())
            .child(shell.form_field(at::RATING, cx).flex_1().min_w_0())
    });
    Some(
        div()
            .flex()
            .gap_4()
            .child(half().child(shell.form_field(at::FILM, cx)))
            .child(half().child(first).child(shell.form_field(at::NOTES, cx)).child(shell.form_field(at::TAGS, cx)))
            .into_any_element(),
    )
}

/// How the search stands.
#[derive(Default)]
enum Found {
    /// Nothing to search for.
    #[default]
    Nothing,
    /// Waiting for typing to pause, or for the provider.
    Waiting,
    /// These films; the second is the highlighted one.
    Films(Vec<Hit>, usize),
    /// Why there is no answer.
    Failed(String),
}

#[derive(Default)]
struct Search {
    found: Found,
    /// The text of the film that was chosen. Typing anything else starts over.
    chosen: Option<String>,
    /// The search on its way; replacing it drops the older one's answer.
    running: Option<Task<()>>,
}

struct FilmSearch {
    line: Entity<InputState>,
    state: Rc<RefCell<Search>>,
    _changes: Subscription,
}

impl FilmSearch {
    fn new(i: usize, window: &mut Window, cx: &mut Context<Shell>) -> Self {
        let line = cx.new(|cx| InputState::new(window, cx).placeholder("the matrix, tt0133093 or an imdb.com link"));
        let state = Rc::new(RefCell::new(Search::default()));
        let s = state.clone();
        let changes = cx.subscribe_in(&line, window, move |shell, line, e: &InputEvent, window, cx| match e {
            InputEvent::Focus => {
                shell.reach_field(i);
                cx.notify();
            }
            InputEvent::Change => {
                let text = line.read(cx).value().to_string();
                if s.borrow().chosen.as_ref() == Some(&text) {
                    return;
                }
                shell.type_field(i, &text, window, cx);
                search(&s, text, window, cx);
            }
            _ => {}
        });
        Self { line, state, _changes: changes }
    }

    /// Takes the film `n` of the list.
    fn choose(
        line: &Entity<InputState>,
        state: &RefCell<Search>,
        i: usize,
        n: usize,
        shell: &mut Shell,
        window: &mut Window,
        cx: &mut Context<Shell>,
    ) {
        let hit = match &mut state.borrow_mut().found {
            Found::Films(v, at) if n < v.len() => {
                *at = n;
                v[n].clone()
            }
            _ => return,
        };
        let text = if hit.year.is_empty() { hit.title } else { format!("{} ({})", hit.title, hit.year) };
        state.borrow_mut().chosen = Some(text.clone());
        line.update(cx, |l, cx| l.set_value(text, window, cx));
        shell.type_field(i, &hit.imdb_id, window, cx);
    }
}

/// Looks `text` up once typing pauses. The window keeps drawing: only the answer comes back to it.
fn search(state: &Rc<RefCell<Search>>, text: String, window: &mut Window, cx: &mut Context<Shell>) {
    let mut s = state.borrow_mut();
    s.chosen = None;
    s.running = None;
    s.found = Found::Nothing;
    if imdb_id(&text).is_some() || text.trim().chars().count() < SHORTEST {
        return;
    }
    s.found = Found::Waiting;
    let state = Rc::downgrade(state);
    s.running = Some(cx.spawn_in(window, async move |shell, cx| {
        cx.background_executor().timer(PAUSE).await;
        let Ok(ready) = shell.update(cx, |s, _| s.ws.film_search()) else { return };
        let answer = match ready {
            Ok(search) => cx.background_executor().spawn(async move { search.run(&text) }).await,
            Err(e) => Err(e),
        };
        let Some(state) = state.upgrade() else { return };
        state.borrow_mut().found = match answer {
            Ok(mut v) => {
                v.truncate(LISTED);
                Found::Films(v, 0)
            }
            Err(e) => Found::Failed(e),
        };
        let _ = shell.update(cx, |_, cx| cx.notify());
    }));
}

impl OwnInput for FilmSearch {
    fn render(&self, _: &Shell, i: usize, look: Look, cx: &mut Context<Shell>) -> AnyElement {
        let s = self.state.borrow();
        let say = |text: String, color| div().px_2().py(px(6.)).text_size(px(12.)).text_color(color).child(text);
        let list = match &s.found {
            Found::Nothing => None,
            Found::Waiting => Some(say("Searching…".into(), dim())),
            Found::Failed(e) => Some(say(sentence(e), warn())),
            Found::Films(v, _) if v.is_empty() => Some(say("No film with that title".into(), dim())),
            Found::Films(v, at) => Some(div().flex().flex_col().children(v.iter().enumerate().map(|(n, h)| {
                let (line, state) = (self.line.clone(), self.state.clone());
                div()
                    .id(("film", n))
                    .flex()
                    .items_center()
                    .gap_2()
                    .h(ROW)
                    .px_2()
                    .cursor_pointer()
                    .map(|d| if n == *at { d.bg(selected()) } else { d.hover(|s| s.bg(raised())) })
                    .child(icon("movie", 14., dim()))
                    .child(div().flex_1().min_w_0().truncate().child(h.title.clone()))
                    .child(div().font_family(MONO).text_size(px(12.)).text_color(dim()).child(h.year.clone()))
                    .on_click(cx.listener(move |shell, _, window, cx| {
                        FilmSearch::choose(&line, &state, i, n, shell, window, cx);
                    }))
            }))),
        };
        div()
            .flex()
            .flex_col()
            .gap_2()
            .child(
                div()
                    .flex()
                    .items_center()
                    .min_h(px(30.))
                    .rounded(px(4.))
                    .border_1()
                    .border_color(look.border())
                    .bg(if look.bad { error_bg() } else { raised() })
                    .child(Input::new(&self.line).appearance(false)),
            )
            .children(list.map(|l| l.rounded(px(4.)).border_1().border_color(line()).bg(panel())))
            .into_any_element()
    }

    fn focus(&self, window: &mut Window, cx: &mut Context<Shell>) {
        self.line.update(cx, |l, cx| l.focus(window, cx));
    }

    fn key(&self, shell: &mut Shell, i: usize, key: &str, window: &mut Window, cx: &mut Context<Shell>) -> bool {
        let n = match &mut self.state.borrow_mut().found {
            Found::Films(v, at) if !v.is_empty() => {
                match key {
                    "up" => *at = at.saturating_sub(1),
                    "down" => *at = (*at + 1).min(v.len() - 1),
                    "enter" => {}
                    _ => return false,
                }
                *at
            }
            _ => return false,
        };
        // Enter on the film that is already chosen goes on to the next field.
        if key == "enter" && self.state.borrow().chosen.is_some() {
            return false;
        }
        // Moving on after choosing is choosing the other one.
        if key == "enter" || self.state.borrow().chosen.is_some() {
            Self::choose(&self.line, &self.state, i, n, shell, window, cx);
        }
        cx.notify();
        true
    }
}
