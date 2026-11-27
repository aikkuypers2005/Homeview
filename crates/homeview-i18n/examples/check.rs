//! Prints missing and unused translations for every language in `lang/`.

use std::path::Path;
use std::process;

use homeview_i18n::scanner::check_workspace;

fn main() {
    let workspace_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("crate lives under <workspace>/crates/homeview-i18n");

    let check = match check_workspace(workspace_root) {
        Ok(res) => res,
        Err(err) => {
            eprintln!("Could not check translations: {err}");
            process::exit(1);
        }
    };

    println!(
        "Found {} text(s), {} plural(s), and {} context phrase(s) in the app.",
        check.keys.texts.len(),
        check.keys.plurals.len(),
        check.keys.contexts.len()
    );

    if !check.keys.non_literals.is_empty() {
        println!();
        println!(
            "Non-literal calls ({} — these cannot be extracted for translators):",
            check.keys.non_literals.len()
        );
        for item in &check.keys.non_literals {
            println!(
                "  - {}:{}: {} ({})",
                item.file, item.line, item.call, item.reason
            );
        }
    }

    if check.reports.is_empty() {
        println!("No language files found in lang/.");
        return;
    }

    let mut incomplete_marked_complete = false;
    for lang in &check.reports {
        println!();
        let state = if lang.complete {
            "complete"
        } else {
            "in progress"
        };
        println!("=== {} ({}) [{}] ===", lang.name, lang.code, state);

        if lang.missing.is_empty() {
            println!("  Missing: none");
        } else {
            println!("  Missing ({}):", lang.missing.len());
            for item in &lang.missing {
                println!("    - {item}");
            }
            if lang.complete {
                incomplete_marked_complete = true;
            }
        }

        if lang.unused.is_empty() {
            println!("  No longer used: none");
        } else {
            println!("  No longer used ({}):", lang.unused.len());
            for item in &lang.unused {
                println!("    - {item}");
            }
        }
    }

    if incomplete_marked_complete {
        eprintln!(
            "\nOne or more languages marked complete = true still have missing translations."
        );
        process::exit(1);
    }
}
