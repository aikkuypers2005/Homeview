//! Workspace source scanner and translation completeness checker.

use std::collections::{BTreeMap, BTreeSet};
use std::fs;
use std::path::{Path, PathBuf};

use intl_pluralrules::{PluralRuleType, PluralRules};
use unic_langid::LanguageIdentifier;

use crate::format::{load_lang_dir, MergedLanguage, PluralCategory};

/// A call to `tr`, `tr_as`, `trf!`, or `trn!` whose text argument is not a string literal.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NonLiteralCall {
    pub file: String,
    pub line: usize,
    pub call: String,
    pub reason: String,
}

/// Every translatable key discovered in the workspace's Rust source files.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct CollectedKeys {
    /// Strings passed to `tr(...)` or `trf!(...)`.
    pub texts: BTreeSet<String>,
    /// Pairs `(context, english)` passed to `tr_as(...)`.
    pub contexts: BTreeSet<(String, String)>,
    /// Map from `singular` -> `plural` passed to `trn!(count, singular, plural, ...)`.
    pub plurals: BTreeMap<String, String>,
    /// Calls whose text argument was not a string literal (missed by static extraction).
    pub non_literals: Vec<NonLiteralCall>,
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

#[derive(Debug, Clone)]
struct LocatedToken {
    token: Token,
    line: usize,
}

struct Lexer<'a> {
    src: &'a str,
    bytes: &'a [u8],
    pos: usize,
    line: usize,
}

impl<'a> Lexer<'a> {
    fn new(src: &'a str) -> Self {
        Self {
            src,
            bytes: src.as_bytes(),
            pos: 0,
            line: 1,
        }
    }

    fn peek_byte(&self) -> Option<u8> {
        self.bytes.get(self.pos).copied()
    }

    fn peek_byte_at(&self, offset: usize) -> Option<u8> {
        self.bytes.get(self.pos + offset).copied()
    }

    fn bump_byte(&mut self) -> Option<u8> {
        let b = self.bytes.get(self.pos).copied()?;
        self.pos += 1;
        if b == b'\n' {
            self.line += 1;
        }
        Some(b)
    }

    fn next_char(&mut self) -> Option<char> {
        let rest = &self.src[self.pos..];
        let ch = rest.chars().next()?;
        self.pos += ch.len_utf8();
        if ch == '\n' {
            self.line += 1;
        }
        Some(ch)
    }

    fn skip_line_comment(&mut self) {
        self.bump_byte();
        self.bump_byte();
        while let Some(b) = self.bump_byte() {
            if b == b'\n' {
                break;
            }
        }
    }

    fn skip_block_comment(&mut self) {
        self.bump_byte();
        self.bump_byte();
        let mut depth = 1usize;
        while self.pos < self.bytes.len() && depth > 0 {
            if self.peek_byte() == Some(b'/') && self.peek_byte_at(1) == Some(b'*') {
                depth += 1;
                self.bump_byte();
                self.bump_byte();
            } else if self.peek_byte() == Some(b'*') && self.peek_byte_at(1) == Some(b'/') {
                depth -= 1;
                self.bump_byte();
                self.bump_byte();
            } else {
                self.bump_byte();
            }
        }
    }

    fn read_normal_string(&mut self) -> Option<String> {
        // Consume opening '"'
        self.bump_byte();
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
                                self.bump_byte();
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
                            self.bump_byte();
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
                self.bump_byte();
            } else {
                break;
            }
        }
    }

    fn try_read_raw_string(&mut self, prefix_len: usize) -> Option<String> {
        let mut idx = self.pos + prefix_len;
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
                    let target_pos = idx + 1 + hashes;
                    while self.pos < target_pos {
                        self.bump_byte();
                    }
                    return Some(s);
                }
            }
            idx += 1;
        }
        None
    }

    fn skip_char_or_lifetime(&mut self) -> Token {
        let start_pos = self.pos;
        let start_line = self.line;
        // Consume opening '\''
        self.bump_byte();
        let Some(first) = self.next_char() else {
            return Token::Punct('\'');
        };
        if first == '\\' {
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
            self.bump_byte();
            return Token::Punct('\'');
        }
        // Otherwise it is a lifetime like `'static`; rewind to right after '\''.
        self.pos = start_pos + 1;
        self.line = start_line;
        Token::Punct('\'')
    }

    fn tokenize(mut self) -> Vec<LocatedToken> {
        let mut tokens = Vec::new();
        while self.pos < self.bytes.len() {
            let b = self.bytes[self.pos];
            if b.is_ascii_whitespace() {
                self.bump_byte();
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
            let tok_line = self.line;
            if b == b'"' {
                if let Some(s) = self.read_normal_string() {
                    tokens.push(LocatedToken {
                        token: Token::Str(s),
                        line: tok_line,
                    });
                }
                continue;
            }
            if b == b'\'' {
                let token = self.skip_char_or_lifetime();
                tokens.push(LocatedToken {
                    token,
                    line: tok_line,
                });
                continue;
            }
            if b == b'r' {
                if let Some(s) = self.try_read_raw_string(1) {
                    tokens.push(LocatedToken {
                        token: Token::Str(s),
                        line: tok_line,
                    });
                    continue;
                }
            }
            if b == b'b' {
                if self.peek_byte_at(1) == Some(b'"') {
                    self.bump_byte();
                    let _ = self.read_normal_string();
                    tokens.push(LocatedToken {
                        token: Token::Punct('b'),
                        line: tok_line,
                    });
                    continue;
                }
                if self.peek_byte_at(1) == Some(b'r') {
                    if self.try_read_raw_string(2).is_some() {
                        tokens.push(LocatedToken {
                            token: Token::Punct('b'),
                            line: tok_line,
                        });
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
                tokens.push(LocatedToken {
                    token: Token::Ident(ident),
                    line: tok_line,
                });
            } else if matches!(ch, '(' | ')' | '[' | ']' | '{' | '}') {
                tokens.push(LocatedToken {
                    token: Token::Delim(ch),
                    line: tok_line,
                });
            } else {
                tokens.push(LocatedToken {
                    token: Token::Punct(ch),
                    line: tok_line,
                });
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

fn token_at(tokens: &[LocatedToken], idx: usize) -> Option<&Token> {
    tokens.get(idx).map(|t| &t.token)
}

/// Checks if `tokens[i..]` starts with `#[cfg(test)]` and returns the index right after `]`.
fn match_cfg_test_attr(tokens: &[LocatedToken], i: usize) -> Option<usize> {
    if token_at(tokens, i) != Some(&Token::Punct('#'))
        || token_at(tokens, i + 1) != Some(&Token::Delim('['))
        || token_at(tokens, i + 2) != Some(&Token::Ident("cfg".to_string()))
        || token_at(tokens, i + 3) != Some(&Token::Delim('('))
        || token_at(tokens, i + 4) != Some(&Token::Ident("test".to_string()))
        || token_at(tokens, i + 5) != Some(&Token::Delim(')'))
        || token_at(tokens, i + 6) != Some(&Token::Delim(']'))
    {
        return None;
    }
    Some(i + 7)
}

/// Checks if `tokens[i..]` starts with `macro_rules! name <delim>` and returns the index after it.
fn skip_macro_rules(tokens: &[LocatedToken], i: usize) -> Option<usize> {
    if token_at(tokens, i) != Some(&Token::Ident("macro_rules".to_string()))
        || token_at(tokens, i + 1) != Some(&Token::Punct('!'))
    {
        return None;
    }
    if !matches!(token_at(tokens, i + 2), Some(Token::Ident(_))) {
        return None;
    }
    let Some(Token::Delim(open @ ('(' | '[' | '{'))) = token_at(tokens, i + 3) else {
        return None;
    };
    let close = matching_close(*open);
    let mut idx = i + 4;
    let mut depth = 1usize;
    while idx < tokens.len() && depth > 0 {
        match &tokens[idx].token {
            Token::Delim(c) if *c == *open => depth += 1,
            Token::Delim(c) if *c == close => depth -= 1,
            _ => {}
        }
        idx += 1;
    }
    if token_at(tokens, idx) == Some(&Token::Punct(';')) {
        idx += 1;
    }
    Some(idx)
}

/// Skips the item annotated by `#[cfg(test)]` (for example `mod tests { ... }` or `fn foo() { ... }`).
fn skip_item(tokens: &[LocatedToken], mut i: usize) -> usize {
    while i < tokens.len() {
        match &tokens[i].token {
            Token::Delim('{') => {
                let mut depth = 1usize;
                i += 1;
                while i < tokens.len() && depth > 0 {
                    match tokens[i].token {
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
/// Used directly in tests; workspace scans use `scan_source_for_file` so diagnostics carry paths.
pub fn scan_source(src: &str, out: &mut CollectedKeys) {
    scan_source_for_file("<inline>", src, out);
}

fn scan_source_for_file(file: &str, src: &str, out: &mut CollectedKeys) {
    let tokens = Lexer::new(src).tokenize();
    let mut i = 0usize;

    while i < tokens.len() {
        if let Some(after_attr) = match_cfg_test_attr(&tokens, i) {
            i = skip_item(&tokens, after_attr);
            continue;
        }
        if let Some(after_macro) = skip_macro_rules(&tokens, i) {
            i = after_macro;
            continue;
        }

        let Token::Ident(name) = &tokens[i].token else {
            i += 1;
            continue;
        };
        let call_line = tokens[i].line;

        let preceded_by_dot_or_fn = i > 0
            && (matches!(&tokens[i - 1].token, Token::Punct('.'))
                || matches!(&tokens[i - 1].token, Token::Ident(prev) if prev == "fn"));
        if preceded_by_dot_or_fn {
            i += 1;
            continue;
        }

        match name.as_str() {
            "tr" => {
                if token_at(&tokens, i + 1) == Some(&Token::Delim('(')) {
                    match (token_at(&tokens, i + 2), token_at(&tokens, i + 3)) {
                        (
                            Some(Token::Str(english)),
                            Some(Token::Delim(')') | Token::Punct(',')),
                        ) => {
                            out.texts.insert(english.clone());
                        }
                        _ => out.non_literals.push(NonLiteralCall {
                            file: file.to_string(),
                            line: call_line,
                            call: "tr".to_string(),
                            reason: "text argument must be a string literal in quotes".to_string(),
                        }),
                    }
                }
            }
            "tr_as" => {
                if token_at(&tokens, i + 1) == Some(&Token::Delim('(')) {
                    match (
                        token_at(&tokens, i + 2),
                        token_at(&tokens, i + 3),
                        token_at(&tokens, i + 4),
                        token_at(&tokens, i + 5),
                    ) {
                        (
                            Some(Token::Str(ctx)),
                            Some(Token::Punct(',')),
                            Some(Token::Str(english)),
                            Some(Token::Delim(')') | Token::Punct(',')),
                        ) => {
                            out.contexts.insert((ctx.clone(), english.clone()));
                        }
                        _ => out.non_literals.push(NonLiteralCall {
                            file: file.to_string(),
                            line: call_line,
                            call: "tr_as".to_string(),
                            reason:
                                "context and text arguments must both be string literals in quotes"
                                    .to_string(),
                        }),
                    }
                }
            }
            "trf" => {
                if token_at(&tokens, i + 1) == Some(&Token::Punct('!')) {
                    if let Some(Token::Delim(open @ ('(' | '[' | '{'))) = token_at(&tokens, i + 2) {
                        let close = matching_close(*open);
                        match (token_at(&tokens, i + 3), token_at(&tokens, i + 4)) {
                            (Some(Token::Str(template)), Some(next))
                                if *next == Token::Punct(',') || *next == Token::Delim(close) =>
                            {
                                out.texts.insert(template.clone());
                            }
                            _ => out.non_literals.push(NonLiteralCall {
                                file: file.to_string(),
                                line: call_line,
                                call: "trf!".to_string(),
                                reason: "template argument must be a string literal in quotes"
                                    .to_string(),
                            }),
                        }
                    }
                }
            }
            "trn" => {
                if token_at(&tokens, i + 1) == Some(&Token::Punct('!')) {
                    if let Some(Token::Delim(open @ ('(' | '[' | '{'))) = token_at(&tokens, i + 2) {
                        let close = matching_close(*open);
                        match extract_trn_strings(&tokens, i + 3, *open, close) {
                            Some((singular, plural)) => {
                                out.plurals.insert(singular, plural);
                            }
                            None => out.non_literals.push(NonLiteralCall {
                                file: file.to_string(),
                                line: call_line,
                                call: "trn!".to_string(),
                                reason: "singular and plural arguments must both be string literals in quotes".to_string(),
                            }),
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
    tokens: &[LocatedToken],
    mut idx: usize,
    open: char,
    close: char,
) -> Option<(String, String)> {
    // Advance past `count_expr,` at top-level delimiter depth.
    let mut depth = 1usize;
    while idx < tokens.len() && depth > 0 {
        match &tokens[idx].token {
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

    let Some(Token::Str(singular)) = token_at(tokens, idx) else {
        return None;
    };
    if token_at(tokens, idx + 1) != Some(&Token::Punct(',')) {
        return None;
    }
    let Some(Token::Str(plural)) = token_at(tokens, idx + 2) else {
        return None;
    };
    match token_at(tokens, idx + 3) {
        Some(Token::Punct(',')) => {}
        Some(Token::Delim(c)) if *c == close => {}
        _ => return None,
    }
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
        let rel = path
            .strip_prefix(workspace_root)
            .unwrap_or(&path)
            .to_string_lossy()
            .replace('\\', "/");
        scan_source_for_file(&rel, &content, &mut keys);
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
