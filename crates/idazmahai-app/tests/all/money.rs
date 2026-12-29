//! Money's screens driven by keys: a transfer whose fields follow the accounts, and the short form
//! that records a payment.

use crate::common;

use common::Ui;
use gpui_kit::TestAppContext;
use idazmahai_engine::screen::Detail;

/// An account that needs no institute.
fn cash(ui: &Ui, title: &str, currency: &str, cx: &mut TestAppContext) {
    ui.press("n", cx);
    ui.input("Cash", cx);
    ui.press("enter", cx);
    ui.input(title, cx);
    ui.press("tab", cx);
    ui.input("For everyday things", cx);
    // Cash has no institute, so after the last 4 digits comes the currency.
    ui.press("tab tab ctrl-a", cx);
    ui.input(currency, cx);
    ui.press("ctrl-s", cx);
    let left = ui.read(cx, |s| s.ws.form.as_ref().map(|f| f.problems.clone()));
    assert_eq!(left, None);
}

#[gpui_kit::test]
fn a_transfer_asks_for_what_its_accounts_need(cx: &mut TestAppContext) {
    let ui = Ui::open(cx);
    ui.press("g m right", cx);
    cash(&ui, "Wallet", "EUR", cx);
    cash(&ui, "Dollars", "USD", cx);
    ui.press("left n right tab", cx);
    assert_eq!(ui.field(0, cx), "Transfer");
    ui.input("Trip money", cx);
    ui.press("tab", cx);
    ui.input("50", cx);
    ui.press("tab", cx);
    ui.input("Wallet", cx);
    ui.press("enter", cx);
    ui.input("Dollars", cx);
    ui.press("enter", cx);
    let shown = |cx: &mut TestAppContext, i: usize| ui.read(cx, |s| s.ws.form.as_ref().unwrap().shown(i));
    assert!(shown(cx, 5) && !shown(cx, 8), "two currencies, and no budget");
    ui.input("54.25", cx);
    ui.press("ctrl-s", cx);
    let row = ui.read(cx, |s| s.ws.selected().map(|r| (r.title.clone(), r.cells[4].text.clone())));
    assert_eq!(row, Some(("Trip money".into(), "Wallet → Dollars".into())));

    // The balance and what made it, beside the account.
    ui.press("right", cx);
    let big = ui.read(cx, |s| {
        s.ws.selected().and_then(|r| {
            r.details.iter().find_map(|d| match d {
                Detail::Big { value, .. } => Some(value.clone()),
                _ => None,
            })
        })
    });
    assert_eq!(big.as_deref(), Some("54.25 USD"));
}

#[gpui_kit::test]
fn a_payment_is_one_short_form(cx: &mut TestAppContext) {
    let ui = Ui::open(cx);
    ui.press("g m right", cx);
    cash(&ui, "Wallet", "EUR", cx);
    ui.press("right right n", cx);
    ui.input("Mail", cx);
    ui.press("tab", cx);
    ui.input("E-mail", cx);
    ui.press("tab", cx);
    ui.input("5", cx);
    ui.press("tab", cx);
    ui.input("Wallet", cx);
    ui.press("enter ctrl-s $", cx);
    assert_eq!(ui.read(cx, |s| s.ws.form.as_ref().unwrap().save_label), "Record payment");
    ui.press("ctrl-s 1", cx);
    assert_eq!(ui.read(cx, |s| s.attached), Some(("Payments", 0)));
    assert_eq!(ui.read(cx, |s| s.attachments()[0].1.len()), 1);
}
