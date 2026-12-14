//! Rendering (`design/01-ui.md` §3–§4, §11). Pure: reads [`App`] and draws a frame.

use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Color, Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Borders, Cell, Clear, Paragraph, Row, Table, Wrap};
use secrecy::ExposeSecret;
use termos_core::events::{EventData, EventStatus};
use termos_core::settings::Module;
use termos_core::tasks::{TaskData, TaskStatus};
use termos_core::time::Timestamp;

use super::app::{App, LineNumbers, LoginMethod, Purpose, RAIL, Rows, Screen, module_name, sub_views};
use super::forms::Check;
use crate::input::{fmt_dt, fmt_span};

const BG: Color = Color::Rgb(0x0E, 0x14, 0x16);
const SURFACE: Color = Color::Rgb(0x16, 0x1D, 0x1E);
const SURFACE_HI: Color = Color::Rgb(0x1E, 0x26, 0x28);
const FG: Color = Color::Rgb(0xDD, 0xE4, 0xE5);
const DIM: Color = Color::Rgb(0x85, 0x93, 0x97);
const BORDER: Color = Color::Rgb(0x3C, 0x49, 0x4C);
const ACCENT: Color = Color::Rgb(0x2F, 0xD9, 0xF4);
const ERROR: Color = Color::Rgb(0xFF, 0x6B, 0x6B);
const WARN: Color = Color::Rgb(0xFA, 0xCC, 0x15);
const OK: Color = Color::Rgb(0x4A, 0xDE, 0x80);

fn st(fg: Color) -> Style {
    Style::new().fg(fg)
}

fn block(title: impl Into<Line<'static>>) -> Block<'static> {
    Block::new().borders(Borders::ALL).border_type(BorderType::Plain).border_style(st(BORDER)).title(title)
}

/// Draws the whole UI.
pub fn draw(f: &mut Frame, app: &App) {
    let area = f.area();
    f.render_widget(Block::new().style(Style::new().bg(BG).fg(FG)), area);
    if area.width < 60 || area.height < 16 {
        let p = Paragraph::new(format!("TermOS needs at least 60×16 (now {}×{})", area.width, area.height))
            .alignment(Alignment::Center);
        f.render_widget(p, area);
        return;
    }
    match &app.screen {
        Screen::Main => draw_main(f, app, area),
        Screen::RecoveryKey(phrase) => draw_recovery_key(f, phrase.expose_secret(), area),
        Screen::Setup | Screen::Login => draw_auth(f, app, area),
    }
}

fn centered(area: Rect, w: u16, h: u16) -> Rect {
    let w = w.min(area.width);
    let h = h.min(area.height);
    Rect { x: area.x + (area.width - w) / 2, y: area.y + (area.height - h) / 2, width: w, height: h }
}

fn draw_auth(f: &mut Frame, app: &App, area: Rect) {
    let setup = matches!(app.screen, Screen::Setup);
    let r = centered(area, 64, 12);
    f.render_widget(Clear, r);
    let title = if setup { " TermOS — create your account " } else { " TermOS — locked " };
    let b = block(Span::styled(title, st(ACCENT).add_modifier(Modifier::BOLD)));
    let inner = b.inner(r);
    f.render_widget(b, r);
    let mut lines = vec![];
    if setup {
        lines.push(Line::from("Welcome. Choose a username and a password (8+ characters)."));
        lines.push(Line::styled("The password unlocks your data; there is no server to reset it.", st(DIM)));
    } else {
        lines.push(Line::from(format!("Hello, {}.", app.username)));
        let how = match app.login_method {
            LoginMethod::Password => "Unlock with your password.",
            LoginMethod::RecoveryKey => "Forgot the password: enter your 24-word recovery key.",
            LoginMethod::RecoveryCode => "Forgot the password: enter one recovery code.",
        };
        lines.push(Line::styled(how, st(DIM)));
    }
    lines.push(Line::from(""));
    if let Some(p) = &app.prompt {
        lines.push(prompt_line(p.label.as_str(), &p.buf, p.masked));
    }
    lines.push(Line::from(""));
    if let Some(m) = &app.auth_message {
        lines.push(Line::styled(format!("✗ {m}"), st(ERROR)));
    }
    let hint = if setup {
        "Enter next · Esc start over · Ctrl-c quit"
    } else {
        "Enter unlock · Tab forgot password · Ctrl-c quit"
    };
    lines.push(Line::styled(hint, st(DIM)));
    f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

fn prompt_line(label: &str, buf: &str, masked: bool) -> Line<'static> {
    let shown = if masked { "•".repeat(buf.chars().count()) } else { buf.to_string() };
    Line::from(vec![Span::styled(format!("{label} › "), st(ACCENT)), Span::raw(shown), Span::styled("█", st(ACCENT))])
}

fn draw_recovery_key(f: &mut Frame, phrase: &str, area: Rect) {
    let r = centered(area, 76, 16);
    f.render_widget(Clear, r);
    let b = block(Span::styled(" Your recovery key — write it down now ", st(WARN).add_modifier(Modifier::BOLD)));
    let inner = b.inner(r);
    f.render_widget(b, r);
    let words: Vec<&str> = phrase.split_whitespace().collect();
    let mut lines = vec![
        Line::from("If you forget your password, these 24 words are the only way back in."),
        Line::styled("They are shown once. Keep them offline (paper, password manager).", st(DIM)),
        Line::from(""),
    ];
    for (i, chunk) in words.chunks(6).enumerate() {
        let spans: Vec<Span> = chunk
            .iter()
            .enumerate()
            .map(|(j, w)| Span::styled(format!("{:>2}. {:<10}", i * 6 + j + 1, w), st(FG).add_modifier(Modifier::BOLD)))
            .collect();
        lines.push(Line::from(spans));
    }
    lines.push(Line::from(""));
    lines.push(Line::styled("Press Enter when you have saved it.", st(ACCENT)));
    f.render_widget(Paragraph::new(lines), inner);
}

fn draw_main(f: &mut Frame, app: &App, area: Rect) {
    let [top, main, cmd, status] =
        Layout::vertical([Constraint::Length(1), Constraint::Min(5), Constraint::Length(1), Constraint::Length(1)])
            .areas(area);
    let right_w = (area.width / 3).clamp(30, 60);
    let [center, right, rail] =
        Layout::horizontal([Constraint::Min(30), Constraint::Length(right_w), Constraint::Length(5)]).areas(main);
    draw_top(f, app, top);
    if let Some(s) = &app.edit {
        let form_h = (s.fields.len() as u16 + 2).min(center.height.saturating_sub(5));
        let [list, form] = Layout::vertical([Constraint::Min(3), Constraint::Length(form_h)]).areas(center);
        draw_list(f, app, list);
        draw_form(f, app, form);
        draw_changes(f, app, right);
    } else {
        draw_list(f, app, center);
        draw_right(f, app, right);
    }
    draw_rail(f, app, rail);
    draw_cmd(f, app, cmd);
    draw_status(f, app, status, area);
    if app.help {
        draw_help(f, area);
    }
}

fn draw_top(f: &mut Frame, app: &App, r: Rect) {
    let mode = app.active_mode.as_ref().map(|m| m.name.as_str().to_uppercase()).unwrap_or_default();
    let mut right = module_name(app.module);
    let subs = sub_views(app.module);
    if subs.len() > 1 {
        right = format!("{right} · {}", subs[app.sub].to_uppercase());
    }
    if app.edit.is_some() {
        right.push_str(" // EDIT");
    }
    let left = Line::from(vec![
        Span::styled(" TERMOS ", st(BG).bg(ACCENT).add_modifier(Modifier::BOLD)),
        Span::raw(" "),
        Span::styled(format!("[{mode}]"), st(ACCENT)),
    ]);
    f.render_widget(Paragraph::new(left).style(Style::new().bg(SURFACE)), r);
    f.render_widget(
        Paragraph::new(Span::styled(format!("{right} "), st(FG).add_modifier(Modifier::BOLD)))
            .alignment(Alignment::Right),
        r,
    );
}

fn draw_rail(f: &mut Frame, app: &App, r: Rect) {
    let b = block("");
    let inner = b.inner(r);
    f.render_widget(b, r);
    let compact = inner.height < 33;
    let mut lines = vec![];
    for (m, key, label, icon) in RAIL.iter().filter(|x| x.0 != Module::Account) {
        rail_item(&mut lines, app, *m, *key, label, icon, compact);
    }
    let acc = RAIL.iter().find(|x| x.0 == Module::Account).expect("account in rail");
    let mut tail = vec![];
    tail.push(Line::styled("───", st(BORDER)));
    rail_item(&mut tail, app, acc.0, acc.1, acc.2, acc.3, true);
    let top_h = inner.height.saturating_sub(tail.len() as u16);
    lines.truncate(top_h as usize);
    f.render_widget(Paragraph::new(lines), Rect { height: top_h, ..inner });
    f.render_widget(Paragraph::new(tail), Rect { y: inner.y + top_h, height: inner.height - top_h, ..inner });
}

fn rail_item(lines: &mut Vec<Line<'static>>, app: &App, m: Module, _key: char, label: &str, icon: &str, compact: bool) {
    let active = app.module == m;
    let style = if active {
        st(ACCENT).add_modifier(Modifier::BOLD)
    } else if !app.enabled(m) {
        st(BORDER)
    } else {
        st(FG)
    };
    let bar = if active { Span::styled("▌", st(ACCENT)) } else { Span::raw(" ") };
    lines.push(Line::from(vec![bar.clone(), Span::styled(format!("{icon} "), style)]));
    lines.push(Line::from(vec![bar, Span::styled(label.to_string(), style)]));
    if !compact {
        lines.push(Line::from(""));
    }
}

fn gutter(app: &App, i: usize) -> String {
    match app.line_numbers {
        LineNumbers::Off => String::new(),
        LineNumbers::Absolute => format!("{:>3} ", i + 1),
        LineNumbers::Relative if i == app.cursor => format!("{:<3} ", i + 1),
        LineNumbers::Relative => format!("{:>3} ", i.abs_diff(app.cursor)),
    }
}

fn task_glyph(t: &TaskData, app: &App) -> (&'static str, Color) {
    let c = app.clock();
    match t.status {
        TaskStatus::Todo if t.is_overdue(c) => ("●", ERROR),
        TaskStatus::Todo if !t.is_available(c) => ("●", DIM),
        TaskStatus::Todo => ("●", FG),
        TaskStatus::InProgress if t.is_overdue(c) => ("◐", ERROR),
        TaskStatus::InProgress => ("◐", ACCENT),
        TaskStatus::Waiting => ("◌", WARN),
        TaskStatus::Done => ("✓", OK),
        TaskStatus::Cancelled => ("✗", DIM),
    }
}

fn event_glyph(e: &EventData, app: &App) -> (&'static str, Color) {
    let now = app.clock().now();
    match e.status {
        EventStatus::Cancelled => ("✗", DIM),
        _ if e.attended => ("✓", OK),
        _ if e.missed(app.clock()) => ("!", ERROR),
        _ if e.start_at() <= now && now < e.end_at() => ("◉", ACCENT),
        _ if e.end_at() <= now => ("○", DIM),
        _ => ("○", FG),
    }
}

fn micros(us: i64) -> String {
    Timestamp::from_microsecond(us)
        .map(|t| fmt_dt(t.to_zoned(jiff::tz::TimeZone::system()).datetime()))
        .unwrap_or_default()
}

fn draw_list(f: &mut Frame, app: &App, r: Rect) {
    let subs = sub_views(app.module);
    let sub = if subs.len() > 1 { format!(" · {}", subs[app.sub]) } else { String::new() };
    let filt = if app.filter.is_empty() { String::new() } else { format!(" /{}", app.filter) };
    let name = format!("{:?}", app.module);
    let title = Line::from(vec![
        Span::styled(format!(" {name}{sub} "), st(FG).add_modifier(Modifier::BOLD)),
        Span::styled(format!("({}){filt} ", app.rows.len()), st(DIM)),
    ]);
    let focused = app.edit.is_none();
    let b = block(title).border_style(st(if focused { ACCENT } else { BORDER }));
    let inner = b.inner(r);
    f.render_widget(b, r);
    if matches!(app.rows, Rows::NotYet) {
        let msg = vec![
            Line::from(""),
            Line::styled(format!("{name} is not in v0 yet."), st(FG)),
            Line::styled("Its data model and rules exist (see design/); the screens come next.", st(DIM)),
            Line::styled("Available now: Tasks (gt), Events (ge), Wikis (gw), Account (ga).", st(DIM)),
        ];
        f.render_widget(Paragraph::new(msg).alignment(Alignment::Center), inner);
        return;
    }
    if app.rows.is_empty() {
        let hint = match app.module {
            Module::Tasks => "n: new task",
            Module::Events => "n: new event",
            Module::Wikis => "n: new page",
            _ => "nothing here",
        };
        let txt = if app.filter.is_empty() {
            hint.to_string()
        } else {
            format!("no match for /{} · Esc clears", app.filter)
        };
        f.render_widget(
            Paragraph::new(vec![Line::from(""), Line::styled(txt, st(DIM))]).alignment(Alignment::Center),
            inner,
        );
        return;
    }
    let wide = inner.width >= 90;
    let (header, widths, rows): (Vec<&str>, Vec<Constraint>, Vec<Row>) = match &app.rows {
        Rows::Tasks(v) => {
            let mut w = vec![Constraint::Length(4), Constraint::Length(2), Constraint::Min(12), Constraint::Length(16)];
            let mut h = vec!["", "", "TITLE", "DUE ↑"];
            if wide {
                h.extend(["REVIEW", "EST"]);
                w.extend([Constraint::Length(10), Constraint::Length(7)]);
            }
            let rows = v
                .iter()
                .enumerate()
                .map(|(i, t)| {
                    let (g, c) = task_glyph(t, app);
                    let mut cells = vec![
                        Cell::from(gutter(app, i)).style(st(DIM)),
                        Cell::from(g).style(st(c)),
                        Cell::from(t.title.as_str().to_string()),
                        Cell::from(fmt_dt(t.due_date)).style(st(if t.is_overdue(app.clock()) { ERROR } else { FG })),
                    ];
                    if wide {
                        cells.push(Cell::from(t.review_date.map(|d| d.to_string()).unwrap_or_default()).style(st(DIM)));
                        cells.push(
                            Cell::from(t.estimate.as_ref().map(|s| fmt_span(&s.0)).unwrap_or_default()).style(st(DIM)),
                        );
                    }
                    Row::new(cells)
                })
                .collect();
            (h, w, rows)
        }
        Rows::Events(v) => {
            let h = vec!["", "", "WHEN", "TITLE", "DURATION"];
            let w = vec![
                Constraint::Length(4),
                Constraint::Length(2),
                Constraint::Length(17),
                Constraint::Min(12),
                Constraint::Length(9),
            ];
            let rows = v
                .iter()
                .enumerate()
                .map(|(i, e)| {
                    let (g, c) = event_glyph(e, app);
                    let dur = e.start.until(e.end).map(|s| fmt_span(&s)).unwrap_or_default();
                    Row::new(vec![
                        Cell::from(gutter(app, i)).style(st(DIM)),
                        Cell::from(g).style(st(c)),
                        Cell::from(e.start.strftime("%a %m-%d %H:%M").to_string()),
                        Cell::from(e.title.as_str().to_string()),
                        Cell::from(dur).style(st(DIM)),
                    ])
                })
                .collect();
            (h, w, rows)
        }
        Rows::Wikis(v) => {
            let h = vec!["", "TITLE", "UPDATED"];
            let w = vec![Constraint::Length(4), Constraint::Min(12), Constraint::Length(16)];
            let rows = v
                .iter()
                .enumerate()
                .map(|(i, p)| {
                    Row::new(vec![
                        Cell::from(gutter(app, i)).style(st(DIM)),
                        Cell::from(p.title.as_str().to_string()),
                        Cell::from(fmt_dt(p.meta.updated_at.to_zoned(app.clock().tz()).datetime())).style(st(DIM)),
                    ])
                })
                .collect();
            (h, w, rows)
        }
        Rows::Profile(v) => {
            let rows = v
                .iter()
                .enumerate()
                .map(|(i, (k, val))| {
                    Row::new(vec![
                        Cell::from(gutter(app, i)).style(st(DIM)),
                        Cell::from(k.clone()).style(st(DIM)),
                        Cell::from(val.clone()),
                    ])
                })
                .collect();
            (vec!["", "", ""], vec![Constraint::Length(4), Constraint::Length(16), Constraint::Min(10)], rows)
        }
        Rows::Modes(v) => {
            let rows = v
                .iter()
                .enumerate()
                .map(|(i, m)| {
                    let mods: Vec<String> = m.modules.iter().map(|x| format!("{x:?}")).collect();
                    Row::new(vec![
                        Cell::from(gutter(app, i)).style(st(DIM)),
                        Cell::from(if m.is_active { "●" } else { " " }).style(st(ACCENT)),
                        Cell::from(m.name.as_str().to_string()),
                        Cell::from(mods.join(", ")).style(st(DIM)),
                    ])
                })
                .collect();
            (
                vec!["", "", "MODE", "MODULES"],
                vec![Constraint::Length(4), Constraint::Length(2), Constraint::Length(12), Constraint::Min(10)],
                rows,
            )
        }
        Rows::Trash(v) => {
            let rows = v
                .iter()
                .enumerate()
                .map(|(i, t)| {
                    Row::new(vec![
                        Cell::from(gutter(app, i)).style(st(DIM)),
                        Cell::from(t.record_type).style(st(DIM)),
                        Cell::from(t.title.clone()),
                        Cell::from(micros(t.trashed_at)).style(st(DIM)),
                    ])
                })
                .collect();
            (
                vec!["", "TYPE", "TITLE", "TRASHED"],
                vec![Constraint::Length(4), Constraint::Length(6), Constraint::Min(10), Constraint::Length(16)],
                rows,
            )
        }
        Rows::NotYet => unreachable!(),
    };
    // Keep the cursor visible: scroll by whole pages of the visible height.
    let visible = inner.height.saturating_sub(1).max(1) as usize;
    let offset = app.cursor.saturating_sub(visible - 1);
    let rows: Vec<Row> =
        rows.into_iter()
            .enumerate()
            .skip(offset)
            .take(visible)
            .map(|(i, row)| {
                if i == app.cursor { row.style(Style::new().bg(SURFACE_HI).add_modifier(Modifier::BOLD)) } else { row }
            })
            .collect();
    let t = Table::new(rows, widths).header(Row::new(header).style(st(DIM)));
    f.render_widget(t, inner);
}

fn kv(k: &str, v: impl Into<String>) -> Line<'static> {
    Line::from(vec![Span::styled(format!("{k:<15}"), st(DIM)), Span::raw(v.into())])
}

fn draw_right(f: &mut Frame, app: &App, r: Rect) {
    let b = block(Span::styled(" Details ", st(FG)));
    let inner = b.inner(r);
    f.render_widget(b, r);
    if !app.details || app.rows.is_empty() {
        let hint = match app.rows {
            Rows::Modes(_) => "Enter: activate",
            Rows::Trash(_) => "r: restore • D: purge",
            Rows::NotYet | Rows::Profile(_) => "",
            _ => "Enter: open • e: edit",
        };
        f.render_widget(
            Paragraph::new(vec![Line::from(""), Line::styled(hint, st(DIM))]).alignment(Alignment::Center),
            inner,
        );
        return;
    }
    let i = app.cursor;
    let c = app.clock();
    let mut lines: Vec<Line> = vec![];
    match &app.rows {
        Rows::Tasks(v) => {
            let t = &v[i];
            lines.push(Line::styled(t.title.as_str().to_string(), st(FG).add_modifier(Modifier::BOLD)));
            lines.push(Line::from(""));
            let mut status = format!("{:?}", t.status);
            if t.is_overdue(c) {
                status.push_str(" · overdue");
            } else if t.status == TaskStatus::Todo && !t.is_available(c) {
                status.push_str(" · not yet available");
            }
            lines.push(kv("Status", status));
            lines.push(kv("Due", fmt_dt(t.due_date)));
            if t.original_due_date != t.due_date {
                lines.push(kv("Original due", fmt_dt(t.original_due_date)));
            }
            if let Some(a) = t.available_from {
                lines.push(kv("Available from", fmt_dt(a)));
            }
            if let Some(d) = t.review_date {
                lines.push(kv("Review", d.to_string()));
            }
            if let Some(e) = &t.estimate {
                lines.push(kv("Estimate", fmt_span(&e.0)));
            }
            if let Some(w) = &t.waiting_on {
                lines.push(kv("Waiting on", w.as_str().to_string()));
            }
            lines.push(kv("Time zone", t.tz.as_str().to_string()));
            if t.series.is_some() {
                lines.push(kv("Series", "generated by a recurring series"));
            }
            if let Some(d) = &t.description {
                lines.push(Line::from(""));
                lines.extend(d.as_str().lines().map(|l| Line::from(l.to_string())));
            }
        }
        Rows::Events(v) => {
            let e = &v[i];
            lines.push(Line::styled(e.title.as_str().to_string(), st(FG).add_modifier(Modifier::BOLD)));
            lines.push(Line::from(""));
            let mut status = format!("{:?}", e.status);
            if e.attended {
                status.push_str(" · attended");
            } else if e.missed(c) {
                status.push_str(" · missed");
            }
            lines.push(kv("Status", status));
            lines.push(kv("Start", fmt_dt(e.start)));
            lines.push(kv("End", fmt_dt(e.end)));
            lines.push(kv("Time zone", e.tz.as_str().to_string()));
            if let Some(d) = &e.description {
                lines.push(Line::from(""));
                lines.extend(d.as_str().lines().map(|l| Line::from(l.to_string())));
            }
        }
        Rows::Wikis(v) => {
            let w = &v[i];
            lines.push(Line::styled(w.title.as_str().to_string(), st(FG).add_modifier(Modifier::BOLD)));
            lines.push(Line::from(""));
            lines.extend(markdown(w.notes.as_str()));
        }
        _ => {}
    }
    if !app.history.is_empty() {
        lines.push(Line::from(""));
        lines.push(Line::styled("History", st(DIM)));
        for (a, at) in &app.history {
            lines.push(Line::from(vec![
                Span::styled(format!(" {} ", micros(*at)), st(DIM)),
                Span::raw(a.replace('_', " ")),
            ]));
        }
    }
    lines.push(Line::from(""));
    lines.push(Line::styled("e edit · Esc close", st(DIM)));
    f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

/// Minimal Markdown styling for the wiki reader (`01-ui.md` §10.7).
fn markdown(s: &str) -> Vec<Line<'static>> {
    let mut code = false;
    s.lines()
        .map(|l| {
            if l.trim_start().starts_with("```") {
                code = !code;
                return Line::styled(l.to_string(), st(DIM));
            }
            if code {
                Line::styled(l.to_string(), st(DIM))
            } else if let Some(h) = l.strip_prefix('#') {
                Line::styled(h.trim_start_matches('#').trim().to_string(), st(ACCENT).add_modifier(Modifier::BOLD))
            } else if let Some(item) = l.trim_start().strip_prefix("- ").or_else(|| l.trim_start().strip_prefix("* ")) {
                Line::from(format!("  • {item}"))
            } else {
                Line::from(l.to_string())
            }
        })
        .collect()
}

fn draw_form(f: &mut Frame, app: &App, r: Rect) {
    let Some(s) = &app.edit else { return };
    let title = Line::from(vec![
        Span::styled(format!(" {} ", s.title()), st(ACCENT).add_modifier(Modifier::BOLD)),
        Span::styled("w save  q quit ", st(DIM)),
    ]);
    let b = block(title).border_style(st(ACCENT));
    let inner = b.inner(r);
    f.render_widget(b, r);
    let lines: Vec<Line> = s
        .fields
        .iter()
        .enumerate()
        .map(|(i, fl)| {
            let sel = i == s.sel;
            let marker = if sel { "▶ " } else { "  " };
            let changed = if fl.changed() { "●" } else { " " };
            let val = fl.value().unwrap_or("∅");
            let mut first = val.lines().next().unwrap_or("").to_string();
            if val.lines().count() > 1 {
                first.push('…');
            }
            let mut spans = vec![
                Span::styled(marker, st(ACCENT)),
                Span::styled(format!("{:<15}", fl.label), if sel { st(ACCENT) } else { st(DIM) }),
                Span::styled(format!("{changed} "), st(WARN)),
                Span::styled(first, if fl.value().is_none() { st(DIM) } else { st(FG) }),
            ];
            if fl.ty.multiline() {
                spans.push(Span::styled("   ↗ $EDITOR", st(DIM)));
            }
            let line = Line::from(spans);
            if sel { line.style(Style::new().bg(SURFACE_HI)) } else { line }
        })
        .collect();
    f.render_widget(Paragraph::new(lines), inner);
}

fn draw_changes(f: &mut Frame, app: &App, r: Rect) {
    let Some(s) = &app.edit else { return };
    let n = s.changes();
    let mut title = vec![Span::styled(format!(" Changes ({n}) "), st(FG))];
    if n > 0 {
        title.push(Span::styled("unsaved ", st(WARN)));
    }
    let b = block(Line::from(title));
    let inner = b.inner(r);
    f.render_widget(b, r);
    let mut lines = vec![];
    for fl in s.fields.iter().filter(|f| f.changed()) {
        lines.push(Line::styled(fl.label.to_string(), st(FG).add_modifier(Modifier::BOLD)));
        if fl.ty.multiline() {
            let old = fl.saved.as_deref().map_or(0, |v| v.lines().count());
            let new = fl.value().map_or(0, |v| v.lines().count());
            lines.push(Line::styled(format!("  {old} → {new} lines"), st(WARN)));
        } else {
            if !s.is_new() {
                lines.push(Line::styled(format!("  - {}", fl.saved.as_deref().unwrap_or("∅")), st(ERROR)));
            }
            lines.push(Line::styled(format!("  + {}", fl.value().unwrap_or("∅")), st(OK)));
        }
    }
    lines.push(Line::styled("─".repeat(inner.width as usize), st(BORDER)));
    lines.push(Line::styled("Checks", st(DIM)));
    let mut checks = s.checks.clone();
    checks.sort_by_key(|c| match c {
        Check::Fail(_) => 0,
        Check::Warn(_) => 1,
        Check::Pass(_) => 2,
    });
    for c in &checks {
        lines.push(match c {
            Check::Fail(m) => Line::styled(format!(" ✗ {m}"), st(ERROR)),
            Check::Warn(m) => Line::styled(format!(" ⚠ {m}"), st(WARN)),
            Check::Pass(m) => Line::styled(format!(" ✓ {m}"), st(OK)),
        });
    }
    lines.push(Line::from(""));
    lines.push(Line::styled("u undo field  U undo all", st(DIM)));
    lines.push(Line::styled("w save        q discard", st(DIM)));
    f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

fn draw_cmd(f: &mut Frame, app: &App, r: Rect) {
    let line = match &app.prompt {
        Some(p) => match p.purpose {
            Purpose::Command => {
                Line::from(vec![Span::styled(":", st(ACCENT)), Span::raw(p.buf.clone()), Span::styled("█", st(ACCENT))])
            }
            Purpose::Search => {
                Line::from(vec![Span::styled("/", st(ACCENT)), Span::raw(p.buf.clone()), Span::styled("█", st(ACCENT))])
            }
            _ => prompt_line(&p.label, &p.buf, p.masked),
        },
        None => Line::styled("›", st(DIM)),
    };
    f.render_widget(Paragraph::new(line), r);
}

fn draw_status(f: &mut Frame, app: &App, r: Rect, full: Rect) {
    let (badge, color) = match app.prompt.as_ref().map(|p| &p.purpose) {
        Some(Purpose::Command) => ("COMMAND", WARN),
        Some(Purpose::Search) => ("SEARCH", WARN),
        Some(_) => ("INSERT", WARN),
        None => ("NORMAL", ACCENT),
    };
    let pos = if let Some(s) = &app.edit {
        format!("field {}/{}", s.sel + 1, s.fields.len())
    } else if app.rows.is_empty() {
        String::new()
    } else {
        format!("row {}/{}", app.cursor + 1, app.rows.len())
    };
    let mut hint = app.hints().to_string();
    if let Some(Purpose::Field) = app.prompt.as_ref().map(|p| &p.purpose)
        && let Some(s) = &app.edit
    {
        hint = format!("{} · {hint}", s.fields[s.sel].ty.hint());
    }
    let left = Line::from(vec![
        Span::styled(format!(" {badge} "), st(BG).bg(color).add_modifier(Modifier::BOLD)),
        Span::styled(format!(" {hint}"), st(DIM)),
    ]);
    f.render_widget(Paragraph::new(left).style(Style::new().bg(SURFACE)), r);
    let right = match &app.toast {
        Some((m, err, _)) => Span::styled(format!("{m}  "), st(if *err { ERROR } else { OK })),
        None => Span::styled(format!("{pos}  {}×{} ", full.width, full.height), st(DIM)),
    };
    // Toasts win over hints: draw them with a background so they stay readable over long hints.
    let w = (right.width() as u16).min(r.width);
    let rr = Rect { x: r.x + r.width - w, width: w, ..r };
    f.render_widget(Paragraph::new(right).style(Style::new().bg(SURFACE)), rr);
}

fn draw_help(f: &mut Frame, area: Rect) {
    let r = centered(area, 78, 30);
    f.render_widget(Clear, r);
    let b = block(Span::styled(" Keys (any key closes) ", st(ACCENT)));
    let inner = b.inner(r);
    f.render_widget(b, r);
    let rows: &[(&str, &str)] = &[
        ("Move", "j/k ↑/↓ · 5j · gg/G · Ctrl-d/Ctrl-u"),
        ("Modules", "gt tasks · ge events · gw wikis · ga account (gf gj gc gn gk gi gF: not in v0)"),
        ("Sub-views", "[ and ]"),
        ("Records", "Enter details · e edit · n new · d trash · u undo trash (30 s)"),
        ("Tasks", "s start · c complete · W wait · r resume · C cancel · R reviewed · O reopen"),
        ("Events", "a attended · A unmark · C cancel · r reinstate"),
        ("Account", "Modes: Enter activates · Trash: r restore, D purge"),
        ("Edit session", "j/k field · Enter edit · E $EDITOR · x clear · u/U undo · w save · q discard"),
        ("Command line", "Ctrl-u clear · Ctrl-w word · Ctrl-r saved value · Esc cancel"),
        ("Search", "/text filters the list · Esc clears"),
        ("Commands", ":w :q :wq :q! :mode <name> :new [module] :trash :restore"),
        ("", ":passwd :lock :messages :set nu|rnu|nonu :help"),
        ("Lock", "L or :lock (also automatic after the idle time in config)"),
    ];
    let lines: Vec<Line> = rows
        .iter()
        .map(|(k, v)| Line::from(vec![Span::styled(format!("{k:<14}"), st(ACCENT)), Span::raw(v.to_string())]))
        .collect();
    f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}
