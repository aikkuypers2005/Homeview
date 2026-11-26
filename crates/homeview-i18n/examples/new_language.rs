//! Generates a starter `lang/<code>.toml` file listing every translatable text in the app.
//!
//! Usage:
//!   cargo run -p homeview-i18n --example new_language -- de Deutsch

use std::env;
use std::fmt::Write as _;
use std::fs;
use std::path::Path;
use std::process;

use homeview_i18n::scanner::{required_plural_categories, scan_workspace};
use unic_langid::LanguageIdentifier;

fn toml_string(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 2);
    out.push('"');
    for ch in s.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => {
                let _ = write!(out, "\\u{{{:04x}}}", c as u32);
            }
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

fn main() {
    let args: Vec<String> = env::args().collect();
    if args.len() < 3 {
        eprintln!(
            "Usage: cargo run -p homeview-i18n --example new_language -- <code> <Language Name>"
        );
        eprintln!("Example: cargo run -p homeview-i18n --example new_language -- de Deutsch");
        process::exit(1);
    }

    let code = args[1].trim();
    let name = args[2..].join(" ");
    let name = name.trim();

    if code == "en" {
        eprintln!("English (\"en\") is built in and does not need a language file.");
        process::exit(1);
    }
    if code.parse::<LanguageIdentifier>().is_err() {
        eprintln!(
            "\"{code}\" is not a valid language code (try e.g. \"de\", \"fr\", or \"pt-BR\")."
        );
        process::exit(1);
    }
    if name.is_empty() {
        eprintln!("Please provide the language's own name (for example \"Deutsch\").");
        process::exit(1);
    }

    let workspace_root = Path::new(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .and_then(Path::parent)
        .expect("crate sits under <workspace>/crates/homeview-i18n");
    let lang_dir = workspace_root.join("lang");
    let out_path = lang_dir.join(format!("{code}.toml"));

    if out_path.exists() {
        eprintln!(
            "{} already exists; refusing to overwrite it.",
            out_path.display()
        );
        process::exit(1);
    }

    let keys = match scan_workspace(workspace_root) {
        Ok(k) => k,
        Err(err) => {
            eprintln!("Could not scan the workspace for texts: {err}");
            process::exit(1);
        }
    };

    let categories = required_plural_categories(code);

    let mut out = String::new();
    let _ = writeln!(out, "# Translation for {name} ({code}).");
    let _ = writeln!(out, "# See lang/README.md for instructions.\n");
    let _ = writeln!(out, "name = {}", toml_string(name));
    let _ = writeln!(out, "code = {}", toml_string(code));
    let _ = writeln!(out, "decimal_mark = \".\"");
    let _ = writeln!(out, "complete = false\n");

    let _ = writeln!(out, "[dates]");
    let _ = writeln!(
        out,
        "# List 7 weekday names starting on Monday, and 12 month names starting in January."
    );
    let _ = writeln!(out, "weekdays = [\"\", \"\", \"\", \"\", \"\", \"\", \"\"]");
    let _ = writeln!(
        out,
        "weekdays_short = [\"\", \"\", \"\", \"\", \"\", \"\", \"\"]"
    );
    let _ = writeln!(
        out,
        "months = [\"\", \"\", \"\", \"\", \"\", \"\", \"\", \"\", \"\", \"\", \"\", \"\"]"
    );
    let _ = writeln!(
        out,
        "months_short = [\"\", \"\", \"\", \"\", \"\", \"\", \"\", \"\", \"\", \"\", \"\", \"\"]"
    );
    let _ = writeln!(out, "# Placeholders: {{weekday}}, {{weekday_short}}, {{day}}, {{day_padded}}, {{month}}, {{month_short}}, {{year}}, {{time}}");
    let _ = writeln!(out, "weekday_day_month = \"\"");
    let _ = writeln!(out, "day_month_at_time = \"\"");
    let _ = writeln!(out, "short_date_and_time = \"\"\n");

    let _ = writeln!(out, "[text]");
    for key in &keys.texts {
        let _ = writeln!(out, "{} = \"\"", toml_string(key));
    }

    let _ = writeln!(out, "\n[plural]");
    for (singular, plural) in &keys.plurals {
        let _ = writeln!(out, "# English plural: {plural}");
        let forms: Vec<String> = categories
            .iter()
            .map(|cat| format!("{} = \"\"", cat.as_str()))
            .collect();
        let _ = writeln!(
            out,
            "{} = {{ {} }}",
            toml_string(singular),
            forms.join(", ")
        );
    }

    let _ = writeln!(out, "\n[context]");
    for (ctx, eng) in &keys.contexts {
        let joined = format!("{ctx}|{eng}");
        let _ = writeln!(out, "{} = \"\"", toml_string(&joined));
    }

    if let Err(err) = fs::create_dir_all(&lang_dir) {
        eprintln!("Could not create lang/: {err}");
        process::exit(1);
    }
    if let Err(err) = fs::write(&out_path, out) {
        eprintln!("Could not write {}: {err}", out_path.display());
        process::exit(1);
    }

    println!(
        "Created lang/{code}.toml with {} text(s), {} plural(s), and {} context phrase(s).",
        keys.texts.len(),
        keys.plurals.len(),
        keys.contexts.len()
    );
    println!("Check your progress anytime with: cargo run -p homeview-i18n --example check");
}
