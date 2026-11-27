//! Reading, validating, and merging `lang/*.toml` translation files.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;
use unic_langid::LanguageIdentifier;

/// The six standard Unicode CLDR plural categories.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum PluralCategory {
    Zero = 0,
    One = 1,
    Two = 2,
    Few = 3,
    Many = 4,
    Other = 5,
}

impl PluralCategory {
    pub const ALL: [Self; 6] = [
        Self::Zero,
        Self::One,
        Self::Two,
        Self::Few,
        Self::Many,
        Self::Other,
    ];

    pub fn from_name(name: &str) -> Option<Self> {
        match name {
            "zero" => Some(Self::Zero),
            "one" => Some(Self::One),
            "two" => Some(Self::Two),
            "few" => Some(Self::Few),
            "many" => Some(Self::Many),
            "other" => Some(Self::Other),
            _ => None,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Zero => "zero",
            Self::One => "one",
            Self::Two => "two",
            Self::Few => "few",
            Self::Many => "many",
            Self::Other => "other",
        }
    }

    pub fn from_intl(cat: intl_pluralrules::PluralCategory) -> Self {
        match cat {
            intl_pluralrules::PluralCategory::ZERO => Self::Zero,
            intl_pluralrules::PluralCategory::ONE => Self::One,
            intl_pluralrules::PluralCategory::TWO => Self::Two,
            intl_pluralrules::PluralCategory::FEW => Self::Few,
            intl_pluralrules::PluralCategory::MANY => Self::Many,
            intl_pluralrules::PluralCategory::OTHER => Self::Other,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RawDates {
    pub weekdays: Option<Vec<String>>,
    pub weekdays_short: Option<Vec<String>>,
    pub months: Option<Vec<String>>,
    pub months_short: Option<Vec<String>>,
    pub weekday_day_month: Option<String>,
    pub day_month_at_time: Option<String>,
    pub short_date_and_time: Option<String>,
}

#[derive(Debug, Clone, Default, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RawLanguageFile {
    pub name: Option<String>,
    pub code: Option<String>,
    pub decimal_mark: Option<String>,
    pub complete: Option<bool>,
    pub dates: Option<RawDates>,
    #[serde(default)]
    pub text: BTreeMap<String, String>,
    #[serde(default)]
    pub plural: BTreeMap<String, BTreeMap<String, String>>,
    #[serde(default)]
    pub context: BTreeMap<String, String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MergedDates {
    pub weekdays: [String; 7],
    pub weekdays_short: [String; 7],
    pub months: [String; 12],
    pub months_short: [String; 12],
    pub weekday_day_month: String,
    pub day_month_at_time: String,
    pub short_date_and_time: String,
}

impl Default for MergedDates {
    fn default() -> Self {
        Self {
            weekdays: Default::default(),
            weekdays_short: Default::default(),
            months: Default::default(),
            months_short: Default::default(),
            weekday_day_month: String::new(),
            day_month_at_time: String::new(),
            short_date_and_time: String::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct MergedLanguage {
    pub code: String,
    pub name: String,
    pub decimal_mark: String,
    pub complete: bool,
    pub dates: MergedDates,
    pub text: BTreeMap<String, String>,
    pub plural: BTreeMap<String, BTreeMap<PluralCategory, String>>,
    pub context: BTreeMap<String, String>,
}

const VALID_DATE_PLACEHOLDERS: &[&str] = &[
    "weekday",
    "weekday_short",
    "day",
    "day_padded",
    "month",
    "month_short",
    "year",
    "time",
];

/// Extracts `{name}` placeholders from a template string, allowing `{{` and `}}` as literal braces.
pub fn extract_placeholders(template: &str) -> Result<BTreeSet<String>, String> {
    let mut names = BTreeSet::new();
    let mut chars = template.char_indices().peekable();

    while let Some((_, ch)) = chars.next() {
        match ch {
            '{' => {
                if let Some(&(_, '{')) = chars.peek() {
                    chars.next();
                    continue;
                }
                let mut name = String::new();
                let mut closed = false;
                for (_, inner) in chars.by_ref() {
                    if inner == '}' {
                        closed = true;
                        break;
                    }
                    if inner == '{' || inner.is_whitespace() {
                        return Err(format!("malformed placeholder near \"{{{name}{inner}\""));
                    }
                    name.push(inner);
                }
                if !closed {
                    return Err(format!("unclosed placeholder \"{{{name}\""));
                }
                if name.is_empty() {
                    return Err("empty placeholder \"{}\"".to_string());
                }
                names.insert(name);
            }
            '}' => {
                if let Some(&(_, '}')) = chars.peek() {
                    chars.next();
                    continue;
                }
                return Err("stray closing brace \"}\"".to_string());
            }
            _ => {}
        }
    }

    Ok(names)
}

fn validate_placeholders(
    file: &str,
    section: &str,
    key: &str,
    english: &str,
    translation: &str,
) -> Result<(), String> {
    if translation.is_empty() {
        return Ok(());
    }
    let expected = extract_placeholders(english).map_err(|err| {
        format!("{file}: in [{section}], key \"{key}\" has an invalid English placeholder ({err}).")
    })?;
    let actual = extract_placeholders(translation).map_err(|err| {
        format!(
            "{file}: in [{section}], translation for \"{key}\" has an invalid placeholder ({err})."
        )
    })?;
    if expected != actual {
        let fmt_set = |s: &BTreeSet<String>| -> String {
            if s.is_empty() {
                "none".to_string()
            } else {
                s.iter()
                    .map(|p| format!("{{{p}}}"))
                    .collect::<Vec<_>>()
                    .join(", ")
            }
        };
        return Err(format!(
            "{file}: in [{section}], translation for \"{key}\" uses placeholders ({}) instead of ({}).",
            fmt_set(&actual),
            fmt_set(&expected)
        ));
    }
    Ok(())
}

fn validate_date_pattern(file: &str, field: &str, pattern: &str) -> Result<(), String> {
    if pattern.is_empty() {
        return Ok(());
    }
    let used = extract_placeholders(pattern).map_err(|err| {
        format!("{file}: in [dates], {field} has an invalid placeholder ({err}).")
    })?;
    for name in &used {
        if !VALID_DATE_PLACEHOLDERS.contains(&name.as_str()) {
            return Err(format!(
                "{file}: in [dates], {field} uses unknown placeholder \"{{{name}}}\"."
            ));
        }
    }
    Ok(())
}

fn validate_raw_dates(file: &str, raw: &RawDates) -> Result<MergedDates, String> {
    let mut out = MergedDates::default();

    if let Some(days) = &raw.weekdays {
        if days.len() != 7 {
            return Err(format!(
                "{file}: in [dates], weekdays must list 7 names (Monday to Sunday), found {}.",
                days.len()
            ));
        }
        for (i, d) in days.iter().enumerate() {
            out.weekdays[i] = d.clone();
        }
    }

    if let Some(days) = &raw.weekdays_short {
        if days.len() != 7 {
            return Err(format!(
                "{file}: in [dates], weekdays_short must list 7 names (Monday to Sunday), found {}.",
                days.len()
            ));
        }
        for (i, d) in days.iter().enumerate() {
            out.weekdays_short[i] = d.clone();
        }
    }

    if let Some(months) = &raw.months {
        if months.len() != 12 {
            return Err(format!(
                "{file}: in [dates], months must list 12 names (January to December), found {}.",
                months.len()
            ));
        }
        for (i, m) in months.iter().enumerate() {
            out.months[i] = m.clone();
        }
    }

    if let Some(months) = &raw.months_short {
        if months.len() != 12 {
            return Err(format!(
                "{file}: in [dates], months_short must list 12 names (January to December), found {}.",
                months.len()
            ));
        }
        for (i, m) in months.iter().enumerate() {
            out.months_short[i] = m.clone();
        }
    }

    if let Some(p) = &raw.weekday_day_month {
        validate_date_pattern(file, "weekday_day_month", p)?;
        out.weekday_day_month = p.clone();
    }
    if let Some(p) = &raw.day_month_at_time {
        validate_date_pattern(file, "day_month_at_time", p)?;
        out.day_month_at_time = p.clone();
    }
    if let Some(p) = &raw.short_date_and_time {
        validate_date_pattern(file, "short_date_and_time", p)?;
        out.short_date_and_time = p.clone();
    }

    Ok(out)
}

fn parse_raw_file(file: &str, content: &str) -> Result<RawLanguageFile, String> {
    toml::from_str::<RawLanguageFile>(content)
        .map_err(|err| format!("{file}: is not valid TOML ({err})."))
}

fn validate_lang_code(file: &str, code: &str) -> Result<(), String> {
    if code == "en" {
        return Err(format!(
            "{file}: English (\"en\") is built in and cannot be added as a language file."
        ));
    }
    let langid: LanguageIdentifier = code
        .parse()
        .map_err(|err| format!("{file}: \"{code}\" is not a valid language code ({err})."))?;
    // Ensure intl_pluralrules accepts this language code as well.
    if intl_pluralrules::PluralRules::create(langid, intl_pluralrules::PluralRuleType::CARDINAL)
        .is_err()
    {
        return Err(format!(
            "{file}: no plural rules are available for language code \"{code}\"."
        ));
    }
    Ok(())
}

/// Parses and validates a single standalone TOML string (used by tests).
pub fn parse_single_toml(
    file: &str,
    content: &str,
    expected_code: &str,
) -> Result<MergedLanguage, String> {
    let raw = parse_raw_file(file, content)?;
    merge_language_files(expected_code, vec![(file.to_string(), raw)])
}

fn merge_language_files(
    code: &str,
    files: Vec<(String, RawLanguageFile)>,
) -> Result<MergedLanguage, String> {
    let mut iter = files.into_iter();
    let (base_file, base) = iter
        .next()
        .ok_or_else(|| format!("No language files found for \"{code}\"."))?;

    validate_lang_code(&base_file, code)?;

    if let Some(declared_code) = &base.code {
        if declared_code != code {
            return Err(format!(
                "{base_file}: code is \"{declared_code}\", which does not match filename code \"{code}\"."
            ));
        }
    } else {
        return Err(format!("{base_file}: missing required \"code\" field."));
    }

    let name = match &base.name {
        Some(n) if !n.trim().is_empty() => n.clone(),
        _ => {
            return Err(format!(
                "{base_file}: missing required \"name\" field (for example \"Nederlands\")."
            ))
        }
    };

    let decimal_mark = match &base.decimal_mark {
        Some(mark) if !mark.is_empty() => mark.clone(),
        Some(_) => return Err(format!("{base_file}: \"decimal_mark\" cannot be empty.")),
        None => ".".to_string(),
    };

    let complete = base.complete.unwrap_or(false);
    let dates = match &base.dates {
        Some(raw_dates) => validate_raw_dates(&base_file, raw_dates)?,
        None => MergedDates::default(),
    };

    let mut merged = MergedLanguage {
        code: code.to_string(),
        name,
        decimal_mark,
        complete,
        dates,
        text: BTreeMap::new(),
        plural: BTreeMap::new(),
        context: BTreeMap::new(),
    };

    let mut text_sources: BTreeMap<String, String> = BTreeMap::new();
    let mut context_sources: BTreeMap<String, String> = BTreeMap::new();
    let mut plural_sources: BTreeMap<String, String> = BTreeMap::new();

    let all_files = std::iter::once((base_file.clone(), base)).chain(iter);
    for (idx, (file, raw)) in all_files.enumerate() {
        if idx > 0 {
            if let Some(part_code) = &raw.code {
                if part_code != code {
                    return Err(format!(
                        "{file}: code \"{part_code}\" does not match \"{code}\" in {base_file}."
                    ));
                }
            }
            if let Some(part_name) = &raw.name {
                if part_name != &merged.name {
                    return Err(format!(
                        "{file} and {base_file}: conflicting \"name\" values (\"{part_name}\" vs \"{}\").",
                        merged.name
                    ));
                }
            }
            if let Some(part_mark) = &raw.decimal_mark {
                if part_mark != &merged.decimal_mark {
                    return Err(format!(
                        "{file} and {base_file}: conflicting \"decimal_mark\" values (\"{part_mark}\" vs \"{}\").",
                        merged.decimal_mark
                    ));
                }
            }
            if let Some(part_complete) = raw.complete {
                if part_complete != merged.complete {
                    return Err(format!(
                        "{file} and {base_file}: conflicting \"complete\" values."
                    ));
                }
            }
            if let Some(part_dates) = &raw.dates {
                let parsed = validate_raw_dates(&file, part_dates)?;
                if parsed != merged.dates {
                    return Err(format!(
                        "{file} and {base_file}: conflicting [dates] sections; keep [dates] in {base_file}."
                    ));
                }
            }
        }

        for (key, value) in raw.text {
            validate_placeholders(&file, "text", &key, &key, &value)?;
            if let Some(existing) = merged.text.get(&key) {
                if existing != &value {
                    let prev_file = &text_sources[&key];
                    return Err(format!(
                        "{prev_file} and {file}: conflicting translations for \"{key}\" (\"{existing}\" vs \"{value}\")."
                    ));
                }
            } else {
                merged.text.insert(key.clone(), value);
                text_sources.insert(key, file.clone());
            }
        }

        for (key, value) in raw.context {
            let Some((_, english)) = key.split_once('|') else {
                return Err(format!(
                    "{file}: in [context], key \"{key}\" must look like \"context|English\"."
                ));
            };
            validate_placeholders(&file, "context", &key, english, &value)?;
            if let Some(existing) = merged.context.get(&key) {
                if existing != &value {
                    let prev_file = &context_sources[&key];
                    return Err(format!(
                        "{prev_file} and {file}: conflicting context translations for \"{key}\" (\"{existing}\" vs \"{value}\")."
                    ));
                }
            } else {
                merged.context.insert(key.clone(), value);
                context_sources.insert(key, file.clone());
            }
        }

        for (key, forms) in raw.plural {
            let mut parsed_forms = BTreeMap::new();
            for (cat_name, value) in forms {
                let cat = PluralCategory::from_name(&cat_name).ok_or_else(|| {
                    format!(
                        "{file}: in [plural], key \"{key}\" has unknown plural category \"{cat_name}\" (expected zero, one, two, few, many, or other)."
                    )
                })?;
                validate_placeholders(&file, "plural", &key, &key, &value)?;
                parsed_forms.insert(cat, value);
            }
            if let Some(existing) = merged.plural.get(&key) {
                if existing != &parsed_forms {
                    let prev_file = &plural_sources[&key];
                    return Err(format!(
                        "{prev_file} and {file}: conflicting plural translations for \"{key}\"."
                    ));
                }
            } else {
                merged.plural.insert(key.clone(), parsed_forms);
                plural_sources.insert(key, file.clone());
            }
        }
    }

    Ok(merged)
}

/// Splits a `.toml` filename stem into `(language_code, optional_part)`.
fn split_lang_filename(path: &Path) -> Option<(String, Option<String>)> {
    let ext = path.extension()?.to_str()?;
    if ext != "toml" {
        return None;
    }
    let stem = path.file_stem()?.to_str()?;
    if let Some((code, part)) = stem.split_once('.') {
        Some((code.to_string(), Some(part.to_string())))
    } else {
        Some((stem.to_string(), None))
    }
}

/// Loads, validates, and merges every `lang/<code>.toml` (and `lang/<code>.<part>.toml`) in `lang_dir`.
/// Returns the merged languages sorted by code, and the list of all discovered `.toml` file paths.
pub fn load_lang_dir(lang_dir: &Path) -> Result<(Vec<MergedLanguage>, Vec<PathBuf>), String> {
    if !lang_dir.exists() {
        return Ok((Vec::new(), Vec::new()));
    }

    let entries = fs::read_dir(lang_dir)
        .map_err(|err| format!("Could not read {}: {err}", lang_dir.display()))?;

    let mut grouped: BTreeMap<String, (Option<PathBuf>, Vec<PathBuf>)> = BTreeMap::new();
    let mut all_paths = Vec::new();

    for entry in entries {
        let entry = entry.map_err(|err| format!("Could not read {}: {err}", lang_dir.display()))?;
        let path = entry.path();
        if !path.is_file() {
            continue;
        }
        let Some((code, part)) = split_lang_filename(&path) else {
            continue;
        };
        all_paths.push(path.clone());
        let slot = grouped.entry(code).or_default();
        if part.is_none() {
            slot.0 = Some(path);
        } else {
            slot.1.push(path);
        }
    }

    all_paths.sort();

    let mut languages = Vec::new();
    for (code, (base_opt, mut parts)) in grouped {
        parts.sort();
        let base_path = base_opt.ok_or_else(|| {
            let part_name = parts
                .first()
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str())
                .unwrap_or("part file");
            format!("lang/{part_name} has no main language file lang/{code}.toml.")
        })?;

        let mut raw_files = Vec::with_capacity(1 + parts.len());
        for path in std::iter::once(base_path).chain(parts) {
            let label = format!(
                "lang/{}",
                path.file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("unknown.toml")
            );
            let content = fs::read_to_string(&path)
                .map_err(|err| format!("Could not read {label}: {err}"))?;
            let raw = parse_raw_file(&label, &content)?;
            raw_files.push((label, raw));
        }

        languages.push(merge_language_files(&code, raw_files)?);
    }

    Ok((languages, all_paths))
}
