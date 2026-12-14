//! Developer tasks. `cargo xtask rule-coverage [--strict] [--only ID_PREFIX,…]`
//!
//! Rule coverage (design/04-testing.md §9): every rule ID defined in
//! `design/00-core-spec.md` (a bold ID followed by a scope tag, or a bold ID starting a
//! bullet) must have at least one test whose name contains `rule_<id>_` (lower-case,
//! `-` → `_`). Prints a table; `--strict` exits non-zero when any rule is uncovered.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::Path;

fn main() {
    let args: Vec<String> = std::env::args().skip(1).collect();
    match args.first().map(String::as_str) {
        Some("rule-coverage") => rule_coverage(&args[1..]),
        _ => {
            eprintln!("usage: cargo xtask rule-coverage [--strict] [--only T,FT,…]");
            std::process::exit(2);
        }
    }
}

/// `cargo xtask rule-coverage`: prints each rule ID with its test count. Only `--strict` makes missing coverage an error.
fn rule_coverage(args: &[String]) {
    let strict = args.iter().any(|a| a == "--strict");
    let only: Option<Vec<String>> = args
        .iter()
        .position(|a| a == "--only")
        .and_then(|i| args.get(i + 1))
        .map(|s| s.split(',').map(str::to_string).collect());
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
    let spec = fs::read_to_string(root.join("design/00-core-spec.md")).expect("read core spec");
    let rules = defined_rules(&spec);
    let mut tests = String::new();
    collect_rs(&root.join("crates"), &mut tests);
    // Rule ids named by tests: `fn rule_l1_l2_db_…` covers L1 and L2 (leading id tokens).
    let mut named: BTreeMap<String, usize> = BTreeMap::new();
    for part in tests.split("fn rule_").skip(1) {
        let name: String = part.chars().take_while(|c| c.is_ascii_alphanumeric() || *c == '_').collect();
        let mut prev: Option<String> = None;
        for tok in name.split('_') {
            // A hyphenated id such as `F1-1` is written `f1_1` in a test name.
            if !tok.is_empty() && tok.chars().all(|c| c.is_ascii_digit()) {
                match prev.take() {
                    Some(p) => {
                        // `f1_1` names F1-1, not F1: move the count over.
                        if let Some(n) = named.get_mut(&p) {
                            *n -= 1;
                            if *n == 0 {
                                named.remove(&p);
                            }
                        }
                        *named.entry(format!("{p}{tok}")).or_default() += 1;
                        continue;
                    }
                    None => break,
                }
            }
            let letters = tok.chars().take_while(|c| c.is_ascii_alphabetic()).count();
            if letters == 0 || letters == tok.len() || !tok[letters..].chars().all(|c| c.is_ascii_digit()) {
                break;
            }
            let id = tok.to_uppercase();
            *named.entry(id.clone()).or_default() += 1;
            prev = Some(id);
        }
    }
    let covered: BTreeMap<String, usize> = rules
        .iter()
        .map(|r| (r.clone(), named.get(&r.replace('-', "").to_uppercase()).copied().unwrap_or(0)))
        .collect();
    let selected: Vec<&String> =
        rules.iter().filter(|r| only.as_ref().is_none_or(|o| o.iter().any(|p| prefix_of(r) == *p))).collect();
    let missing: Vec<&&String> = selected.iter().filter(|r| covered[**r] == 0).collect();
    println!("{:<8} tests", "rule");
    for r in &selected {
        println!("{:<8} {}", r, covered[*r]);
    }
    println!("\n{} / {} rules covered", selected.len() - missing.len(), selected.len());
    // Tests naming an ID the spec doesn't define (renamed or removed rules), `04-testing.md` §9.
    let known: BTreeSet<String> = rules.iter().map(|r| r.replace('-', "").to_uppercase()).collect();
    let stale: Vec<&String> = named.keys().filter(|k| !known.contains(*k)).collect();
    if !stale.is_empty() {
        println!("tests name unknown rule ids: {}", stale.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", "));
    }
    if !missing.is_empty() {
        println!("missing: {}", missing.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", "));
    }
    if strict && (!missing.is_empty() || !stale.is_empty()) {
        std::process::exit(1);
    }
}

/// The letter prefix of a rule ID (`FT10` → `FT`), for `--only`.
fn prefix_of(rule: &str) -> String {
    rule.chars().take_while(|c| c.is_ascii_alphabetic()).collect()
}

/// Rule definitions: lines like ``- **T4** `[ALWAYS]` …`` or ``- **CH3** purge() …``.
fn defined_rules(spec: &str) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    for line in spec.lines() {
        let l = line.trim_start();
        let Some(rest) = l.strip_prefix("- **") else { continue };
        let Some(end) = rest.find("**") else { continue };
        let id = &rest[..end];
        let letters = id.chars().take_while(|c| c.is_ascii_alphabetic()).count();
        let well_formed = letters > 0
            && letters < id.len()
            && id.chars().next().is_some_and(|c| c.is_ascii_uppercase())
            && id[letters..].chars().all(|c| c.is_ascii_digit() || c == '-');
        if well_formed {
            out.insert(id.to_string());
        }
    }
    out
}

/// Appends every `.rs` file under `dir` (skipping `target/`) to `out`.
fn collect_rs(dir: &Path, out: &mut String) {
    let Ok(rd) = fs::read_dir(dir) else { return };
    for e in rd.flatten() {
        let p = e.path();
        if p.is_dir() {
            if p.file_name().is_some_and(|n| n != "target") {
                collect_rs(&p, out);
            }
        } else if p.extension().is_some_and(|x| x == "rs") {
            out.push_str(&fs::read_to_string(&p).unwrap_or_default());
            out.push('\n');
        }
    }
}
