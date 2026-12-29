//! Rendering. Pure: reads [`App`] and draws a frame.

use idazmahai_core::settings::Module;
use ratatui::Frame;
use ratatui::layout::{Alignment, Constraint, Layout, Rect};
use ratatui::style::{Modifier, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::calendar::{CalendarEventStore, Monthly};
use ratatui::widgets::{Block, Borders, Cell as TCell, Clear, Paragraph, Row as TRow, Table, Wrap};
use secrecy::ExposeSecret;

use super::app::{App, LineNumbers, LoginMethod, Purpose, Screen, SecretKind};
use super::keymap::window;
use super::style::*;
use super::{comparison, icons, weather_chart};
use idazmahai_engine::charts::Chart;
use idazmahai_engine::input::fmt_dt;
use idazmahai_engine::picker::{Calendar, List, Picker, Row};
use idazmahai_engine::screen::{Col, Detail, W};

fn block(title: impl Into<Line<'static>>) -> Block<'static> {
    Block::new().borders(Borders::ALL).border_style(fg(BORDER)).title(title)
}

/// Draws the whole UI.
pub fn draw(f: &mut Frame, app: &App) {
    let area = f.area();
    f.render_widget(Block::new().style(Style::new().bg(BG).fg(FG)), area);
    if area.width < 40 || area.height < 12 {
        let p = Paragraph::new(format!("Idazmahai needs at least 40×12 (now {}×{})", area.width, area.height))
            .wrap(Wrap { trim: true });
        f.render_widget(p, area);
        return;
    }
    match &app.screen {
        Screen::Main => draw_main(f, app, area),
        Screen::Secret(kind, s) => draw_secret(f, app, *kind, s.expose_secret(), area),
        Screen::Totp { qr, base32 } => draw_totp(f, app, qr, base32.expose_secret(), area),
        Screen::Setup | Screen::Login => draw_auth(f, app, area),
    }
}

/// Header bar used by the full-screen pages.
fn header(f: &mut Frame, r: Rect, title: &str) {
    let l = Line::from(vec![
        Span::styled(" IDAZMAHAI ", fg(BG).bg(ACCENT).add_modifier(Modifier::BOLD)),
        Span::styled(format!("  {title}"), fg(FG).add_modifier(Modifier::BOLD)),
    ]);
    f.render_widget(Paragraph::new(l).style(Style::new().bg(SURFACE)), r);
}

/// The readable column of a full-screen page: the whole width up to 100 columns, with a margin.
fn page(area: Rect) -> Rect {
    let w = area.width.saturating_sub(4).min(100);
    Rect { x: area.x + 2, y: area.y, width: w, height: area.height }
}

fn draw_auth(f: &mut Frame, app: &App, area: Rect) {
    let setup = matches!(app.screen, Screen::Setup);
    let [top, body, bottom] =
        Layout::vertical([Constraint::Length(1), Constraint::Min(1), Constraint::Length(1)]).areas(area);
    header(f, top, if setup { "create your account" } else { "locked" });
    let mut lines = vec![Line::from("")];
    if setup {
        lines.push(Line::from("Welcome. Choose a username and a password (8 or more characters)."));
        lines.push(Line::styled(
            "The password unlocks your data on this computer. There is no server that can reset it,",
            fg(DIM),
        ));
        lines.push(Line::styled("so you'll get a recovery key next: keep it somewhere safe.", fg(DIM)));
    } else {
        lines.push(Line::from(format!("Hello, {}.", app.username)));
        lines.push(Line::styled(
            match app.login_method {
                LoginMethod::Password => "Unlock with your password.",
                LoginMethod::RecoveryKey => {
                    "Forgot your password? Type your 24-word recovery key, then choose a new password."
                }
                LoginMethod::RecoveryCode => {
                    "Forgot your password? Type one recovery code, then choose a new password."
                }
            },
            fg(DIM),
        ));
    }
    lines.push(Line::from(""));
    if let Some(p) = &app.prompt {
        lines.push(prompt_line(&p.label, &p.buf, p.masked));
    }
    lines.push(Line::from(""));
    if let Some(m) = &app.auth_message {
        lines.push(Line::styled(format!("✗ {m}"), fg(ERROR)));
    }
    f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), page(body));
    let hints: &[(&str, &str)] = if setup {
        &[("Enter", "next"), ("Esc", "start over"), ("Ctrl-c", "quit")]
    } else {
        &[("Enter", "unlock"), ("Tab", "forgot password"), ("Ctrl-c", "quit")]
    };
    f.render_widget(Paragraph::new(key_line(hints, FG)).style(Style::new().bg(SURFACE)), bottom);
}

fn prompt_line(label: &str, buf: &str, masked: bool) -> Line<'static> {
    let shown = if masked { "•".repeat(buf.chars().count()) } else { buf.to_string() };
    Line::from(vec![Span::styled(format!("{label} › "), fg(ACCENT)), Span::raw(shown), Span::styled("█", fg(ACCENT))])
}

fn draw_secret(f: &mut Frame, app: &App, kind: SecretKind, secret: &str, area: Rect) {
    let [top, body, cmd, bottom] =
        Layout::vertical([Constraint::Length(1), Constraint::Min(1), Constraint::Length(1), Constraint::Length(1)])
            .areas(area);
    let title = match kind {
        SecretKind::RecoveryKey => "your recovery key",
        SecretKind::RecoveryCodes => "your recovery codes",
    };
    header(f, top, title);
    let r = page(body);
    let mut lines = vec![Line::from("")];
    match kind {
        SecretKind::RecoveryKey => {
            lines.push(Line::from("If you forget your password, these 24 words are the only way back in."));
            lines.push(Line::styled(
                "They are shown once. Keep them offline: on paper, or in a password manager.",
                fg(DIM),
            ));
        }
        SecretKind::RecoveryCodes => {
            lines.push(Line::from(
                "Each code unlocks your account once if you forget your password or lose your phone.",
            ));
            lines.push(Line::styled("They are shown once. Keep them offline.", fg(DIM)));
        }
    }
    lines.push(Line::from(""));
    let words: Vec<&str> = secret.split_whitespace().collect();
    // As many columns as fit; every word is always shown, wrapping onto more rows.
    let cell = words.iter().map(|w| w.chars().count()).max().unwrap_or(8) + 5;
    let cols = (r.width as usize / cell).clamp(1, 6);
    for chunk in words.chunks(cols).enumerate() {
        let (row, ws) = chunk;
        let spans: Vec<Span> = ws
            .iter()
            .enumerate()
            .map(|(j, w)| {
                Span::styled(
                    format!("{:>2}. {:<width$}", row * cols + j + 1, w, width = cell - 4),
                    fg(FG).add_modifier(Modifier::BOLD),
                )
            })
            .collect();
        lines.push(Line::from(spans));
    }
    lines.push(Line::from(""));
    lines.push(Line::from(keys(
        &[("y", "copy to clipboard"), ("s", "save to a file…"), ("Enter", "I've saved it, continue")],
        FG,
    )));
    f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), r);
    draw_cmd(f, app, cmd);
    draw_toast_bar(f, app, bottom);
}

fn draw_totp(f: &mut Frame, app: &App, qr: &[String], base32: &str, area: Rect) {
    let [top, body, cmd, bottom] =
        Layout::vertical([Constraint::Length(1), Constraint::Min(1), Constraint::Length(1), Constraint::Length(1)])
            .areas(area);
    header(f, top, "turn on two-factor");
    let r = page(body);
    let mut lines = vec![
        Line::from(""),
        Line::from("1. Scan this code with an authenticator app (Aegis, Google Authenticator, 1Password, …)."),
        Line::styled("   Can't scan? Type this secret into the app instead:", fg(DIM)),
        Line::styled(format!("   {base32}"), fg(WARN).add_modifier(Modifier::BOLD)),
        Line::from("2. Type the 6-digit code the app shows."),
        Line::from(""),
    ];
    let fits = qr.first().is_some_and(|row| row.chars().count() as u16 <= r.width) && qr.len() as u16 + 8 <= r.height;
    if fits {
        lines.extend(qr.iter().map(|row| Line::styled(row.clone(), fg(FG))));
    } else {
        lines.push(Line::styled(
            "(the window is too small for the QR code: make it bigger, or type the secret above)",
            fg(WARN),
        ));
    }
    f.render_widget(Paragraph::new(lines), r);
    draw_cmd(f, app, cmd);
    draw_toast_bar(f, app, bottom);
}

fn draw_toast_bar(f: &mut Frame, app: &App, r: Rect) {
    let line = match &app.toast {
        Some((m, err, _)) => Line::styled(format!(" {m}"), fg(if *err { ERROR } else { OK })),
        None => Line::from(vec![Span::raw(" ")].into_iter().chain(keys(&app.hints(), FG)).collect::<Vec<_>>()),
    };
    f.render_widget(Paragraph::new(line).style(Style::new().bg(SURFACE)), r);
}

const RAIL_W: u16 = 10;

fn draw_main(f: &mut Frame, app: &App, area: Rect) {
    let [top, main, cmd, status] =
        Layout::vertical([Constraint::Length(1), Constraint::Min(5), Constraint::Length(1), Constraint::Length(1)])
            .areas(area);
    let right_w = if area.width < 90 { 0 } else { (area.width / 3).clamp(30, 64) };
    let [center, right, rail] =
        Layout::horizontal([Constraint::Min(30), Constraint::Length(right_w), Constraint::Length(RAIL_W)]).areas(main);
    draw_top(f, app, top);
    let picker = app.prompt.as_ref().and_then(|p| p.picker.as_ref());
    if let Some(form) = &app.form {
        let picker_h = picker.map_or(0, picker_height);
        let form_h = (form.fields.len() as u16 + 2).min(center.height.saturating_sub(4 + picker_h));
        let [list, fa, pa] =
            Layout::vertical([Constraint::Min(3), Constraint::Length(form_h), Constraint::Length(picker_h)])
                .areas(center);
        draw_list(f, app, list);
        draw_form(f, app, fa);
        if let Some(p) = picker {
            draw_picker(f, app, p, pa);
        }
        if right_w > 0 {
            draw_changes(f, app, right);
        }
    } else {
        if let Some(p) = picker {
            let h = picker_height(p).min(center.height.saturating_sub(3));
            let [list, pa] = Layout::vertical([Constraint::Min(3), Constraint::Length(h)]).areas(center);
            draw_list(f, app, list);
            draw_picker(f, app, p, pa);
        } else {
            draw_list(f, app, center);
        }
        if right_w > 0 {
            draw_right(f, app, right);
        }
    }
    draw_rail(f, app, rail);
    draw_cmd(f, app, cmd);
    draw_status(f, app, status, area);
    if app.help {
        draw_help(f, area);
    }
    if app.show_messages {
        draw_messages(f, app, area);
    }
}

/// `:messages`: the message history in a box, newest at the bottom; errors in red.
fn draw_messages(f: &mut Frame, app: &App, area: Rect) {
    let w = area.width.saturating_sub(4).min(120);
    let h = area.height.saturating_sub(4).min(30);
    let r = Rect { x: area.x + (area.width - w) / 2, y: area.y + (area.height - h) / 2, width: w, height: h };
    f.render_widget(Clear, r);
    let b = block(Line::from(vec![Span::styled(" Messages ", fg(ACCENT)), Span::styled("(any key closes) ", fg(DIM))]))
        .border_style(fg(ACCENT));
    let inner = b.inner(r);
    f.render_widget(b, r);
    let lines: Vec<Line> = if app.messages.is_empty() {
        vec![Line::styled("no messages yet", fg(DIM))]
    } else {
        app.messages.iter().map(|m| Line::styled(m.clone(), fg(if m.starts_with('✗') { ERROR } else { FG }))).collect()
    };
    // Wrapped, and scrolled so the newest message is visible.
    let width = inner.width.max(1) as usize;
    let total: usize = lines.iter().map(|l| l.width().div_ceil(width).max(1)).sum();
    let p = Paragraph::new(lines).wrap(Wrap { trim: false });
    f.render_widget(p.scroll(((total as u16).saturating_sub(inner.height), 0)), inner);
}

fn draw_top(f: &mut Frame, app: &App, r: Rect) {
    let m = app.module();
    let mut right = format!("{}:{}", window(m.module), m.name.to_uppercase());
    if m.views.len() > 1 {
        right.push_str(&format!(" · {}", app.view().name().to_uppercase()));
    }
    if app.form.is_some() {
        right.push_str(" // EDIT");
    }
    let left = Line::from(vec![Span::styled(" IDAZMAHAI ", fg(BG).bg(ACCENT).add_modifier(Modifier::BOLD))]);
    f.render_widget(Paragraph::new(left).style(Style::new().bg(SURFACE)), r);
    f.render_widget(
        Paragraph::new(Span::styled(format!("{right} "), fg(FG).add_modifier(Modifier::BOLD)))
            .alignment(Alignment::Right),
        r,
    );
}

fn draw_rail(f: &mut Frame, app: &App, r: Rect) {
    let b = Block::new().borders(Borders::LEFT).border_style(fg(BORDER));
    let inner = b.inner(r);
    f.render_widget(b, r);
    let tall = inner.height >= 36;
    let item = |lines: &mut Vec<Line<'static>>, i: usize| {
        let m = &app.modules[i];
        let active = i == app.cur;
        // The window you are in is green on a highlighted row, so it stands out at a glance.
        let (style, num) = if active {
            let s = fg(OK).bg(SURFACE_HI).add_modifier(Modifier::BOLD);
            (s, s)
        } else {
            (fg(FG), fg(KEY).add_modifier(Modifier::BOLD))
        };
        let bar = if active { Span::styled("▌", fg(OK)) } else { Span::raw(" ") };
        let pad = |text: String| {
            let w = (inner.width as usize).saturating_sub(1);
            if active { format!("{text:<w$}") } else { text }
        };
        // Notifications shows how many items are left next to its icon.
        let icon = if m.module == Module::Notifications && app.left > 0 {
            format!(" {} {}", m.icon, app.left)
        } else {
            format!(" {}", m.icon)
        };
        let icon_style = if m.module == Module::Notifications && app.left > 0 && !active {
            fg(WARN).add_modifier(Modifier::BOLD)
        } else {
            style
        };
        lines.push(Line::from(vec![
            bar.clone(),
            Span::styled(window(m.module).to_string(), num),
            Span::styled(pad(icon), icon_style),
        ]));
        lines.push(Line::from(vec![bar, Span::styled(pad(m.name.to_string()), style)]));
        if tall {
            lines.push(Line::from(""));
        }
    };
    let acc = app.modules.iter().position(|m| m.module == Module::Account);
    let mut lines = vec![];
    for i in 0..app.modules.len() {
        if Some(i) != acc {
            item(&mut lines, i);
        }
    }
    let mut tail = vec![Line::styled("─".repeat(inner.width as usize), fg(BORDER))];
    if let Some(a) = acc {
        item(&mut tail, a);
    }
    let tail_h = (tail.len() as u16).min(inner.height);
    let top_h = inner.height - tail_h;
    f.render_widget(Paragraph::new(lines), Rect { height: top_h, ..inner });
    f.render_widget(Paragraph::new(tail), Rect { y: inner.y + top_h, height: tail_h, ..inner });
}

fn gutter(app: &App, i: usize) -> String {
    match app.line_numbers {
        LineNumbers::Off => String::new(),
        LineNumbers::Absolute => format!("{:>3}", i + 1),
        LineNumbers::Relative if i == app.cursor => format!("{:<3}", i + 1),
        LineNumbers::Relative => format!("{:>3}", i.abs_diff(app.cursor)),
    }
}

fn draw_list(f: &mut Frame, app: &App, r: Rect) {
    let m = app.module();
    let view = app.view();
    let sub = if m.views.len() > 1 { format!(" · {}", view.name()) } else { String::new() };
    let mut extra = vec![];
    if let Some((c, asc)) = app.sort
        && let Some(col) = view.columns().get(c)
    {
        extra.push(format!("sort: {} {}", col.name.to_lowercase(), if asc { "↑" } else { "↓" }));
    }
    if let Some(t) = view.title_extra() {
        extra.push(t);
    }
    if let Some(s) = &app.status_filter {
        extra.push(format!("show: {s}"));
    }
    if !app.search.is_empty() {
        extra.push(format!("/{}", app.search));
    }
    if app.show_archived {
        extra.push("+archived".into());
    }
    let title = Line::from(vec![
        Span::styled(format!(" {} ", window(m.module)), fg(KEY).add_modifier(Modifier::BOLD)),
        Span::styled(format!("{}{sub} ", m.name), fg(FG).add_modifier(Modifier::BOLD)),
        Span::styled(format!("({}) {}", app.rows.len(), extra.join("  ")), fg(DIM)),
    ]);
    let focused = app.form.is_none();
    let b = block(title).border_style(fg(if focused { ACCENT } else { BORDER }));
    let inner = b.inner(r);
    f.render_widget(b, r);
    if app.rows.is_empty() {
        let txt = if app.search.is_empty() && app.status_filter.is_none() {
            let new = if view.lifecycle() || app.own_keys().iter().any(|(k, _)| *k == "n") { ": [n] new" } else { "" };
            format!("{}{new}", view.empty())
        } else {
            "nothing matches · [Esc] clear".to_string()
        };
        let line = hint_line(&txt);
        f.render_widget(Paragraph::new(vec![Line::from(""), line]).alignment(Alignment::Center), inner);
        return;
    }
    // A side-list view on a terminal too narrow for the right pane shows its rows here instead.
    let side_list_here = view.side_list() && f.area().width < 90;
    if !side_list_here && let Some(chart) = app.selected().and_then(|it| view.chart(it)) {
        match chart {
            Chart::Weather(d) => weather_chart::draw(&d, app.nerd_font, inner, f.buffer_mut()),
            Chart::Comparison(c) => comparison::draw(&c, inner, f.buffer_mut()),
        }
        return;
    }
    let cols: Vec<(usize, Col)> =
        view.columns().into_iter().enumerate().filter(|(_, c)| inner.width >= c.min_list_width).collect();
    let mut widths =
        vec![Constraint::Length(if app.line_numbers == LineNumbers::Off { 0 } else { 3 }), Constraint::Length(1)];
    widths.extend(cols.iter().map(|(_, c)| match c.width {
        W::Fixed(n) => Constraint::Length(n),
        W::Flex(n) => Constraint::Min(n),
    }));
    let mut header = vec![TCell::from(""), TCell::from("")];
    header.extend(cols.iter().map(|(i, c)| {
        let mark = match app.sort {
            Some((s, asc)) if s == *i => {
                if asc {
                    " ↑"
                } else {
                    " ↓"
                }
            }
            _ => "",
        };
        TCell::from(format!("{}{mark}", c.name))
    }));
    let visible = inner.height.saturating_sub(1).max(1) as usize;
    let offset = app.cursor.saturating_sub(visible - 1);
    let rows: Vec<TRow> = app
        .rows
        .iter()
        .enumerate()
        .skip(offset)
        .take(visible)
        .map(|(i, it)| {
            let mut cells = vec![
                TCell::from(gutter(app, i)).style(fg(DIM)),
                TCell::from(if it.archived { "⊘" } else { it.glyph.0 }).style(fg(tone(it.glyph.1))),
            ];
            cells.extend(cols.iter().map(|(ci, _)| {
                let c = it.cells.get(*ci);
                TCell::from(c.map(|c| c.text.clone()).unwrap_or_default()).style(fg(if it.archived {
                    DIM
                } else {
                    c.map_or(FG, |c| tone(c.tone))
                }))
            }));
            let row = TRow::new(cells);
            if i == app.cursor { row.style(Style::new().bg(SURFACE_HI).add_modifier(Modifier::BOLD)) } else { row }
        })
        .collect();
    let t = Table::new(rows, widths).header(TRow::new(header).style(fg(DIM))).column_spacing(1);
    f.render_widget(t, inner);
}

/// A hint text where `[x]` parts are drawn as keys.
fn hint_line(s: &str) -> Line<'static> {
    let mut spans = vec![];
    let mut rest = s;
    while let Some(a) = rest.find('[') {
        let Some(b) = rest[a..].find(']') else { break };
        spans.push(Span::styled(rest[..a].to_string(), fg(DIM)));
        spans.push(key(&rest[a + 1..a + b]));
        rest = &rest[a + b + 1..];
    }
    spans.push(Span::styled(rest.to_string(), fg(DIM)));
    Line::from(spans)
}

/// The rows of a [`View::side_list`] view in the right pane: a scrolling list with the cursor,
/// each row's glyph, title and first value, and the selected row's description below.
fn draw_side_list(f: &mut Frame, app: &App, r: Rect) {
    let b = block(Span::styled(format!(" {} ", app.view().name()), fg(FG)));
    let inner = b.inner(r);
    f.render_widget(b, r);
    let about: Vec<String> = app
        .selected()
        .map(|it| {
            it.details.iter().filter_map(|d| if let Detail::Text(t) = d { Some(t.clone()) } else { None }).collect()
        })
        .unwrap_or_default();
    let about_h = if about.is_empty() || inner.height < 10 { 0 } else { 3 };
    let list_h = inner.height.saturating_sub(about_h) as usize;
    let top = app.cursor.saturating_sub(list_h.saturating_sub(1));
    let w = inner.width as usize;
    let mut lines = vec![];
    for (i, it) in app.rows.iter().enumerate().skip(top).take(list_h) {
        let cur = i == app.cursor;
        let value = it.cells.get(1).map(|c| c.text.clone()).unwrap_or_default();
        let name_w = w.saturating_sub(value.chars().count() + 5);
        let name: String = it.title.chars().take(name_w).collect();
        let line = Line::from(vec![
            Span::styled(if cur { "▶ " } else { "  " }, fg(ACCENT)),
            Span::styled(format!("{} ", it.glyph.0), fg(tone(it.glyph.1))),
            Span::styled(format!("{name:<name_w$}"), if cur { fg(FG).add_modifier(Modifier::BOLD) } else { fg(FG) }),
            Span::styled(format!(" {value}"), fg(DIM)),
        ]);
        lines.push(if cur { line.style(Style::new().bg(SURFACE_HI)) } else { line });
    }
    f.render_widget(Paragraph::new(lines), Rect { height: list_h as u16, ..inner });
    if about_h > 0 {
        let a = Rect { y: inner.y + inner.height - about_h, height: about_h, ..inner };
        f.render_widget(Paragraph::new(about.join(" ")).style(fg(DIM)).wrap(Wrap { trim: true }), a);
    }
}

fn draw_right(f: &mut Frame, app: &App, r: Rect) {
    if app.view().side_list() {
        draw_side_list(f, app, r);
        return;
    }
    let b = block(Span::styled(" Details ", fg(FG)));
    let inner = b.inner(r);
    f.render_widget(b, r);
    let Some(it) = app.selected() else {
        return;
    };
    if (!app.details && !app.view().paged()) || it.details.is_empty() {
        let mut lines = vec![Line::from("")];
        if !it.details.is_empty() {
            lines.push(Line::from(keys(&[("Enter", "open"), ("e", "edit")], DIM)));
        }
        f.render_widget(Paragraph::new(lines).alignment(Alignment::Center), inner);
        return;
    }
    let mut lines: Vec<Line> = vec![];
    for d in &it.details {
        match d {
            Detail::Heading(h) => lines.push(Line::styled(h.clone(), fg(FG).add_modifier(Modifier::BOLD))),
            Detail::Kv(k, v, t) => lines.push(Line::from(vec![
                // At least one space after a long label.
                Span::styled(if k.chars().count() >= 15 { format!("{k} ") } else { format!("{k:<15}") }, fg(DIM)),
                Span::styled(v.clone(), fg(tone(*t))),
            ])),
            Detail::IconKv(i, k, v, t) => {
                let g = icons::glyph(*i, app.nerd_font);
                let k = if g.is_empty() { k.clone() } else { format!("{g} {k}") };
                lines.push(Line::from(vec![
                    Span::styled(format!("{k:<15}"), fg(DIM)),
                    Span::styled(v.clone(), fg(tone(*t))),
                ]));
            }
            Detail::Text(t) => lines.extend(t.lines().map(|l| Line::from(l.to_string()))),
            Detail::Markdown(m) => lines.extend(markdown(m)),
            Detail::Gap => lines.push(Line::from("")),
            Detail::Spans(parts) => lines.push(Line::from(
                parts
                    .iter()
                    .map(|(text, t, bold)| {
                        let st = fg(tone(*t));
                        Span::styled(text.clone(), if *bold { st.add_modifier(Modifier::BOLD) } else { st })
                    })
                    .collect::<Vec<_>>(),
            )),
            Detail::Big { value: big, unit, icon, side, tone: t } => {
                let first = format!("{unit}  {}", icon.map_or("", |i| icons::glyph(i, app.nerd_font)));
                let side: Vec<&str> = std::iter::once(first.as_str()).chain(side.iter().map(String::as_str)).collect();
                let style = fg(tone(*t)).add_modifier(Modifier::BOLD);
                match big_digits(big) {
                    Some(rows) => {
                        for (i, row) in rows.into_iter().enumerate() {
                            let mut spans = vec![Span::styled(row, style), Span::raw("  ")];
                            if let Some(s) = side.get(i) {
                                spans.push(Span::styled(s.to_string(), if i == 0 { style } else { fg(FG) }));
                            }
                            lines.push(Line::from(spans));
                        }
                    }
                    None => {
                        let mut spans = vec![Span::styled(big.clone(), style)];
                        spans.extend(side.iter().map(|s| Span::raw(format!("  {s}"))));
                        lines.push(Line::from(spans));
                    }
                }
            }
        }
    }
    if !app.history.is_empty() {
        lines.push(Line::from(""));
        lines.push(Line::styled("History", fg(DIM)));
        for (a, at) in &app.history {
            let when = idazmahai_core::time::from_micros(*at).to_zoned(app.clock().tz()).datetime();
            lines.push(Line::from(vec![
                Span::styled(format!(" {} ", fmt_dt(when)), fg(DIM)),
                Span::raw(a.replace('_', " ")),
            ]));
        }
    }
    if !app.view().paged() {
        lines.push(Line::from(""));
        // `e` is "edit" unless this view uses it for something else (Integrations: on/off).
        let own_e = app.own_keys().iter().any(|(k, _)| *k == "e");
        let footer: &[(&str, &str)] = if own_e { &[("Esc", "close")] } else { &[("e", "edit"), ("Esc", "close")] };
        lines.push(Line::from(keys(footer, DIM)));
    }
    f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

/// `s` in 3-row block digits (`0-9`, `-`, `.`), or None if it has other characters.
fn big_digits(s: &str) -> Option<[String; 3]> {
    let mut rows = [String::new(), String::new(), String::new()];
    for ch in s.chars() {
        let g: [&str; 3] = match ch {
            '0' => ["█▀█", "█ █", "▀▀▀"],
            '1' => ["▀█ ", " █ ", "▀▀▀"],
            '2' => ["▀▀█", "█▀▀", "▀▀▀"],
            '3' => ["▀▀█", " ▀█", "▀▀▀"],
            '4' => ["█ █", "▀▀█", "  ▀"],
            '5' => ["█▀▀", "▀▀█", "▀▀▀"],
            '6' => ["█▀▀", "█▀█", "▀▀▀"],
            '7' => ["▀▀█", "  █", "  ▀"],
            '8' => ["█▀█", "█▀█", "▀▀▀"],
            '9' => ["█▀█", "▀▀█", "▀▀▀"],
            '-' => ["   ", "▀▀▀", "   "],
            '.' => [" ", " ", "▀"],
            _ => return None,
        };
        for (r, part) in rows.iter_mut().zip(g) {
            if !r.is_empty() {
                r.push(' ');
            }
            r.push_str(part);
        }
    }
    Some(rows)
}

/// Light Markdown styling.
fn markdown(s: &str) -> Vec<Line<'static>> {
    let mut code = false;
    s.lines()
        .map(|l| {
            if l.trim_start().starts_with("```") {
                code = !code;
                return Line::styled(l.to_string(), fg(DIM));
            }
            if code {
                Line::styled(l.to_string(), fg(DIM))
            } else if let Some(h) = l.strip_prefix('#') {
                Line::styled(h.trim_start_matches('#').trim().to_string(), fg(ACCENT).add_modifier(Modifier::BOLD))
            } else if let Some(item) = l.trim_start().strip_prefix("- ").or_else(|| l.trim_start().strip_prefix("* ")) {
                Line::from(format!("  • {item}"))
            } else {
                Line::from(l.to_string())
            }
        })
        .collect()
}

fn draw_form(f: &mut Frame, app: &App, r: Rect) {
    let Some(form) = &app.form else { return };
    let mut title = vec![Span::styled(format!(" {} ", form.title), fg(ACCENT).add_modifier(Modifier::BOLD))];
    title.extend(keys(&[("w", "save"), ("q", "quit")], FG));
    title.push(Span::raw(" "));
    let b = block(Line::from(title)).border_style(fg(ACCENT));
    let inner = b.inner(r);
    f.render_widget(b, r);
    let label_w = form.fields.iter().map(|f| f.label.chars().count()).max().unwrap_or(10) + 1;
    let visible = inner.height.max(1) as usize;
    let offset = form.sel.saturating_sub(visible - 1);
    let lines: Vec<Line> = form
        .fields
        .iter()
        .enumerate()
        .skip(offset)
        .take(visible)
        .map(|(i, fl)| {
            let sel = i == form.sel;
            let bad = form.field_problems(i).next().is_some();
            let mark = if bad {
                Span::styled("✗", fg(ERROR))
            } else if fl.changed() {
                Span::styled("●", fg(WARN))
            } else {
                Span::raw(" ")
            };
            let shown = fl.display();
            let mut first = shown.lines().next().unwrap_or("").to_string();
            if shown.lines().count() > 1 {
                first.push('…');
            }
            let label_style = if fl.read_only {
                fg(BORDER)
            } else if sel {
                fg(ACCENT).add_modifier(Modifier::BOLD)
            } else {
                fg(DIM)
            };
            let mut spans = vec![
                Span::styled(if sel { "▶ " } else { "  " }, fg(ACCENT)),
                Span::styled(
                    format!("{:<label_w$}", format!("{}{}", fl.label, if fl.required { "*" } else { "" })),
                    label_style,
                ),
                mark,
                Span::raw(" "),
                Span::styled(first, if fl.value().is_none() { fg(DIM) } else { fg(FG) }),
            ];
            if fl.kind.multiline() {
                spans.push(Span::raw("  "));
                spans.push(key("E"));
                spans.push(Span::styled(" $EDITOR", fg(DIM)));
            }
            let line = Line::from(spans);
            if sel { line.style(Style::new().bg(SURFACE_HI)) } else { line }
        })
        .collect();
    f.render_widget(Paragraph::new(lines), inner);
}

/// The Changes pane: what will change, and per field whether it is valid.
fn draw_changes(f: &mut Frame, app: &App, r: Rect) {
    let Some(form) = &app.form else { return };
    let n = form.changes();
    let mut title = vec![Span::styled(format!(" Changes ({n}) "), fg(FG))];
    if n > 0 {
        title.push(Span::styled("unsaved ", fg(WARN)));
    }
    let b = block(Line::from(title));
    let inner = b.inner(r);
    f.render_widget(b, r);
    let mut lines = vec![];
    for fl in form.fields.iter().filter(|f| f.changed()) {
        lines.push(Line::styled(fl.label.to_string(), fg(FG).add_modifier(Modifier::BOLD)));
        if fl.kind.multiline() {
            let old = fl.saved.as_deref().map_or(0, |v| v.lines().count());
            let new = fl.value().map_or(0, |v| v.lines().count());
            lines.push(Line::styled(format!("  {old} → {new} lines"), fg(WARN)));
        } else {
            if !form.is_new {
                lines.push(Line::styled(format!("  - {}", fl.display_saved()), fg(ERROR)));
            }
            lines.push(Line::styled(format!("  + {}", fl.display()), fg(OK)));
        }
    }
    if n > 0 {
        lines.push(Line::styled("─".repeat(inner.width as usize), fg(BORDER)));
    }
    lines.push(Line::styled("Fields", fg(DIM)));
    for (i, fl) in form.fields.iter().enumerate().filter(|(_, f)| !f.read_only) {
        let probs: Vec<&str> = form.field_problems(i).collect();
        if probs.is_empty() {
            lines.push(Line::from(vec![Span::styled(" ✓ ", fg(OK)), Span::styled(fl.label.to_string(), fg(DIM))]));
        } else {
            lines.push(Line::from(vec![
                Span::styled(" ✗ ", fg(ERROR)),
                Span::styled(fl.label.to_string(), fg(FG).add_modifier(Modifier::BOLD)),
            ]));
            for p in probs {
                lines.push(Line::styled(format!("    {p}"), fg(ERROR)));
            }
        }
    }
    for p in form.general_problems() {
        lines.push(Line::styled(format!(" ✗ {p}"), fg(ERROR)));
    }
    for w in &form.warnings {
        lines.push(Line::styled(format!(" ⚠ {w}"), fg(WARN)));
    }
    lines.push(Line::from(""));
    lines.push(Line::from(keys(&[("u", "undo field"), ("U", "undo all")], DIM)));
    lines.push(Line::from(keys(&[("w", "save"), ("q", "discard")], DIM)));
    f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}

fn picker_height(p: &Picker) -> u16 {
    match p {
        Picker::Calendar(_) => 11,
        Picker::List(l) => (l.visible().len() as u16).clamp(1, 8) + 3 + u16::from(l.multi),
    }
}

fn draw_picker(f: &mut Frame, app: &App, p: &Picker, r: Rect) {
    let label = app.prompt.as_ref().map(|p| p.label.clone()).unwrap_or_default();
    let b = block(Span::styled(format!(" Pick — {label} "), fg(ACCENT))).border_style(fg(ACCENT));
    let inner = b.inner(r);
    f.render_widget(Clear, r);
    f.render_widget(b, r);
    match p {
        Picker::Calendar(c) => draw_calendar(f, app, c, inner),
        Picker::List(l) => draw_list_picker(f, l, inner),
    }
}

fn to_time_date(d: idazmahai_core::time::Date) -> Option<time::Date> {
    let m = time::Month::try_from(d.month() as u8).ok()?;
    time::Date::from_calendar_date(i32::from(d.year()), m, d.day() as u8).ok()
}

fn draw_calendar(f: &mut Frame, app: &App, c: &Calendar, r: Rect) {
    let today = app.clock().now_civil().date();
    let mut ev = CalendarEventStore::default();
    if let Some(t) = to_time_date(today) {
        ev.add(t, fg(OK).add_modifier(Modifier::BOLD | Modifier::UNDERLINED));
    }
    if let Some(s) = c.saved.and_then(to_time_date) {
        ev.add(s, fg(WARN));
    }
    if let Some(cur) = to_time_date(c.cursor) {
        ev.add(cur, Style::new().fg(BG).bg(ACCENT).add_modifier(Modifier::BOLD));
    }
    let Some(display) = to_time_date(c.cursor) else { return };
    let cal = Monthly::new(display, ev)
        .show_month_header(fg(FG).add_modifier(Modifier::BOLD))
        .show_weekdays_header(fg(DIM))
        .show_surrounding(fg(BORDER))
        .default_style(fg(FG));
    let [left, right] = Layout::horizontal([Constraint::Length(24), Constraint::Min(10)]).areas(r);
    f.render_widget(cal, left);
    let mut info = vec![Line::from(vec![
        Span::styled("picked  ", fg(DIM)),
        Span::styled(c.text(), fg(ACCENT).add_modifier(Modifier::BOLD)),
    ])];
    if let Some(t) = c.time {
        info.push(Line::from(vec![
            Span::styled("time    ", fg(DIM)),
            Span::styled(t.strftime("%H:%M").to_string(), fg(FG)),
        ]));
    }
    info.push(Line::from(vec![Span::styled("today   ", fg(DIM)), Span::styled(today.to_string(), fg(OK))]));
    if let Some(s) = c.saved {
        info.push(Line::from(vec![Span::styled("saved   ", fg(DIM)), Span::styled(s.to_string(), fg(WARN))]));
    }
    info.push(Line::from(""));
    info.push(Line::from(keys(&[("←→", "day"), ("↑↓", "week")], DIM)));
    info.push(Line::from(keys(&[("PgUp/PgDn", "month"), ("Home", "today")], DIM)));
    if c.time.is_some() {
        info.push(Line::from(keys(&[("Shift+↑↓", "±15 min"), ("Shift+←→", "±1 h")], DIM)));
    }
    info.push(Line::from(keys(&[("Enter", "set")], DIM)));
    f.render_widget(Paragraph::new(info), right);
}

fn draw_list_picker(f: &mut Frame, l: &List, r: Rect) {
    let rows = l.visible();
    let mut lines = vec![];
    if l.multi {
        let sel = l.selected_labels();
        lines.push(Line::from(vec![
            Span::styled("selected: ", fg(DIM)),
            Span::styled(if sel.is_empty() { "none".into() } else { sel.join(", ") }, fg(OK)),
        ]));
    }
    let h = r.height.saturating_sub(lines.len() as u16).max(1) as usize;
    let offset = l.cursor.saturating_sub(h - 1);
    for (i, row) in rows.iter().enumerate().skip(offset).take(h) {
        let cur = i == l.cursor;
        let (mark, text, style) = match row {
            Row::Opt(o) => {
                let o = &l.opts[*o];
                let on = l.selected.contains(&o.key);
                (
                    if l.multi { if on { "[x] " } else { "[ ] " } } else { "" },
                    o.label.clone(),
                    fg(if on { OK } else { FG }),
                )
            }
            Row::Create(t) => ("+ ", format!("create \"{t}\""), fg(ACCENT)),
        };
        let line = Line::from(vec![
            Span::styled(if cur { "▶ " } else { "  " }, fg(ACCENT)),
            Span::styled(format!("{mark}{text}"), style),
        ]);
        lines.push(if cur { line.style(Style::new().bg(SURFACE_HI)) } else { line });
    }
    if rows.is_empty() {
        lines.push(Line::styled("  nothing matches", fg(DIM)));
    }
    f.render_widget(Paragraph::new(lines), r);
}

fn draw_cmd(f: &mut Frame, app: &App, r: Rect) {
    if let Some(c) = &app.confirm {
        let line = Line::from(vec![
            Span::styled(format!("{} ", c.question), fg(WARN).add_modifier(Modifier::BOLD)),
            Span::styled(format!("[{}]", c.key), fg(KEY).add_modifier(Modifier::BOLD)),
            Span::styled(format!(" again to {} · ", c.yes), fg(FG)),
            Span::styled("[Esc]", fg(KEY).add_modifier(Modifier::BOLD)),
            Span::styled(format!(" {}", c.no), fg(FG)),
        ]);
        f.render_widget(Paragraph::new(line), r);
        return;
    }
    let line = match &app.prompt {
        Some(p) => match p.purpose {
            Purpose::Command => {
                Line::from(vec![Span::styled(":", fg(ACCENT)), Span::raw(p.buf.clone()), Span::styled("█", fg(ACCENT))])
            }
            Purpose::Search => {
                Line::from(vec![Span::styled("/", fg(ACCENT)), Span::raw(p.buf.clone()), Span::styled("█", fg(ACCENT))])
            }
            _ => {
                let mut l = prompt_line(&p.label, &p.buf, p.masked);
                if !p.hint.is_empty() {
                    l.spans.push(Span::styled(format!("   {}", p.hint), fg(DIM)));
                }
                l
            }
        },
        None => Line::styled("›", fg(DIM)),
    };
    f.render_widget(Paragraph::new(line), r);
}

fn draw_status(f: &mut Frame, app: &App, r: Rect, full: Rect) {
    let (badge, color) = match app.prompt.as_ref().map(|p| &p.purpose) {
        _ if app.confirm.is_some() => ("CONFIRM", ERROR),
        Some(Purpose::Command) => ("COMMAND", WARN),
        Some(Purpose::Search) => ("SEARCH", WARN),
        Some(_) => ("INSERT", WARN),
        None => ("NORMAL", ACCENT),
    };
    let pos = if let Some(form) = &app.form {
        format!("field {}/{}", form.sel + 1, form.fields.len())
    } else if app.rows.is_empty() {
        String::new()
    } else {
        format!("row {}/{}", app.cursor + 1, app.rows.len())
    };
    // The message (or position) on the right gets up to two thirds of the line, shortened with
    // "…" if longer (the full text is in :messages); the key hints fill what is left.
    let (text, colour) = match &app.toast {
        Some((m, err, _)) => (m.clone(), if *err { ERROR } else { OK }),
        None => (format!("{pos}  {}×{}", full.width, full.height), DIM),
    };
    let max = (r.width as usize * 2 / 3).max(10);
    let text = if text.chars().count() > max.saturating_sub(2) {
        format!(" {}… ", text.chars().take(max.saturating_sub(3)).collect::<String>())
    } else {
        format!(" {text} ")
    };
    let w = (Span::raw(text.as_str()).width() as u16).min(r.width);
    let left = Rect { width: r.width - w, ..r };
    let mut spans =
        vec![Span::styled(format!(" {badge} "), fg(BG).bg(color).add_modifier(Modifier::BOLD)), Span::raw(" ")];
    spans.extend(keys(&app.hints(), FG));
    f.render_widget(Paragraph::new(Line::from(spans)).style(Style::new().bg(SURFACE)), left);
    let right = Rect { x: r.x + r.width - w, width: w, ..r };
    f.render_widget(Clear, right);
    f.render_widget(Paragraph::new(Span::styled(text, fg(colour))).style(Style::new().bg(SURFACE)), right);
}

fn draw_help(f: &mut Frame, area: Rect) {
    let w = area.width.saturating_sub(4).min(96);
    let h = area.height.saturating_sub(2).min(34);
    let r = Rect { x: area.x + (area.width - w) / 2, y: area.y + (area.height - h) / 2, width: w, height: h };
    f.render_widget(Clear, r);
    let b = block(Line::from(vec![Span::styled(" Keys ", fg(ACCENT)), Span::styled("(any key closes) ", fg(DIM))]))
        .border_style(fg(ACCENT));
    let inner = b.inner(r);
    f.render_widget(b, r);
    let rows: &[(&str, &[(&str, &str)])] = &[
        ("Windows", &[("g1", "Tasks"), ("g2", "Events"), ("g3", "Money"), ("g4", "Career"), ("g5", "School")]),
        ("", &[("g6", "Food"), ("g7", "Wikis"), ("g8", "Lists"), ("g9", "Items"), ("g0", "Feeds"), ("ga", "Me")]),
        ("Move", &[("j/k", "down/up"), ("5j", "5 down"), ("gg/G", "top/bottom"), ("Ctrl-d/u", "half page")]),
        (
            "Views",
            &[
                ("[ ]", "sub-view"),
                ("/", "search"),
                ("f", "filter"),
                ("o", "sort (again: flip)"),
                ("O", "unsort"),
                ("zA", "archived"),
            ],
        ),
        (
            "Records",
            &[
                ("Enter", "details"),
                ("e", "edit"),
                ("n", "new"),
                ("d", "trash"),
                ("u", "undo trash"),
                ("y", "copy title"),
            ],
        ),
        (
            "Forms",
            &[
                ("j/k", "field"),
                ("Enter", "edit field"),
                ("E", "$EDITOR"),
                ("x", "clear"),
                ("u/U", "undo"),
                ("w", "save"),
                ("q", "discard"),
            ],
        ),
        (
            "Pickers",
            &[
                ("←→↑↓", "move"),
                ("PgUp/PgDn", "month"),
                ("Shift+arrows", "time"),
                ("Space", "toggle"),
                ("Enter", "set"),
            ],
        ),
        ("Typing", &[("Ctrl-u", "clear"), ("Ctrl-w", "word"), ("Ctrl-r", "saved value"), ("Esc", "cancel")]),
        ("App", &[("L", "lock"), ("?", "this help"), (":q", "quit")]),
        (
            "Commands",
            &[
                (":w", "save"),
                (":wq", "save+quit"),
                (":q!", "quit"),
                (":new <module>", ""),
                (":archive", ""),
                (":unarchive", ""),
            ],
        ),
        ("", &[(":trash", ""), (":restore", "trash"), (":passwd", ""), (":set nu|rnu|nonu", "")]),
    ];
    let mut lines = vec![];
    for (head, ks) in rows {
        let mut spans = vec![Span::styled(format!("{head:<10}"), fg(ACCENT))];
        spans.extend(keys(ks, FG));
        lines.push(Line::from(spans));
    }
    lines.push(Line::from(""));
    lines.push(Line::styled("Each module adds its own keys: they are listed on the status line.", fg(DIM)));
    f.render_widget(Paragraph::new(lines).wrap(Wrap { trim: false }), inner);
}
