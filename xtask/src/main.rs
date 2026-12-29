//! Developer tasks. `cargo xtask rule-coverage [--strict] [--only ID_PREFIX,…]`
//!
//! Rule coverage: every rule in `idazmahai_core::rules::RULES` must have at least one test
//! whose name contains `rule_<id>_` (lower-case, `-` → `_`). Prints a table; `--strict` exits
//! non-zero when any rule is uncovered, a test names an id that is not in the list, or a file in
//! `tests/all` is missing from its `main.rs`.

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
    let rules: BTreeSet<String> = idazmahai_core::rules::RULES.iter().map(|r| r.id.to_string()).collect();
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
    // Tests naming an id that is not in the list (renamed or removed rules).
    let known: BTreeSet<String> = rules.iter().map(|r| r.replace('-', "").to_uppercase()).collect();
    let stale: Vec<&String> = named.keys().filter(|k| !known.contains(*k)).collect();
    if !stale.is_empty() {
        println!("tests name unknown rule ids: {}", stale.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", "));
    }
    if !missing.is_empty() {
        println!("missing: {}", missing.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", "));
    }
    let unused = unused_tests(&root.join("crates"));
    if !unused.is_empty() {
        println!("test files that don't run, add them to the main.rs beside them: {}", unused.join(", "));
    }
    if strict && !(missing.is_empty() && stale.is_empty() && unused.is_empty()) {
        std::process::exit(1);
    }
}

/// Files in a crate's `tests/all` that its `main.rs` doesn't name: they would never be compiled.
fn unused_tests(crates: &Path) -> Vec<String> {
    let mut out = vec![];
    for c in fs::read_dir(crates).into_iter().flatten().flatten() {
        let all = c.path().join("tests/all");
        let main = fs::read_to_string(all.join("main.rs")).unwrap_or_default();
        for f in fs::read_dir(&all).into_iter().flatten().flatten().map(|f| f.path()) {
            let name = f.file_stem().unwrap_or_default().to_string_lossy().into_owned();
            let rust = f.extension().is_some_and(|x| x == "rs");
            if rust && name != "main" && !main.lines().any(|l| l == format!("mod {name};")) {
                out.push(f.display().to_string());
            }
        }
    }
    out
}

/// The letter prefix of a rule ID (`FT10` → `FT`), for `--only`.
fn prefix_of(rule: &str) -> String {
    rule.chars().take_while(|c| c.is_ascii_alphabetic()).collect()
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
