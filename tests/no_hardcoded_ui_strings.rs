//! UI copy lives in crates/locale. Inspect production Rust literals recursively,
//! skipping comments, test modules and explicitly supported input aliases.
/// String literals that legitimately contain non-ASCII characters. Kept short
/// and reviewed: language endonyms live in `i18n::Lang::endonym()` (not here),
/// symbols (● × ↑ ↓ ∞ …) are punctuation not Cyrillic, and the boolean spellings
/// are data-input aliases, not UI copy.
const WHITELIST: &[&str] = &["да", "нет", "是", "否"];

/// Return true if `text` (the inner content of a string literal) contains a
/// Cyrillic or Han character.
fn has_cyrillic_or_han(text: &str) -> bool {
    text.chars()
        .any(|c| matches!(c as u32, 0x0400..=0x052f | 0x3400..=0x4dbf | 0x4e00..=0x9fff))
}

/// A minimal scanner over a Rust source slice that skips `//` and `/*...*/`
/// comments, skips `#[cfg(test)]`-gated items (brace-matched), and yields every
/// double-quoted string literal that survives (escapes handled).
struct Scan {
    src: Vec<char>,
    i: usize,
}

impl Scan {
    fn new(src: &str) -> Self {
        Self {
            src: src.chars().collect(),
            i: 0,
        }
    }

    fn peek(&self) -> Option<char> {
        self.src.get(self.i).copied()
    }

    fn skip_line_comment(&mut self) {
        while self.peek().is_some() && self.peek() != Some('\n') {
            self.i += 1;
        }
    }

    fn skip_block_comment(&mut self) {
        // assumes current chars are `/*`; advances past the closing `*/`.
        self.i += 2;
        while self.i + 1 < self.src.len()
            && !(self.src[self.i] == '*' && self.src[self.i + 1] == '/')
        {
            self.i += 1;
        }
        self.i = (self.i + 2).min(self.src.len());
    }

    /// If positioned at a `#[cfg(test)]` attribute, skip it and the brace body
    /// of the item it annotates. Returns true when a block was skipped.
    fn try_skip_cfg_test(&mut self) -> bool {
        const ATTR: [char; 12] = ['#', '[', 'c', 'f', 'g', '(', 't', 'e', 's', 't', ')', ']'];
        if self.src[self.i..].starts_with(&ATTR) {
            self.i += ATTR.len();
            // Skip the annotated item's keyword/name/signature up to its body.
            // An item without a body (`mod x;`, `use ...;`, `static ... = ...;`)
            // ends at its `;`.
            while self.peek().is_some() && self.peek() != Some('{') && self.peek() != Some(';') {
                self.i += 1;
            }
            if self.peek() == Some(';') {
                self.i += 1;
                return true;
            }
            if self.peek() == Some('{') {
                self.skip_balanced_braces();
                return true;
            }
        }
        false
    }

    /// Skip the `{ ... }` whose opening brace is at the current position
    /// (counting nested braces, treating string literals as single tokens),
    /// leaving `self.i` just past the matching `}`.
    fn skip_balanced_braces(&mut self) {
        debug_assert_eq!(self.peek(), Some('{'));
        let mut depth = 0usize;
        loop {
            match self.peek() {
                Some('{') => depth += 1,
                Some('}') => {
                    depth -= 1;
                    if depth == 0 {
                        self.i += 1;
                        break;
                    }
                }
                Some('"') => self.skip_string_literal(),
                Some('r') if self.skip_raw_string() => continue,
                Some('\'') if self.skip_char_literal() => continue,
                Some('\\') => {
                    // Skip an escaped char (e.g. inside nothing here, but safe).
                    self.i += 2;
                    continue;
                }
                Some(_) => {}
                None => break,
            }
            self.i += 1;
        }
    }

    /// Skip a raw string literal (`r"..."`, `r#"..."#`) at `self.i`; false (and
    /// no movement) when the position is not the start of one.
    fn skip_raw_string(&mut self) -> bool {
        if self.i > 0 {
            let before = self.src[self.i - 1];
            if before.is_alphanumeric() || before == '_' {
                return false;
            }
        }
        let mut j = self.i + 1;
        let mut hashes = 0usize;
        while self.src.get(j) == Some(&'#') {
            hashes += 1;
            j += 1;
        }
        if self.src.get(j) != Some(&'"') {
            return false;
        }
        j += 1;
        while j < self.src.len() {
            if self.src[j] == '"' && (1..=hashes).all(|k| self.src.get(j + k) == Some(&'#')) {
                self.i = j + 1 + hashes;
                return true;
            }
            j += 1;
        }
        self.i = self.src.len();
        true
    }

    /// Skip a character literal (`'{'`, `'"'`, `'\\n'`) at `self.i`; false for a
    /// lifetime or anything else.
    fn skip_char_literal(&mut self) -> bool {
        match (
            self.src.get(self.i + 1),
            self.src.get(self.i + 2),
            self.src.get(self.i + 3),
        ) {
            (Some('\\'), Some(_), Some('\'')) => {
                self.i += 4;
                true
            }
            (Some(c), Some('\''), _) if *c != '\\' => {
                self.i += 3;
                true
            }
            _ => false,
        }
    }

    /// Skip a double-quoted string literal at `self.i` (open quote inclusive),
    /// leaving `self.i` just past the closing quote. Handles backslash escapes.
    fn skip_string_literal(&mut self) {
        if self.peek() != Some('"') {
            return;
        }
        self.i += 1;
        loop {
            match self.peek() {
                Some('\\') => self.i += 2,
                Some('"') => {
                    self.i += 1;
                    break;
                }
                Some(_) => self.i += 1,
                None => break,
            }
        }
    }
}

/// Collect all surviving string-literal contents (with escapes unescaped) from
/// production code (comments and `#[cfg(test)]` items removed by the scanner).
fn production_string_literals(src: &str) -> Vec<String> {
    let mut scan = Scan::new(src);
    let mut out = Vec::new();
    while scan.i < scan.src.len() {
        match scan.peek() {
            Some('/') if scan.src.get(scan.i + 1).copied() == Some('/') => {
                scan.skip_line_comment();
            }
            Some('/') if scan.src.get(scan.i + 1).copied() == Some('*') => {
                scan.skip_block_comment();
            }
            Some('#') if scan.src[scan.i..].starts_with(&['#', '[', 'c', 'f', 'g'][..]) => {
                if !scan.try_skip_cfg_test() {
                    scan.i += 1;
                }
            }
            Some('"') => {
                // Parse a string literal.
                scan.i += 1; // opening quote
                let mut content = String::new();
                loop {
                    match scan.peek() {
                        Some('\\') => {
                            // Keep escapes verbatim (we only detect raw Cyrillic or Han);
                            // push both chars so the literal is still well-formed.
                            content.push('\\');
                            scan.i += 1;
                            if let Some(c) = scan.peek() {
                                content.push(c);
                                scan.i += 1;
                            }
                        }
                        Some('"') => {
                            scan.i += 1; // closing quote
                            break;
                        }
                        Some(c) => {
                            content.push(c);
                            scan.i += 1;
                        }
                        None => break,
                    }
                }
                out.push(content);
            }
            Some(_) => scan.i += 1,
            None => break,
        }
    }
    out
}

fn assert_no_hardcoded_ui_strings(source: &str, path: &str) {
    let mut failures: Vec<String> = Vec::new();
    for literal in production_string_literals(source) {
        if !has_cyrillic_or_han(&literal) {
            continue;
        }
        if WHITELIST.contains(&literal.as_str()) {
            continue;
        }
        failures.push(literal);
    }
    assert!(
        failures.is_empty(),
        "{path}: production string literal(s) contain hardcoded Cyrillic or Han UI text: {failures:?} \
         (route them through the `Tr` dictionary in crates/locale/src/lib.rs)",
    );
}

#[test]
fn desktop_modules_have_no_hardcoded_cyrillic_or_han_ui_strings() {
    for directory in ["src/rune_ui", "src/app"] {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join(directory);
        let mut files = Vec::new();
        rust_files(&root, &mut files);
        assert!(
            files.iter().any(|path| path.ends_with("mod.rs")),
            "missing {root:?}"
        );
        for path in files {
            if path.ends_with("tests.rs") || path.starts_with(root.join("tests")) {
                continue;
            }
            let source = std::fs::read_to_string(&path).unwrap();
            assert_no_hardcoded_ui_strings(&source, &path.display().to_string());
        }
    }
}

/// Data-input aliases in the backend (boolean spellings, the legacy "Auto"
/// setting value) are not user-visible text.
const BACKEND_WHITELIST: &[&str] = &["да", "нет", "Авто", "авто"];

fn rust_files(dir: &std::path::Path, out: &mut Vec<std::path::PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            rust_files(&path, out);
        } else if path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
}

/// A9: the backend (`src/bff/**`) sends typed `BackendMsg` variants and the
/// application localizes them; a Russian literal in production backend code
/// would show Russian text in the English and Chinese interface.
#[test]
fn backend_has_no_hardcoded_cyrillic_or_han_strings() {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("crates/backend/src/bff");
    let mut files = Vec::new();
    rust_files(&root, &mut files);
    assert!(
        files.iter().any(|path| path.ends_with("mod.rs")),
        "the backend sources were not found under {root:?}: {files:?}"
    );
    let contract =
        std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("crates/contract/src/model.rs");
    assert!(
        contract.is_file(),
        "contract model was not found: {contract:?}"
    );
    rust_files(&contract.with_extension(""), &mut files);
    files.push(contract);
    let mut failures: Vec<String> = Vec::new();
    for path in files {
        let name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        // Wholly test-only modules (`#[cfg(test)] mod tests;`).
        if name == "tests.rs" || name == "live_tests.rs" {
            continue;
        }
        let Ok(source) = std::fs::read_to_string(&path) else {
            failures.push(format!("{}: unreadable", path.display()));
            continue;
        };
        for literal in production_string_literals(&source) {
            if has_cyrillic_or_han(&literal) && !BACKEND_WHITELIST.contains(&literal.as_str()) {
                failures.push(format!("{}: {literal:?}", path.display()));
            }
        }
    }
    assert!(
        failures.is_empty(),
        "hardcoded Cyrillic or Han in backend string literals (use a `BackendMsg` variant and \
         localize it in `i18n::backend_text`): {failures:#?}"
    );
}

#[test]
fn scanner_detects_cyrillic_and_han_ui_copy_but_accepts_boolean_aliases() {
    assert!(has_cyrillic_or_han("Сервер"));
    assert!(has_cyrillic_or_han("服务器"));
    assert!(!has_cyrillic_or_han("opc.tcp://host"));
    assert_no_hardcoded_ui_strings(r#""да" | "нет" | "是" | "否""#, "aliases");
}

/// The scanner itself: it must see production literals and skip test items.
#[test]
fn scanner_sees_production_literals_and_skips_test_items() {
    let src = r#"
        // "комментарий"
        const A: &str = "боевая строка";
        #[cfg(test)]
        mod tests { const B: &str = "тестовая строка"; }
        #[cfg(test)]
        mod live_tests;
        const C: &str = "after";
    "#;
    let literals = production_string_literals(src);
    assert_eq!(
        literals,
        vec!["боевая строка".to_string(), "after".to_string()]
    );
}

/// Braces and quotes inside raw strings and char literals of a test module
/// must not end the skipped block early.
#[test]
fn scanner_skips_test_modules_containing_raw_strings_and_char_literals() {
    let src = r##"
        #[cfg(test)]
        mod tests {
            const JSON: &str = r#"{ "k": "Авто" "#;
            fn f(c: char) -> bool { c == '{' || c == '"' || c == '}' }
            const D: &str = "тест";
        }
        const C: &str = "after";
    "##;
    assert_eq!(production_string_literals(src), vec!["after".to_string()]);
}
