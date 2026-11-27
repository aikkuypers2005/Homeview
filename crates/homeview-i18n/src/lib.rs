//! Internationalization for Homeview.
//!
//! English text stays directly in the code and acts as the lookup key. Adding a new
//! language requires only dropping a `lang/<code>.toml` file in `lang/` with no code
//! changes.

pub mod format;
pub mod scanner;

use std::cell::Cell;
use std::collections::HashMap;
use std::fmt::{self, Write as _};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::OnceLock;

use chrono::{Datelike, NaiveDateTime, Timelike};
use intl_pluralrules::{PluralRuleType, PluralRules};
use unic_langid::LanguageIdentifier;

use format::PluralCategory;

mod generated {
    include!(concat!(env!("OUT_DIR"), "/generated_langs.rs"));
}

use generated::{EmbeddedLanguage, EMBEDDED_LANGUAGES};

/// Metadata describing an available language.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LanguageInfo {
    pub code: &'static str,
    pub name: &'static str,
    pub complete: bool,
}

/// Supported date and time layouts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DatePattern {
    /// E.g. `"Thursday 26 November"`.
    WeekdayDayMonth,
    /// E.g. `"26 November at 09:41"`.
    DayMonthAtTime,
    /// E.g. `"Nov 26, 2026 · 09:41"`.
    ShortDateAndTime,
}

struct CompiledDates {
    weekdays: [&'static str; 7],
    weekdays_short: [&'static str; 7],
    months: [&'static str; 12],
    months_short: [&'static str; 12],
    weekday_day_month: &'static str,
    day_month_at_time: &'static str,
    short_date_and_time: &'static str,
}

struct CompiledLanguage {
    info: LanguageInfo,
    decimal_mark: &'static str,
    dates: CompiledDates,
    plural_rules: PluralRules,
    text: HashMap<&'static str, &'static str>,
    context: HashMap<(&'static str, &'static str), &'static str>,
    plural: HashMap<&'static str, [Option<&'static str>; 6]>,
}

struct Registry {
    infos: Vec<LanguageInfo>,
    languages: Vec<CompiledLanguage>,
}

const ENGLISH_DATES: CompiledDates = CompiledDates {
    weekdays: [
        "Monday",
        "Tuesday",
        "Wednesday",
        "Thursday",
        "Friday",
        "Saturday",
        "Sunday",
    ],
    weekdays_short: ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"],
    months: [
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
    ],
    months_short: [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ],
    weekday_day_month: "{weekday} {day} {month}",
    day_month_at_time: "{day} {month} at {time}",
    short_date_and_time: "{month_short} {day}, {year} · {time}",
};

static CURRENT_INDEX: AtomicUsize = AtomicUsize::new(0);
static REGISTRY: OnceLock<Registry> = OnceLock::new();

thread_local! {
    static THREAD_OVERRIDE: Cell<Option<usize>> = const { Cell::new(None) };
}

#[cfg(test)]
static TEST_OVERRIDE: std::sync::RwLock<Option<&'static CompiledLanguage>> =
    std::sync::RwLock::new(None);

fn create_plural_rules(code: &str) -> PluralRules {
    let langid: LanguageIdentifier = code
        .parse()
        .expect("language codes were validated at build time");
    PluralRules::create(langid, PluralRuleType::CARDINAL)
        .expect("plural rules were validated at build time")
}

fn compile_embedded(src: &EmbeddedLanguage) -> CompiledLanguage {
    let mut text = HashMap::with_capacity(src.text.len());
    for &(eng, tr) in src.text {
        text.insert(eng, tr);
    }

    let mut context = HashMap::with_capacity(src.context.len());
    for &(ctx, eng, tr) in src.context {
        context.insert((ctx, eng), tr);
    }

    let mut plural = HashMap::with_capacity(src.plural.len());
    for &(eng, forms) in src.plural {
        plural.insert(eng, forms);
    }

    CompiledLanguage {
        info: LanguageInfo {
            code: src.code,
            name: src.name,
            complete: src.complete,
        },
        decimal_mark: src.decimal_mark,
        dates: CompiledDates {
            weekdays: src.weekdays,
            weekdays_short: src.weekdays_short,
            months: src.months,
            months_short: src.months_short,
            weekday_day_month: src.weekday_day_month,
            day_month_at_time: src.day_month_at_time,
            short_date_and_time: src.short_date_and_time,
        },
        plural_rules: create_plural_rules(src.code),
        text,
        context,
        plural,
    }
}

fn registry() -> &'static Registry {
    REGISTRY.get_or_init(|| {
        let english_info = LanguageInfo {
            code: "en",
            name: "English",
            complete: true,
        };
        let english = CompiledLanguage {
            info: english_info,
            decimal_mark: ".",
            dates: ENGLISH_DATES,
            plural_rules: create_plural_rules("en"),
            text: HashMap::new(),
            context: HashMap::new(),
            plural: HashMap::new(),
        };

        let mut infos = Vec::with_capacity(1 + EMBEDDED_LANGUAGES.len());
        let mut languages = Vec::with_capacity(1 + EMBEDDED_LANGUAGES.len());
        infos.push(english_info);
        languages.push(english);

        for embedded in EMBEDDED_LANGUAGES {
            let compiled = compile_embedded(embedded);
            infos.push(compiled.info);
            languages.push(compiled);
        }

        Registry { infos, languages }
    })
}

fn active_index() -> usize {
    THREAD_OVERRIDE
        .with(|cell| cell.get())
        .unwrap_or_else(|| CURRENT_INDEX.load(Ordering::Acquire))
}

fn with_active_language<R>(f: impl FnOnce(Option<&'static CompiledLanguage>) -> R) -> R {
    #[cfg(test)]
    if let Some(override_lang) = *TEST_OVERRIDE.read().unwrap_or_else(|e| e.into_inner()) {
        return f(Some(override_lang));
    }

    let idx = active_index();
    if idx == 0 {
        f(None)
    } else {
        f(Some(&registry().languages[idx]))
    }
}

/// Returns all available languages, starting with English followed by every file in `lang/`.
pub fn languages() -> &'static [LanguageInfo] {
    &registry().infos
}

/// Switches the active language to `code`. Returns `false` and changes nothing if `code` is unknown.
pub fn set_language(code: &str) -> bool {
    let reg = registry();
    let Some(idx) = reg.infos.iter().position(|info| info.code == code) else {
        return false;
    };
    CURRENT_INDEX.store(idx, Ordering::Release);
    true
}

/// Runs `f` with `code` active on the calling thread only, without changing the global language.
/// Restores the previous thread-local override when `f` returns or panics.
pub fn with_language<R>(code: &str, f: impl FnOnce() -> R) -> R {
    let reg = registry();
    let idx = reg
        .infos
        .iter()
        .position(|info| info.code == code)
        .unwrap_or_else(|| panic!("unknown language code \"{code}\""));

    struct ResetThreadOverride(Option<usize>);
    impl Drop for ResetThreadOverride {
        fn drop(&mut self) {
            THREAD_OVERRIDE.with(|cell| cell.set(self.0));
        }
    }

    let previous = THREAD_OVERRIDE.with(|cell| cell.replace(Some(idx)));
    let _reset = ResetThreadOverride(previous);
    f()
}

/// Returns metadata for the active language.
pub fn current() -> &'static LanguageInfo {
    #[cfg(test)]
    if let Some(override_lang) = *TEST_OVERRIDE.read().unwrap_or_else(|e| e.into_inner()) {
        return &override_lang.info;
    }

    &registry().infos[active_index()]
}

/// Looks up `english` in the active language, falling back to `english` when missing.
pub fn tr(english: &'static str) -> &'static str {
    with_active_language(|lang| match lang {
        None => english,
        Some(lang) => lang.text.get(english).copied().unwrap_or(english),
    })
}

/// Looks up `(context, english)` in the active language, falling back to `english` when missing.
pub fn tr_as(context: &'static str, english: &'static str) -> &'static str {
    with_active_language(|lang| match lang {
        None => english,
        Some(lang) => lang
            .context
            .get(&(context, english))
            .copied()
            .unwrap_or(english),
    })
}

/// Numbers accepted as counts by `trn!`.
pub trait PluralCount: fmt::Display {
    fn plural_category(&self, rules: &PluralRules) -> PluralCategory;
    fn is_english_one(&self) -> bool;
}

macro_rules! impl_plural_count {
    ($($t:ty),* $(,)?) => {
        $(
            impl PluralCount for $t {
                fn plural_category(&self, rules: &PluralRules) -> PluralCategory {
                    rules
                        .select(*self)
                        .map(PluralCategory::from_intl)
                        .unwrap_or(PluralCategory::Other)
                }

                fn is_english_one(&self) -> bool {
                    registry().languages[0]
                        .plural_rules
                        .select(*self)
                        .is_ok_and(|c| c == intl_pluralrules::PluralCategory::ONE)
                }
            }
        )*
    };
}

impl_plural_count!(u8, u16, u32, u64, usize, i8, i16, i32, i64, isize, f32, f64);

macro_rules! impl_plural_count_128 {
    ($($t:ty),* $(,)?) => {
        $(
            impl PluralCount for $t {
                fn plural_category(&self, rules: &PluralRules) -> PluralCategory {
                    let s = self.to_string();
                    rules
                        .select(s.as_str())
                        .map(PluralCategory::from_intl)
                        .unwrap_or(PluralCategory::Other)
                }

                fn is_english_one(&self) -> bool {
                    let s = self.to_string();
                    registry().languages[0]
                        .plural_rules
                        .select(s.as_str())
                        .is_ok_and(|c| c == intl_pluralrules::PluralCategory::ONE)
                }
            }
        )*
    };
}

impl_plural_count_128!(u128, i128);

#[doc(hidden)]
pub fn select_plural<C: PluralCount>(
    count: &C,
    singular: &'static str,
    plural: &'static str,
) -> &'static str {
    with_active_language(|lang| {
        let english_fallback = || {
            if count.is_english_one() {
                singular
            } else {
                plural
            }
        };

        let Some(lang) = lang else {
            return english_fallback();
        };

        let Some(forms) = lang.plural.get(singular) else {
            return english_fallback();
        };

        let cat = count.plural_category(&lang.plural_rules);
        forms[cat as usize].unwrap_or_else(english_fallback)
    })
}

#[doc(hidden)]
pub fn format_named(template: &str, args: &[(&str, &dyn fmt::Display)]) -> String {
    if !template.contains('{') && !template.contains('}') {
        return template.to_string();
    }

    let mut out = String::with_capacity(template.len() + 16);
    let mut chars = template.char_indices().peekable();

    while let Some((idx, ch)) = chars.next() {
        match ch {
            '{' => {
                if let Some(&(_, '{')) = chars.peek() {
                    chars.next();
                    out.push('{');
                    continue;
                }
                let start = idx + 1;
                let mut end = None;
                for (inner_idx, inner) in chars.by_ref() {
                    if inner == '}' {
                        end = Some(inner_idx);
                        break;
                    }
                }
                if let Some(end_idx) = end {
                    let key = &template[start..end_idx];
                    if let Some((_, val)) = args.iter().find(|(k, _)| *k == key) {
                        let _ = write!(out, "{val}");
                    } else {
                        out.push('{');
                        out.push_str(key);
                        out.push('}');
                    }
                } else {
                    out.push_str(&template[idx..]);
                    break;
                }
            }
            '}' => {
                if let Some(&(_, '}')) = chars.peek() {
                    chars.next();
                    out.push('}');
                } else {
                    out.push('}');
                }
            }
            other => out.push(other),
        }
    }

    out
}

/// Formats a translated template string with named `{placeholder}` arguments.
#[macro_export]
macro_rules! trf {
    ($template:expr $(, $name:ident = $val:expr)* $(,)?) => {{
        $crate::format_named(
            $crate::tr($template),
            &[$((::std::stringify!($name), &$val),)*],
        )
    }};
}

/// Formats a pluralized message for `count`, exposing `{n}` and any extra `name = value` arguments.
#[macro_export]
macro_rules! trn {
    ($count:expr, $singular:expr, $plural:expr $(, $name:ident = $val:expr)* $(,)?) => {{
        let count = $count;
        let template = $crate::select_plural(&count, $singular, $plural);
        $crate::format_named(
            template,
            &[
                ("n", &count),
                $((::std::stringify!($name), &$val),)*
            ],
        )
    }};
}

/// Formats `value` with `places` decimal digits using the active language's decimal mark.
pub fn decimal(value: f64, places: usize) -> String {
    let formatted = format!("{value:.places$}");
    let mark = with_active_language(|lang| match lang {
        None => ".",
        Some(lang) => lang.decimal_mark,
    });
    if mark == "." {
        formatted
    } else {
        formatted.replace('.', mark)
    }
}

/// Returns the active language's short name for `weekday`, falling back to English.
pub fn short_weekday(weekday: chrono::Weekday) -> &'static str {
    with_active_language(|lang| {
        let dates = match lang {
            None => &ENGLISH_DATES,
            Some(lang) => &lang.dates,
        };
        dates.weekdays_short[weekday.num_days_from_monday() as usize]
    })
}

/// Formats `when` using the active language's day names, month names, and layout pattern.
pub fn date(pattern: DatePattern, when: NaiveDateTime) -> String {
    with_active_language(|lang| {
        let dates = match lang {
            None => &ENGLISH_DATES,
            Some(lang) => &lang.dates,
        };

        let weekday_idx = when.weekday().num_days_from_monday() as usize;
        let month_idx = when.month0() as usize;

        let weekday = dates.weekdays[weekday_idx];
        let weekday_short = dates.weekdays_short[weekday_idx];
        let month = dates.months[month_idx];
        let month_short = dates.months_short[month_idx];
        let day = format!("{}", when.day());
        let day_padded = format!("{:02}", when.day());
        let year = format!("{}", when.year());
        let time = format!("{:02}:{:02}", when.hour(), when.minute());

        let template = match pattern {
            DatePattern::WeekdayDayMonth => dates.weekday_day_month,
            DatePattern::DayMonthAtTime => dates.day_month_at_time,
            DatePattern::ShortDateAndTime => dates.short_date_and_time,
        };

        format_named(
            template,
            &[
                ("weekday", &weekday),
                ("weekday_short", &weekday_short),
                ("day", &day),
                ("day_padded", &day_padded),
                ("month", &month),
                ("month_short", &month_short),
                ("year", &year),
                ("time", &time),
            ],
        )
    })
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::{Mutex, MutexGuard};

    use super::*;
    use crate::format::{load_lang_dir, parse_single_toml};
    use crate::scanner::{check_workspace, scan_source, CollectedKeys};

    static TEST_LANG_MUTEX: Mutex<()> = Mutex::new(());

    /// Serializes tests that read or switch the global language and restores English on drop.
    struct LanguageGuard {
        _lock: MutexGuard<'static, ()>,
    }

    impl LanguageGuard {
        fn set(code: &str) -> Self {
            let lock = TEST_LANG_MUTEX.lock().unwrap_or_else(|e| e.into_inner());
            *TEST_OVERRIDE.write().unwrap_or_else(|e| e.into_inner()) = None;
            assert!(set_language(code), "unknown test language {code}");
            Self { _lock: lock }
        }

        fn from_toml(file: &str, code: &str, toml_src: &str) -> Self {
            let lock = TEST_LANG_MUTEX.lock().unwrap_or_else(|e| e.into_inner());
            let merged = parse_single_toml(file, toml_src, code).expect("valid test toml");
            let compiled = leak_merged_language(merged);
            *TEST_OVERRIDE.write().unwrap_or_else(|e| e.into_inner()) = Some(compiled);
            Self { _lock: lock }
        }
    }

    impl Drop for LanguageGuard {
        fn drop(&mut self) {
            *TEST_OVERRIDE.write().unwrap_or_else(|e| e.into_inner()) = None;
            set_language("en");
        }
    }

    fn leak_str(s: String) -> &'static str {
        Box::leak(s.into_boxed_str())
    }

    fn leak_or(s: String, default: &'static str) -> &'static str {
        if s.is_empty() {
            default
        } else {
            leak_str(s)
        }
    }

    fn leak_merged_language(merged: format::MergedLanguage) -> &'static CompiledLanguage {
        let mut text = HashMap::new();
        for (k, v) in merged.text {
            if !v.is_empty() {
                text.insert(leak_str(k), leak_str(v));
            }
        }

        let mut context = HashMap::new();
        for (k, v) in merged.context {
            if !v.is_empty() {
                if let Some((ctx, eng)) = k.split_once('|') {
                    context.insert(
                        (leak_str(ctx.to_string()), leak_str(eng.to_string())),
                        leak_str(v),
                    );
                }
            }
        }

        let mut plural = HashMap::new();
        for (k, forms) in merged.plural {
            let mut arr: [Option<&'static str>; 6] = [None; 6];
            for cat in PluralCategory::ALL {
                if let Some(val) = forms.get(&cat) {
                    if !val.is_empty() {
                        arr[cat as usize] = Some(leak_str(val.clone()));
                    }
                }
            }
            if arr.iter().any(Option::is_some) {
                plural.insert(leak_str(k), arr);
            }
        }

        let weekdays = std::array::from_fn(|i| {
            leak_or(merged.dates.weekdays[i].clone(), ENGLISH_DATES.weekdays[i])
        });
        let weekdays_short = std::array::from_fn(|i| {
            leak_or(
                merged.dates.weekdays_short[i].clone(),
                ENGLISH_DATES.weekdays_short[i],
            )
        });
        let months = std::array::from_fn(|i| {
            leak_or(merged.dates.months[i].clone(), ENGLISH_DATES.months[i])
        });
        let months_short = std::array::from_fn(|i| {
            leak_or(
                merged.dates.months_short[i].clone(),
                ENGLISH_DATES.months_short[i],
            )
        });

        let compiled = CompiledLanguage {
            info: LanguageInfo {
                code: leak_str(merged.code),
                name: leak_str(merged.name),
                complete: merged.complete,
            },
            decimal_mark: leak_str(merged.decimal_mark),
            dates: CompiledDates {
                weekdays,
                weekdays_short,
                months,
                months_short,
                weekday_day_month: leak_or(
                    merged.dates.weekday_day_month,
                    ENGLISH_DATES.weekday_day_month,
                ),
                day_month_at_time: leak_or(
                    merged.dates.day_month_at_time,
                    ENGLISH_DATES.day_month_at_time,
                ),
                short_date_and_time: leak_or(
                    merged.dates.short_date_and_time,
                    ENGLISH_DATES.short_date_and_time,
                ),
            },
            plural_rules: create_plural_rules(
                // Safe because leak_str already gave it 'static lifetime via info.code,
                // wait: info.code was moved into info above; pass from &info.code after constructing info.
                "en",
            ),
            text,
            context,
            plural,
        };
        let mut compiled = compiled;
        compiled.plural_rules = create_plural_rules(compiled.info.code);
        Box::leak(Box::new(compiled))
    }

    #[test]
    fn english_is_first_in_languages_followed_by_dutch() {
        let langs = languages();
        assert_eq!(langs[0].code, "en");
        assert_eq!(langs[0].name, "English");
        assert!(langs[0].complete);
        assert!(langs
            .iter()
            .any(|l| l.code == "nl" && l.name == "Nederlands"));
    }

    #[test]
    fn unknown_language_code_returns_false_and_leaves_current_unchanged() {
        let _guard = LanguageGuard::set("nl");
        assert_eq!(current().code, "nl");
        assert!(!set_language("xx-unknown"));
        assert_eq!(current().code, "nl");
    }

    #[test]
    fn lookup_and_context_fallback_when_translation_is_missing_or_empty() {
        let toml = r#"
name = "Nederlands"
code = "nl"
decimal_mark = ","

[text]
"Settings" = "Instellingen"
"Untranslated" = ""

[context]
"wifi|Open" = "Open netwerk"
"action|Open" = "Openen"
"#;
        let _guard = LanguageGuard::from_toml("lang/nl.toml", "nl", toml);
        assert_eq!(tr("Settings"), "Instellingen");
        assert_eq!(tr("Untranslated"), "Untranslated");
        assert_eq!(tr("Not in file"), "Not in file");
        assert_eq!(tr_as("wifi", "Open"), "Open netwerk");
        assert_eq!(tr_as("action", "Open"), "Openen");
        assert_eq!(tr_as("other", "Open"), "Open");
    }

    #[test]
    fn placeholders_keep_values_and_support_reordering_and_escaped_braces() {
        let toml = r#"
name = "Nederlands"
code = "nl"
decimal_mark = ","

[text]
"{done} of {all} set up" = "Van de {all} zijn er {done} klaar"
"Literal {{braces}} for {name}" = "Letterlijke {{haken}} voor {name}"
"#;
        let _guard = LanguageGuard::from_toml("lang/nl.toml", "nl", toml);
        assert_eq!(
            trf!("{done} of {all} set up", done = 3, all = 5),
            "Van de 5 zijn er 3 klaar"
        );
        // Ensure a replacement value containing `{all}` is not re-substituted.
        assert_eq!(
            trf!("{done} of {all} set up", done = "{all}", all = 5),
            "Van de 5 zijn er {all} klaar"
        );
        assert_eq!(
            trf!("Literal {{braces}} for {name}", name = "Aik"),
            "Letterlijke {haken} voor Aik"
        );
    }

    #[test]
    fn plurals_work_for_english_dutch_and_a_three_form_language() {
        {
            let _guard = LanguageGuard::set("en");
            assert_eq!(trn!(0, "{n} light on", "{n} lights on"), "0 lights on");
            assert_eq!(trn!(1, "{n} light on", "{n} lights on"), "1 light on");
            assert_eq!(trn!(2, "{n} light on", "{n} lights on"), "2 lights on");
        }

        {
            let nl_toml = r#"
name = "Nederlands"
code = "nl"
decimal_mark = ","

[plural]
"{n} light on in {room}" = { one = "{n} lamp aan in {room}", other = "{n} lampen aan in {room}" }
"#;
            let _guard = LanguageGuard::from_toml("lang/nl.toml", "nl", nl_toml);
            assert_eq!(
                trn!(
                    0,
                    "{n} light on in {room}",
                    "{n} lights on in {room}",
                    room = "Keuken"
                ),
                "0 lampen aan in Keuken"
            );
            assert_eq!(
                trn!(
                    1,
                    "{n} light on in {room}",
                    "{n} lights on in {room}",
                    room = "Keuken"
                ),
                "1 lamp aan in Keuken"
            );
            assert_eq!(
                trn!(
                    5,
                    "{n} light on in {room}",
                    "{n} lights on in {room}",
                    room = "Keuken"
                ),
                "5 lampen aan in Keuken"
            );
        }

        // Romanian (`ro`) has three cardinal integer plural forms in CLDR:
        // one (1), few (0, 2..19, 101..119, ...), other (20..100, ...).
        {
            let ro_toml = r#"
name = "Română"
code = "ro"
decimal_mark = ","

[plural]
"{n} light on" = { one = "{n} lumină aprinsă", few = "{n} lumini aprinse", other = "{n} de lumini aprinse" }
"#;
            let _guard = LanguageGuard::from_toml("lang/ro.toml", "ro", ro_toml);
            assert_eq!(trn!(1, "{n} light on", "{n} lights on"), "1 lumină aprinsă");
            assert_eq!(trn!(0, "{n} light on", "{n} lights on"), "0 lumini aprinse");
            assert_eq!(trn!(4, "{n} light on", "{n} lights on"), "4 lumini aprinse");
            assert_eq!(
                trn!(25, "{n} light on", "{n} lights on"),
                "25 de lumini aprinse"
            );
        }
    }

    #[test]
    fn decimal_uses_the_active_language_decimal_mark() {
        {
            let _guard = LanguageGuard::set("en");
            assert_eq!(decimal(20.4, 1), "20.4");
            assert_eq!(decimal(20.0, 0), "20");
        }
        {
            let _guard = LanguageGuard::set("nl");
            assert_eq!(decimal(20.4, 1), "20,4");
            assert_eq!(decimal(20.0, 0), "20");
        }
    }

    #[test]
    fn three_date_patterns_format_properly_in_english_and_dutch() {
        let when = chrono::NaiveDate::from_ymd_opt(2026, 11, 26)
            .unwrap()
            .and_hms_opt(9, 41, 0)
            .unwrap();

        {
            let _guard = LanguageGuard::set("en");
            assert_eq!(
                date(DatePattern::WeekdayDayMonth, when),
                "Thursday 26 November"
            );
            assert_eq!(
                date(DatePattern::DayMonthAtTime, when),
                "26 November at 09:41"
            );
            assert_eq!(
                date(DatePattern::ShortDateAndTime, when),
                "Nov 26, 2026 · 09:41"
            );
        }

        {
            let _guard = LanguageGuard::set("nl");
            assert_eq!(
                date(DatePattern::WeekdayDayMonth, when),
                "donderdag 26 november"
            );
            assert_eq!(
                date(DatePattern::DayMonthAtTime, when),
                "26 november om 09:41"
            );
            assert_eq!(
                date(DatePattern::ShortDateAndTime, when),
                "26 nov 2026 · 09:41"
            );
        }
    }

    #[test]
    fn short_weekday_returns_translated_day_name_or_english_fallback() {
        {
            let _guard = LanguageGuard::set("en");
            assert_eq!(short_weekday(chrono::Weekday::Mon), "Mon");
            assert_eq!(short_weekday(chrono::Weekday::Thu), "Thu");
            assert_eq!(short_weekday(chrono::Weekday::Sun), "Sun");
        }
        {
            let _guard = LanguageGuard::set("nl");
            assert_eq!(short_weekday(chrono::Weekday::Mon), "ma");
            assert_eq!(short_weekday(chrono::Weekday::Thu), "do");
            assert_eq!(short_weekday(chrono::Weekday::Sun), "zo");
        }
        {
            let partial = r#"
name = "Deutsch"
code = "de"
"#;
            let _guard = LanguageGuard::from_toml("lang/de.toml", "de", partial);
            assert_eq!(short_weekday(chrono::Weekday::Thu), "Thu");
        }
    }

    #[test]
    fn broken_translation_files_are_refused_with_a_helpful_sentence() {
        let bad_toml = "name = \"Broken\ncode = \"de\"";
        let err = parse_single_toml("lang/de.toml", bad_toml, "de").unwrap_err();
        assert!(err.contains("lang/de.toml"), "error was: {err}");
        assert!(err.contains("TOML"), "error was: {err}");

        let wrong_placeholder = r#"
name = "Deutsch"
code = "de"

[text]
"{done} of {all} set up" = "{done} fertig"
"#;
        let err = parse_single_toml("lang/de.toml", wrong_placeholder, "de").unwrap_err();
        assert!(err.contains("lang/de.toml"), "error was: {err}");
        assert!(err.contains("{done} of {all} set up"), "error was: {err}");
        assert!(err.contains("{all}"), "error was: {err}");

        let bad_plural_cat = r#"
name = "Deutsch"
code = "de"

[plural]
"{n} light" = { onw = "{n} Licht", other = "{n} Lichter" }
"#;
        let err = parse_single_toml("lang/de.toml", bad_plural_cat, "de").unwrap_err();
        assert!(err.contains("lang/de.toml"), "error was: {err}");
        assert!(err.contains("{n} light"), "error was: {err}");
        assert!(err.contains("onw"), "error was: {err}");
    }

    #[test]
    fn merging_part_files_catches_conflicting_translations_naming_both_files() {
        let dir =
            std::env::temp_dir().join(format!("homeview-i18n-merge-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        std::fs::write(
            dir.join("de.toml"),
            "name = \"Deutsch\"\ncode = \"de\"\n\n[text]\n\"Settings\" = \"Einstellungen\"\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("de.extra.toml"),
            "[text]\n\"Settings\" = \"Optionen\"\n",
        )
        .unwrap();

        let err = load_lang_dir(&dir).unwrap_err();
        let _ = std::fs::remove_dir_all(&dir);

        assert!(err.contains("lang/de.toml"), "error was: {err}");
        assert!(err.contains("lang/de.extra.toml"), "error was: {err}");
        assert!(err.contains("Settings"), "error was: {err}");
    }

    #[test]
    fn merging_part_files_combines_disjoint_sections_cleanly() {
        let dir = std::env::temp_dir().join(format!(
            "homeview-i18n-merge-ok-test-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        std::fs::write(
            dir.join("de.toml"),
            "name = \"Deutsch\"\ncode = \"de\"\ndecimal_mark = \",\"\n\n[text]\n\"Settings\" = \"Einstellungen\"\n",
        )
        .unwrap();
        std::fs::write(
            dir.join("de.weather.toml"),
            "[text]\n\"Weather\" = \"Wetter\"\n\n[plural]\n\"{n} day\" = { one = \"{n} Tag\", other = \"{n} Tage\" }\n",
        )
        .unwrap();

        let (langs, _) = load_lang_dir(&dir).expect("part files should merge cleanly");
        let _ = std::fs::remove_dir_all(&dir);

        assert_eq!(langs.len(), 1);
        assert_eq!(
            langs[0].text.get("Settings").map(String::as_str),
            Some("Einstellungen")
        );
        assert_eq!(
            langs[0].text.get("Weather").map(String::as_str),
            Some("Wetter")
        );
        assert_eq!(
            langs[0]
                .plural
                .get("{n} day")
                .and_then(|m| m.get(&PluralCategory::One))
                .map(String::as_str),
            Some("{n} Tag")
        );
    }

    #[test]
    fn completeness_check_lists_missing_and_unused_and_flags_complete_languages() {
        let dir =
            std::env::temp_dir().join(format!("homeview-i18n-check-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("crates/demo/src")).unwrap();
        std::fs::create_dir_all(dir.join("lang")).unwrap();

        std::fs::write(
            dir.join("crates/demo/src/lib.rs"),
            r#"
                fn ui() {
                    let _ = tr("Settings");
                    let _ = tr("Missing text");
                    let _ = tr_as("wifi", "Open");
                    let _ = trn!(2, "{n} light", "{n} lights");
                }
            "#,
        )
        .unwrap();

        std::fs::write(
            dir.join("lang/nl.toml"),
            r#"
name = "Nederlands"
code = "nl"
decimal_mark = ","
complete = true

[dates]
weekdays = ["ma", "di", "wo", "do", "vr", "za", "zo"]
weekdays_short = ["ma", "di", "wo", "do", "vr", "za", "zo"]
months = ["jan", "feb", "mrt", "apr", "mei", "jun", "jul", "aug", "sep", "okt", "nov", "dec"]
months_short = ["jan", "feb", "mrt", "apr", "mei", "jun", "jul", "aug", "sep", "okt", "nov", "dec"]
weekday_day_month = "{weekday} {day} {month}"
day_month_at_time = "{day} {month} om {time}"
short_date_and_time = "{day} {month_short} {year} · {time}"

[text]
"Settings" = "Instellingen"
"Old Phrase" = "Oude zin"

[plural]
"{n} light" = { one = "{n} lamp", other = "{n} lampen" }
"#,
        )
        .unwrap();

        let report = check_workspace(&dir).expect("check_workspace succeeds");
        let _ = std::fs::remove_dir_all(&dir);

        assert_eq!(report.reports.len(), 1);
        let nl = &report.reports[0];
        assert!(nl.complete);
        assert!(nl.missing.iter().any(|m| m.contains("Missing text")));
        assert!(nl.missing.iter().any(|m| m.contains("wifi|Open")));
        assert!(nl.unused.iter().any(|u| u.contains("Old Phrase")));
    }

    #[test]
    fn switching_between_dutch_and_english_updates_current_language() {
        let _guard = LanguageGuard::set("nl");
        assert_eq!(current().code, "nl");
        assert!(set_language("en"));
        assert_eq!(current().code, "en");
    }

    #[test]
    fn with_language_applies_only_to_calling_thread_and_restores_on_panic() {
        let _guard = LanguageGuard::set("en");

        let (seen_other_thread, seen_decimal) = with_language("nl", || {
            assert_eq!(current().code, "nl");
            assert_eq!(decimal(20.4, 1), "20,4");
            assert_eq!(short_weekday(chrono::Weekday::Thu), "do");

            // Nested override restores back to "nl" when it exits.
            with_language("en", || {
                assert_eq!(current().code, "en");
                assert_eq!(decimal(20.4, 1), "20.4");
            });
            assert_eq!(current().code, "nl");

            // Another thread must still see the global English setting.
            let handle = std::thread::spawn(|| (current().code, decimal(20.4, 1)));
            handle.join().unwrap()
        });

        assert_eq!(seen_other_thread, "en");
        assert_eq!(seen_decimal, "20.4");
        assert_eq!(current().code, "en");
        assert_eq!(decimal(20.4, 1), "20.4");

        // A panic inside `with_language` still restores the calling thread.
        let result = std::panic::catch_unwind(|| {
            with_language("nl", || {
                assert_eq!(current().code, "nl");
                panic!("simulated failure");
            });
        });
        assert!(result.is_err());
        assert_eq!(current().code, "en");
        assert_eq!(decimal(20.4, 1), "20.4");
    }

    #[test]
    fn source_scanner_handles_tricky_rust_string_literals_and_ignores_comments() {
        let sample = r#"
            // tr("in line comment")
            /* /* nested */ tr("in block comment") */
            fn helper() {
                let s1 = tr("Quote \"here\" and backslash \\");
                let s2 = tr("Unicode \u{2026} ellipsis");
                let s3 = tr("Line \
                    continuation");
                let s4 = homeview_i18n::tr_as("wifi", "Open");
                let s5 = trf!("Count: {n}", n = 3);
                let s6 = trn!(items.iter().filter(|x| *x > 0).count(), "{n} item", "{n} items");
                let fake = "tr(\"inside string\")";
                let ch = '"';
                let life: &'static str = "hi";
            }
            #[cfg(test)]
            mod tests {
                fn ignored() {
                    let _ = tr("only in cfg test");
                }
            }
        "#;

        let mut keys = CollectedKeys::default();
        scan_source(sample, &mut keys);

        assert!(keys.texts.contains("Quote \"here\" and backslash \\"));
        assert!(keys.texts.contains("Unicode \u{2026} ellipsis"));
        assert!(keys.texts.contains("Line continuation"));
        assert!(keys.texts.contains("Count: {n}"));
        assert!(!keys.texts.contains("in line comment"));
        assert!(!keys.texts.contains("in block comment"));
        assert!(!keys.texts.contains("inside string"));
        assert!(!keys.texts.contains("only in cfg test"));
        assert_eq!(keys.contexts.len(), 1);
        assert!(keys
            .contexts
            .contains(&("wifi".to_string(), "Open".to_string())));
        assert_eq!(
            keys.plurals.get("{n} item").map(String::as_str),
            Some("{n} items")
        );
        assert!(
            keys.non_literals.is_empty(),
            "unexpected non-literals: {:?}",
            keys.non_literals
        );
    }

    #[test]
    fn source_scanner_reports_non_literal_translation_calls_with_file_and_line() {
        let sample = "\
fn bad(label: &str, count: usize) {
    let _ = tr(label);
    let _ = tr_as(\"wifi\", MY_CONST);
    let _ = trf!(format!(\"Hi {}\", label), name = label);
    let _ = trn!(count, SINGULAR, \"{n} items\");
}
";
        let mut keys = CollectedKeys::default();
        scan_source(sample, &mut keys);

        assert_eq!(keys.non_literals.len(), 4, "got: {:?}", keys.non_literals);
        assert_eq!(keys.non_literals[0].line, 2);
        assert_eq!(keys.non_literals[0].call, "tr");
        assert_eq!(keys.non_literals[1].line, 3);
        assert_eq!(keys.non_literals[1].call, "tr_as");
        assert_eq!(keys.non_literals[2].line, 4);
        assert_eq!(keys.non_literals[2].call, "trf!");
        assert_eq!(keys.non_literals[3].line, 5);
        assert_eq!(keys.non_literals[3].call, "trn!");
    }

    #[test]
    fn workspace_translations_report_missing_and_unused_and_fail_only_when_complete() {
        let workspace_root = Path::new(env!("CARGO_MANIFEST_DIR"))
            .parent()
            .unwrap()
            .parent()
            .unwrap();
        let report = check_workspace(workspace_root).expect("workspace check succeeds");

        assert!(
            report.keys.non_literals.is_empty(),
            "Found non-literal translation calls that the scanner cannot extract: {:#?}",
            report.keys.non_literals
        );

        for lang in &report.reports {
            println!(
                "Language {} ({}): complete={}",
                lang.code, lang.name, lang.complete
            );
            if !lang.missing.is_empty() {
                println!("  Missing ({}):", lang.missing.len());
                for item in &lang.missing {
                    println!("    - {item}");
                }
            }
            if !lang.unused.is_empty() {
                println!("  Unused ({}):", lang.unused.len());
                for item in &lang.unused {
                    println!("    - {item}");
                }
            }

            if lang.complete {
                assert!(
                    lang.missing.is_empty(),
                    "Language {} ({}) is marked complete = true but is missing translations: {:?}",
                    lang.code,
                    lang.name,
                    lang.missing
                );
            }
        }
    }
}
