//! Workspace source scanner and translation completeness checker.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use intl_pluralrules::{PluralRuleType, PluralRules};
use unic_langid::LanguageIdentifier;

use crate::format::{load_lang_dir, MergedLanguage, PluralCategory};

/// Every translatable key discovered in the workspace's Rust source files.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CollectedKeys {
    /// Strings passed to `tr(...)` or `trf!(...)`.
    pub texts: BTreeSet<String>,
    /// Pairs `(context, english)` passed to `tr_as(...)`.
    pub contexts: BTreeSet<(String, String)>,
    /// Map from `singular` -> `plural` passed to `trn!(count, singular, plural, ...)`.
    pub plurals: BTreeMap<String, String>,
}

/// Missing and unused items for one language file set.
#[derive(Debug, Clone)]
pub struct LanguageReport {
    pub code: String,
    pub name: String,
    pub complete: bool,
    pub missing: Vec<String>,
    pub unused: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct WorkspaceCheck {
    pub keys: CollectedKeys,
    pub reports: Vec<LanguageReport>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Token {
    Ident(String),
    Str(String),
    Punct(char),
    Delim(char),
}

struct Lexer<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> Lexer<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            src,
            bytes: src.as_bytes(),
            pos: 0,
        }
    }

    fn peek_byte(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn peek_byte_at(&self, offset: usize) -> Option<u8> {
        self.bytes.get(self.pos + offset).copied()
    }

    fn next_char(&mut self) -> Option<char> {
        let rest = &self.src[self.pos..];
        let ch = rest.chars().next()?;
        self.pos += ch.len_utf8();
        Some(ch)
    }

    fn skip_line_comment(&mut self) {
        self.pos += 2;
        while let Some(b) = self.peek_byte() {
            self.pos += 1;
            if b == b'\n' {
                break;
            }
        }
    }

    fn skip_block_comment(&mut self) {
        self.pos += 2;
        let mut depth = 1usize;
        while self.pos < self.bytes.len() && depth > 0 {
            if self.peek_byte() == Some(b'/') && self.peek_byte_at(1) == Some(b'*') {
                depth += 1;
                self.pos += 2;
            } else if self.peek_byte() == Some(b'*') && self.peek_byte_at(1) == Some(b'/') {
                depth -= 1;
                self.pos += 2;
            } else {
                self.pos += 1;
            }
        }
    }

    fn read_normal_string(&mut self) -> Option<String> {
        // Consume opening '"'
        self.pos += 1;
        let mut out = String::new();
        while let Some(ch) = self.next_char() {
            match ch {
                '"' => return Some(out),
                '\\' => {
                    let esc = self.next_char()?;
                    match esc {
                        '"' => out.push('"'),
                        '\\' => out.push('\\'),
                        'n' => out.push('\n'),
                        'r' => out.push('\r'),
                        't' => out.push('\t'),
                        '0' => out.push('\0'),
                        '\'' => out.push('\''),
                        'x' => {
                            let h1 = self.next_char()?;
                            let h2 = self.next_char()?;
                            let mut buf = String::new();
                            buf.push(h1);
                            buf.push(h2);
                            if let Ok(val) = u8::from_str_radix(&buf, 16) {
                                out.push(val as char);
                            }
                        }
                        'u' => {
                            if self.peek_byte() == Some(b'{') {
                                self.pos += 1;
                                let mut hex = String::new();
                                while let Some(c) = self.next_char() {
                                    if c == '}' {
                                        break;
                                    }
                                    if c != '_' {
                                        hex.push(c);
                                    }
                                }
                                if let Ok(code) = u32::from_str_radix(&hex, 16) {
                                    if let Some(decoded) = char::from_u32(code) {
                                        out.push(decoded);
                                    }
                                }
                            }
                        }
                        '\n' => {
                            self.skip_line_continuation_whitespace();
                        }
                        '\r' if self.peek_byte() == Some(b'\n') => {
                            self.pos += 1;
                            self.skip_line_continuation_whitespace();
                        }
                        other => out.push(other),
                    }
                }
                other => out.push(other),
            }
        }
        None
    }

    fn skip_line_continuation_whitespace(&mut self) {
        while let Some(b) = self.peek_byte() {
            if matches!(b, b' ' | b'\t' | b'\n' | b'\r') {
                self.pos += 1;
            } else {
                break;
            }
        }
    }

    fn try_read_raw_string(&mut self, start_pos: usize) -> Option<String> {
        let mut idx = start_pos;
        let mut hashes = 0usize;
        while self.bytes.get(idx) == Some(&b'#') {
            hashes += 1;
            idx += 1;
        }
        if self.bytes.get(idx) != Some(&b'"') {
            return None;
        }
        idx += 1;
        let content_start = idx;
        while idx < self.bytes.len() {
            if self.bytes[idx] == b'"' {
                let mut matched = 0usize;
                while matched < hashes && self.bytes.get(idx + 1 + matched) == Some(&b'#') {
                    matched += 1;
                }
                if matched == hashes {
                    let s = self.src[content_start..idx].to_string();
                    self.pos = idx + 1 + hashes;
                    return Some(s);
                }
            }
            idx += 1;
        }
        None
    }

    fn skip_char_or_lifetime(&mut self) -> Token {
        // Consume opening '\''
        let start = self.pos;
        self.pos += 1;
        let Some(first) = self.next_char() else {
            return Token::Punct('\'');
        };
        if first == '\\' {
            // Escaped char literal: consume until closing '\''
            while let Some(c) = self.next_char() {
                if c == '\\' {
                    let _ = self.next_char();
                } else if c == '\'' {
                    break;
                }
            }
            return Token::Punct('\'');
        }
        if first != '\'' && self.peek_byte() == Some(b'\'') {
            // Single-character literal like '"' or 'a'
            self.pos += 1;
            return Token::Punct('\'');
        }
        // Otherwise it's a lifetime like `'static`; rewind to after '\'' so ident follows cleanly
        self.pos = start + 1;
        Token::Punct('\'')
    }

    fn tokenize(mut self) -> Vec<Token> {
        let mut tokens = Vec::new();
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b.is_ascii_whitespace() {
                self.pos += 1;
                continue;
            }
            if b == b'/' && self.peek_byte_at(1) == Some(b'/') {
                self.skip_line_comment();
                continue;
            }
            if b == b'/' && self.peek_byte_at(1) == Some(b'*') {
                self.skip_block_comment();
                continue;
            }
            if b == b'"' {
                if let Some(s) = self.read_normal_string() {
                    tokens.push(Token::Str(s));
                }
                continue;
            }
            if b == b'\'' {
                tokens.push(self.skip_char_or_lifetime());
                continue;
            }
            if b == b'r' {
                if let Some(s) = self.try_read_raw_string(self.pos + 1) {
                    tokens.push(Token::Str(s));
                    continue;
                }
            }
            if b == b'b' {
                if self.peek_byte_at(1) == Some(b'"') {
                    self.pos += 1;
                    let _ = self.read_normal_string();
                    tokens.push(Token::Punct('b'));
                    continue;
                }
                if self.peek_byte_at(1) == Some(b'r') {
                    if self.try_read_raw_string(self.pos + 2).is_some() {
                        tokens.push(Token::Punct('b'));
                        continue;
                    }
                }
            }

            let ch = self.next_char().expect("pos < len");
            if is_ident_start(ch) {
                let mut ident = String::new();
                ident.push(ch);
                while let Some(next_ch) = self.src[self.pos..].chars().next() {
                    if is_ident_continue(next_ch) {
                        ident.push(next_ch);
                        self.pos += next_ch.len_utf8();
                    } else {
                        break;
                    }
                }
                tokens.push(Token::Ident(ident));
            } else if matches!(ch, '(' | ')' | '[' | ']' | '{' | '}') {
                tokens.push(Token::Delim(ch));
            } else {
                tokens.push(Token::Punct(ch));
            }
        }
        tokens
    }
}

fn is_ident_start(c: char) -> bool {
    c == '_' || c.is_alphabetic()
}

fn is_ident_continue(c: char) -> bool {
    c == '_' || c.is_alphanumeric()
}

fn matching_close(open: char) -> char {
    match open {
        '(' => ')',
        '[' => ']',
        '{' => '}',
        _ => unreachable!(),
    }
}

/// Checks if `tokens[i..]` starts with `#[cfg(test)]` and returns the index right after `]`.
fn match_cfg_test_attr(tokens: &[Token], i: usize) -> Option<usize> {
    if tokens.get(i) != Some(&Token::Punct('#'))
        || tokens.get(i + 1) != Some(&Token::Delim('['))
        || tokens.get(i + 2) != Some(&Token::Ident("cfg".to_string()))
        || tokens.get(i + 3) != Some(&Token::Delim('('))
        || tokens.get(i + 4) != Some(&Token::Ident("test".to_string()))
        || tokens.get(i + 5) != Some(&Token::Delim(')'))
        || tokens.get(i + 6) != Some(&Token::Delim(']'))
    {
        return None;
    }
    Some(i + 7)
}

/// Skips the item annotated by `#[cfg(test)]` (for example `mod tests { ... }` or `fn foo() { ... }`).
fn skip_item(tokens: &[Token], mut i: usize) -> usize {
    while i < tokens.len() {
        match &tokens[i] {
            Token::Delim('{') => {
                let mut depth = 1usize;
                i += 1;
                while i < tokens.len() && depth > 0 {
                    match tokens[i] {
                        Token::Delim('{') => depth += 1,
                        Token::Delim('}') => depth -= 1,
                        _ => {}
                    }
                    i += 1;
                }
                return i;
            }
            Token::Punct(';') => return i + 1,
            _ => i += 1,
        }
    }
    i
}

/// Scans a single Rust source string for `tr`, `tr_as`, `trf!`, and `trn!` calls.
pub fn scan_source(src: &str, out: &mut CollectedKeys) {
    let tokens = Lexer::new(src).tokenize();
    let mut i = 0usize;

    while i < tokens.len() {
        if let Some(after_attr) = match_cfg_test_attr(&tokens, i) {
            i = skip_item(&tokens, after_attr);
            continue;
        }

        let Token::Ident(name) = &tokens[i] else {
            i += 1;
            continue;
        };

        let preceded_by_dot_or_fn = i > 0
            && (matches!(&tokens[i - 1], Token::Punct('.'))
                || matches!(&tokens[i - 1], Token::Ident(prev) if prev == "fn"));
        if preceded_by_dot_or_fn {
            i += 1;
            continue;
        }

        match name.as_str() {
            "tr" => {
                if tokens.get(i + 1) == Some(&Token::Delim('(')) {
                    if let Some(Token::Str(english)) = tokens.get(i + 2) {
                        out.texts.insert(english.clone());
                    }
                }
            }
            "tr_as" => {
                if tokens.get(i + 1) == Some(&Token::Delim('(')) {
                    if let (
                        Some(Token::Str(ctx)),
                        Some(Token::Punct(',')),
                        Some(Token::Str(english)),
                    ) = (tokens.get(i + 2), tokens.get(i + 3), tokens.get(i + 4))
                    {
                        out.contexts.insert((ctx.clone(), english.clone()));
                    }
                }
            }
            "trf" => {
                if tokens.get(i + 1) == Some(&Token::Punct('!')) {
                    if let Some(Token::Delim(open @ ('(' | '[' | '{'))) = tokens.get(i + 2) {
                        let _ = open;
                        if let Some(Token::Str(template)) = tokens.get(i + 3) {
                            out.texts.insert(template.clone());
                        }
                    }
                }
            }
            "trn" => {
                if tokens.get(i + 1) == Some(&Token::Punct('!')) {
                    if let Some(Token::Delim(open @ ('(' | '[' | '{'))) = tokens.get(i + 2) {
                        let close = matching_close(*open);
                        if let Some((singular, plural)) =
                            extract_trn_strings(&tokens, i + 3, *open, close)
                        {
                            out.plurals.insert(singular, plural);
                        }
                    }
                }
            }
            _ => {}
        }

        i += 1;
    }
}

fn extract_trn_strings(
    tokens: &[Token],
    mut idx: usize,
    open: char,
    close: char,
) -> Option<(String, String)> {
    // Advance past `count_expr,` at top-level delimiter depth.
    let mut depth = 1usize;
    while idx < tokens.len() && depth > 0 {
        match &tokens[idx] {
            Token::Delim(c) if *c == open => depth += 1,
            Token::Delim(c) if *c == close => {
                depth -= 1;
                if depth == 0 {
                    return None;
                }
            }
            Token::Delim('(' | '[' | '{') => depth += 1,
            Token::Delim(')' | ']' | '}') => depth -= 1,
            Token::Punct(',') if depth == 1 => {
                idx += 1;
                break;
            }
            _ => {}
        }
        idx += 1;
    }

    let Token::Str(singular) = tokens.get(idx)? else {
        return None;
    };
    if tokens.get(idx + 1) != Some(&Token::Punct(',')) {
        return None;
    }
    let Token::Str(plural) = tokens.get(idx + 2)? else {
        return None;
    };
    Some((singular.clone(), plural.clone()))
}

fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<(), String> {
    if !dir.exists() {
        return Ok(());
    }
    let entries =
        fs::read_dir(dir).map_err(|err| format!("Could not read {}: {err}", dir.display()))?;
    for entry in entries {
        let entry = entry.map_err(|err| format!("Could not read {}: {err}", dir.display()))?;
        let path = entry.path();
        if path.is_dir() {
            collect_rs_files(&path, out)?;
        } else if path.extension().and_then(|e| e.to_str()) == Some("rs") {
            out.push(path);
        }
    }
    Ok(())
}

/// Scans `crates/*/src` and `crates/*/examples` in `workspace_root` (ignoring `vendor/` and `target/`).
pub fn scan_workspace(workspace_root: &Path) -> Result<CollectedKeys, String> {
    let crates_dir = workspace_root.join("crates");
    let entries = fs::read_dir(&crates_dir)
        .map_err(|err| format!("Could not read {}: {err}", crates_dir.display()))?;

    let mut rs_files = Vec::new();
    for entry in entries {
        let entry =
            entry.map_err(|err| format!("Could not read {}: {err}", crates_dir.display()))?;
        let crate_path = entry.path();
        if !crate_path.is_dir() {
            continue;
        }
        collect_rs_files(&crate_path.join("src"), &mut rs_files)?;
        collect_rs_files(&crate_path.join("examples"), &mut rs_files)?;
    }

    rs_files.sort();
    let mut keys = CollectedKeys::default();
    for path in rs_files {
        let content = fs::read_to_string(&path)
            .map_err(|err| format!("Could not read {}: {err}", path.display()))?;
        scan_source(&content, &mut keys);
    }

    Ok(keys)
}

/// Returns the integer plural categories used by `code` (in canonical order), always including `Other`.
pub fn required_plural_categories(code: &str) -> Vec<PluralCategory> {
    let Ok(langid) = code.parse::<LanguageIdentifier>() else {
        return vec![PluralCategory::One, PluralCategory::Other];
    };
    let Ok(rules) = PluralRules::create(langid, PluralRuleType::CARDINAL) else {
        return vec![PluralCategory::One, PluralCategory::Other];
    };

    let mut seen = BTreeSet::new();
    for n in 0..=200u64 {
        if let Ok(cat) = rules.select(n) {
            seen.insert(PluralCategory::from_intl(cat));
        }
    }
    if let Ok(cat) = rules.select(1000u64) {
        seen.insert(PluralCategory::from_intl(cat));
    }
    seen.insert(PluralCategory::Other);
    seen.into_iter().collect()
}

fn check_language(keys: &CollectedKeys, lang: &MergedLanguage) -> LanguageReport {
    let mut missing = Vec::new();
    let mut unused = Vec::new();
    let needed_plurals = required_plural_categories(&lang.code);

    if lang.complete {
        if lang.dates.weekdays.iter().any(|s| s.is_empty()) {
            missing.push("[dates] weekdays has empty entries".to_string());
        }
        if lang.dates.weekdays_short.iter().any(|s| s.is_empty()) {
            missing.push("[dates] weekdays_short has empty entries".to_string());
        }
        if lang.dates.months.iter().any(|s| s.is_empty()) {
            missing.push("[dates] months has empty entries".to_string());
        }
        if lang.dates.months_short.iter().any(|s| s.is_empty()) {
            missing.push("[dates] months_short has empty entries".to_string());
        }
        if lang.dates.weekday_day_month.is_empty() {
            missing.push("[dates] weekday_day_month".to_string());
        }
        if lang.dates.day_month_at_time.is_empty() {
            missing.push("[dates] day_month_at_time".to_string());
        }
        if lang.dates.short_date_and_time.is_empty() {
            missing.push("[dates] short_date_and_time".to_string());
        }
    }

    for key in &keys.texts {
        match lang.text.get(key) {
            Some(val) if !val.is_empty() => {}
            _ => missing.push(format!("[text] {key:?}")),
        }
    }
    for key in lang.text.keys() {
        if !keys.texts.contains(key) {
            unused.push(format!("[text] {key:?}"));
        }
    }

    for (ctx, eng) in &keys.contexts {
        let joined = format!("{ctx}|{eng}");
        match lang.context.get(&joined) {
            Some(val) if !val.is_empty() => {}
            _ => missing.push(format!("[context] {joined:?}")),
        }
    }
    for key in lang.context.keys() {
        let is_used = key
            .split_once('|')
            .is_some_and(|(ctx, eng)| keys.contexts.contains(&(ctx.to_string(), eng.to_string())));
        if !is_used {
            unused.push(format!("[context] {key:?}"));
        }
    }

    for singular in keys.plurals.keys() {
        match lang.plural.get(singular) {
            Some(forms) => {
                let missing_cats: Vec<&str> = needed_plurals
                    .iter()
                    .filter(|cat| forms.get(cat).is_none_or(|v| v.is_empty()))
                    .map(|cat| cat.as_str())
                    .collect();
                if !missing_cats.is_empty() {
                    missing.push(format!(
                        "[plural] {singular:?} (missing: {})",
                        missing_cats.join(", ")
                    ));
                }
            }
            None => missing.push(format!("[plural] {singular:?}")),
        }
    }
    for key in lang.plural.keys() {
        if !keys.plurals.contains_key(key) {
            unused.push(format!("[plural] {key:?}"));
        }
    }

    LanguageReport {
        code: lang.code.clone(),
        name: lang.name.clone(),
        complete: lang.complete,
        missing,
        unused,
    }
}

/// Scans the workspace and checks every language in `lang/`.
pub fn check_workspace(workspace_root: &Path) -> Result<WorkspaceCheck, String> {
    let keys = scan_workspace(workspace_root)?;
    let (languages, _) = load_lang_dir(&workspace_root.join("lang"))?;
    let reports = languages
        .iter()
        .map(|lang| check_language(&keys, lang))
        .collect();
    Ok(WorkspaceCheck { keys, reports })
}
