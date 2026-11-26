//! Embeds every translation file in `lang/` into static lookup tables at compile time.

#[allow(dead_code)]
#[path = "src/format.rs"]
mod format;

use std::env;
use std::fmt::Write as _;
use std::fs;
use std::path::{Path, PathBuf};

use format::{MergedLanguage, PluralCategory};

const ENGLISH_WEEKDAYS: [&str; 7] = [
    "Monday",
    "Tuesday",
    "Wednesday",
    "Thursday",
    "Friday",
    "Saturday",
    "Sunday",
];
const ENGLISH_WEEKDAYS_SHORT: [&str; 7] = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];
const ENGLISH_MONTHS: [&str; 12] = [
    "January",
    "February",
    "March",
    "April",
    "May",
    "June",
    "July",
    "August",
    "September",
    "October",
    "November",
    "December",
];
const ENGLISH_MONTHS_SHORT: [&str; 12] = [
    "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
];
const ENGLISH_WEEKDAY_DAY_MONTH: &str = "{weekday} {day} {month}";
const ENGLISH_DAY_MONTH_AT_TIME: &str = "{day} {month} at {time}";
const ENGLISH_SHORT_DATE_AND_TIME: &str = "{month_short} {day}, {year} · {time}";

fn fallback_or(value: &str, default: &str) -> String {
    if value.is_empty() {
        default.to_string()
    } else {
        value.to_string()
    }
}

fn emit_array<const N: usize>(out: &mut String, values: &[String; N], defaults: &[&str; N]) {
    out.push('[');
    for (i, (val, def)) in values.iter().zip(defaults.iter()).enumerate() {
        if i > 0 {
            out.push_str(", ");
        }
        let resolved = fallback_or(val, def);
        let _ = write!(out, "{resolved:?}");
    }
    out.push(']');
}

fn generate_rust(languages: &[MergedLanguage]) -> String {
    let mut out = String::new();
    out.push_str("pub(crate) struct EmbeddedLanguage {\n");
    out.push_str("    pub code: &'static str,\n");
    out.push_str("    pub name: &'static str,\n");
    out.push_str("    pub complete: bool,\n");
    out.push_str("    pub decimal_mark: &'static str,\n");
    out.push_str("    pub weekdays: [&'static str; 7],\n");
    out.push_str("    pub weekdays_short: [&'static str; 7],\n");
    out.push_str("    pub months: [&'static str; 12],\n");
    out.push_str("    pub months_short: [&'static str; 12],\n");
    out.push_str("    pub weekday_day_month: &'static str,\n");
    out.push_str("    pub day_month_at_time: &'static str,\n");
    out.push_str("    pub short_date_and_time: &'static str,\n");
    out.push_str("    pub text: &'static [(&'static str, &'static str)],\n");
    out.push_str("    pub context: &'static [(&'static str, &'static str, &'static str)],\n");
    out.push_str("    pub plural: &'static [(&'static str, [Option<&'static str>; 6])],\n");
    out.push_str("}\n\n");

    out.push_str("pub(crate) static EMBEDDED_LANGUAGES: &[EmbeddedLanguage] = &[\n");
    for lang in languages {
        out.push_str("    EmbeddedLanguage {\n");
        let _ = writeln!(out, "        code: {:?},", lang.code);
        let _ = writeln!(out, "        name: {:?},", lang.name);
        let _ = writeln!(out, "        complete: {},", lang.complete);
        let _ = writeln!(out, "        decimal_mark: {:?},", lang.decimal_mark);

        out.push_str("        weekdays: ");
        emit_array(&mut out, &lang.dates.weekdays, &ENGLISH_WEEKDAYS);
        out.push_str(",\n");

        out.push_str("        weekdays_short: ");
        emit_array(
            &mut out,
            &lang.dates.weekdays_short,
            &ENGLISH_WEEKDAYS_SHORT,
        );
        out.push_str(",\n");

        out.push_str("        months: ");
        emit_array(&mut out, &lang.dates.months, &ENGLISH_MONTHS);
        out.push_str(",\n");

        out.push_str("        months_short: ");
        emit_array(&mut out, &lang.dates.months_short, &ENGLISH_MONTHS_SHORT);
        out.push_str(",\n");

        let _ = writeln!(
            out,
            "        weekday_day_month: {:?},",
            fallback_or(&lang.dates.weekday_day_month, ENGLISH_WEEKDAY_DAY_MONTH)
        );
        let _ = writeln!(
            out,
            "        day_month_at_time: {:?},",
            fallback_or(&lang.dates.day_month_at_time, ENGLISH_DAY_MONTH_AT_TIME)
        );
        let _ = writeln!(
            out,
            "        short_date_and_time: {:?},",
            fallback_or(&lang.dates.short_date_and_time, ENGLISH_SHORT_DATE_AND_TIME)
        );

        out.push_str("        text: &[\n");
        for (key, value) in &lang.text {
            if !value.is_empty() {
                let _ = writeln!(out, "            ({key:?}, {value:?}),");
            }
        }
        out.push_str("        ],\n");

        out.push_str("        context: &[\n");
        for (key, value) in &lang.context {
            if !value.is_empty() {
                if let Some((ctx, eng)) = key.split_once('|') {
                    let _ = writeln!(out, "            ({ctx:?}, {eng:?}, {value:?}),");
                }
            }
        }
        out.push_str("        ],\n");

        out.push_str("        plural: &[\n");
        for (key, forms) in &lang.plural {
            let any_non_empty = forms.values().any(|v| !v.is_empty());
            if !any_non_empty {
                continue;
            }
            let _ = write!(out, "            ({key:?}, [");
            for (idx, cat) in PluralCategory::ALL.iter().enumerate() {
                if idx > 0 {
                    out.push_str(", ");
                }
                match forms.get(cat) {
                    Some(v) if !v.is_empty() => {
                        let _ = write!(out, "Some({v:?})");
                    }
                    _ => out.push_str("None"),
                }
            }
            out.push_str("]),\n");
        }
        out.push_str("        ],\n");

        out.push_str("    },\n");
    }
    out.push_str("];\n");
    out
}

fn main() {
    let manifest_dir = PathBuf::from(env::var("CARGO_MANIFEST_DIR").expect("CARGO_MANIFEST_DIR"));
    let lang_dir: PathBuf = manifest_dir
        .parent()
        .and_then(Path::parent)
        .expect("crate sits under <workspace>/crates/homeview-i18n")
        .join("lang");

    println!("cargo:rerun-if-changed={}", lang_dir.display());

    let (languages, paths) = match format::load_lang_dir(&lang_dir) {
        Ok(loaded) => loaded,
        Err(err) => {
            println!("cargo:warning={err}");
            panic!("{err}");
        }
    };

    for path in paths {
        println!("cargo:rerun-if-changed={}", path.display());
    }

    let out_dir = PathBuf::from(env::var("OUT_DIR").expect("OUT_DIR"));
    let generated = generate_rust(&languages);
    fs::write(out_dir.join("generated_langs.rs"), generated)
        .expect("could not write generated_langs.rs");
}
