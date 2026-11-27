# Adding a Language to Homeview

Homeview shows English by default. You can add another language by adding a single file in this `lang/` folder—no changes to the app's code are needed.

## What Languages Work

- **Ready out of the box:** Languages written **left-to-right** in **Latin, Greek, or Cyrillic** letters (for example Dutch, German, French, Spanish, Polish, Greek, or Ukrainian) work simply by adding a file here.
- **Need a typeface change first:** Languages that use other scripts (such as Arabic, Hebrew, Chinese, Japanese, Korean, Thai, or Devanagari) need a matching font added to the app, because Homeview uses the Inter font.
- **Not supported yet:** **Right-to-left (RTL)** languages (such as Arabic and Hebrew) are not supported yet, because the screen layout only flows left-to-right.

## Quick Start: Creating a New Language File

Run this command from the project folder, replacing `de` with your language's short code and `Deutsch` with its name in that language:

```
cargo run -p homeview-i18n --example new_language -- de Deutsch
```

This creates `lang/de.toml` with every phrase currently used in Homeview ready for you to fill in.

If you are translating into Dutch, also read [lang/GLOSSARY.md](GLOSSARY.md) so every translator uses the same words.

## How the File Is Structured

A language file uses plain `key = "value"` pairs:

```toml
name = "Deutsch"
code = "de"
decimal_mark = ","
complete = false
```

- `name`: How the language appears in Settings (written in that language, e.g. `"Nederlands"`, `"Deutsch"`, `"Français"`).
- `code`: The standard language tag, matching the filename (for example `"nl"` for `nl.toml`, or `"pt-BR"` for `pt-BR.toml`). `"en"` is built in and cannot be added as a file.
- `decimal_mark`: The character used in decimal numbers, such as `","` (`20,4`) or `"."` (`20.4`).
- `complete`: Leave `false` while translating. Change to `true` only once every phrase, plural, context entry, and date pattern is translated.

### Dates (`[dates]`)

```toml
[dates]
weekdays = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"]
weekdays_short = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"]
months = ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"]
months_short = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"]
weekday_day_month = "{weekday} {day} {month}"
day_month_at_time = "{day} {month} at {time}"
short_date_and_time = "{month_short} {day}, {year} · {time}"
```

- `weekdays` and `weekdays_short` always have **7** items, starting on **Monday**.
- `months` and `months_short` always have **12** items, starting in **January**.
- Available placeholders in the three date patterns are `{weekday}`, `{weekday_short}`, `{day}`, `{day_padded}`, `{month}`, `{month_short}`, `{year}`, and `{time}`.

### Normal Phrases (`[text]`)

```toml
[text]
"Settings" = "Instellingen"
"{done} of {all} set up" = "{done} van {all} ingesteld"
```

- Keep words inside `{curly braces}` **exactly** as written in English (for example `{done}` and `{all}`), even if you change their order in the sentence.
- Leaving a translation empty (`""`) keeps the English text on screen until you fill it in.

### Numbers and Plurals (`[plural]`)

```toml
[plural]
"{n} light on" = { one = "{n} lamp aan", other = "{n} lampen aan" }
```

- The key on the left is the English **singular** form.
- On the right, fill in the forms your language needs (`zero`, `one`, `two`, `few`, `many`, `other`). Every non-empty form must keep the same `{placeholders}` (such as `{n}`).

### Same English Word, Different Meanings (`[context]`)

```toml
[context]
"wifi|Open" = "Open"
"action|Open" = "Openen"
```

- When one English word means two different things depending on where it appears, the key looks like `"place|English word"`. Translate the meaning for that place.

## Splitting a Language Across Multiple Files

If several people translate one language together, you can split translations across `lang/<code>.toml` plus extra files named `lang/<code>.<part>.toml` (for example `lang/nl.settings.toml` and `lang/nl.weather.toml`).

- Keep `name`, `code`, `decimal_mark`, `complete`, and `[dates]` in the main `lang/<code>.toml` file.
- Put each person's `[text]`, `[plural]`, and `[context]` entries in their own `lang/<code>.<part>.toml` file.
- Every file is merged automatically when building. If two files give **different** translations for the same English phrase, the build stops and tells you which two files disagree.

## Checking Your Progress

Run:

```
cargo run -p homeview-i18n --example check
```

This prints, for each language, which phrases are still missing and which old translations are no longer used in the app. When a language has `complete = true`, automated tests also check that nothing is missing.

## For Programmers

The source scanner collects translatable phrases directly from the Rust source so translators never miss a string. An automated test fails if any call slips past it, so follow these two rules whenever you call `tr`, `tr_as`, `trf!`, or `trn!`:

1. **Always write the text in quotes right at the call site.** Pass a string literal directly inside `tr("...")`, `tr_as("...", "...")`, `trf!("...", ...)`, and `trn!(count, "...", "...")`—never a variable, a `const`, or a `format!` result.
2. **Turn a `const` display text into a small function.** Because a `const` holds a fixed string that never switches when the language changes—and cannot be picked up by the scanner at the call site—replace `const TITLE: &str = "Settings";` with `fn title() -> &'static str { tr("Settings") }`.
