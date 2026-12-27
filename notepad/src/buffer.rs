use std::fs;
use std::path::{Path, PathBuf};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SyntaxLang {
    Plain,
    Rust,
    Python,
    JavaScript,
    Json,
    Shell,
    C,
    Config,
    Markup,
    Markdown,
}

impl SyntaxLang {
    pub fn from_path(path: Option<&Path>) -> Self {
        let Some(p) = path else {
            return SyntaxLang::Plain;
        };
        let lower_name = p
            .file_name()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        let ext = p
            .extension()
            .and_then(|s| s.to_str())
            .map(|s| s.to_ascii_lowercase())
            .unwrap_or_default();
        match ext.as_str() {
            "rs" => SyntaxLang::Rust,
            "py" => SyntaxLang::Python,
            "js" | "jsx" | "ts" | "tsx" | "mjs" => SyntaxLang::JavaScript,
            "json" => SyntaxLang::Json,
            "sh" | "bash" | "zsh" | "fish" => SyntaxLang::Shell,
            "c" | "h" | "cpp" | "hpp" | "cc" | "go" | "java" | "kt" => SyntaxLang::C,
            "toml" | "yaml" | "yml" | "ini" | "conf" | "cfg" | "desktop" | "service" | "env" => {
                SyntaxLang::Config
            }
            "html" | "htm" | "xml" | "svg" | "css" | "scss" => SyntaxLang::Markup,
            "md" | "markdown" => SyntaxLang::Markdown,
            _ if matches!(lower_name.as_str(), "makefile" | "dockerfile" | ".bashrc" | ".profile") => {
                SyntaxLang::Shell
            }
            _ => SyntaxLang::Plain,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            SyntaxLang::Plain => "Plain Text",
            SyntaxLang::Rust => "Rust",
            SyntaxLang::Python => "Python",
            SyntaxLang::JavaScript => "JS / TS",
            SyntaxLang::Json => "JSON",
            SyntaxLang::Shell => "Shell",
            SyntaxLang::C => "C / C++",
            SyntaxLang::Config => "Config",
            SyntaxLang::Markup => "HTML / XML",
            SyntaxLang::Markdown => "Markdown",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TokenKind {
    Normal,
    Keyword,
    String,
    Comment,
    Number,
    Type,
    Punct,
}

impl TokenKind {
    pub fn color(self, accent_primary: u32, is_light: bool) -> u32 {
        if is_light {
            let dark_kw = {
                let r = (((accent_primary >> 16) & 0xFF) * 62) / 100;
                let g = (((accent_primary >> 8) & 0xFF) * 62) / 100;
                let b = ((accent_primary & 0xFF) * 62) / 100;
                (r << 16) | (g << 8) | b
            };
            match self {
                TokenKind::Normal => 0x1D1D20,
                TokenKind::Keyword => dark_kw,
                TokenKind::String => 0x1E662B,
                TokenKind::Comment => 0x5E5D61,
                TokenKind::Number => 0x7A5200,
                TokenKind::Type => 0x722A8C,
                TokenKind::Punct => 0x57555D,
            }
        } else {
            match self {
                TokenKind::Normal => 0xECECF0,
                TokenKind::Keyword => accent_primary,
                TokenKind::String => 0x8FF0A4,
                TokenKind::Comment => 0x9A9996,
                TokenKind::Number => 0xF8E45C,
                TokenKind::Type => 0xDCBAEF,
                TokenKind::Punct => 0xC0BFBC,
            }
        }
    }
}

fn is_keyword(word: &str, lang: SyntaxLang) -> bool {
    match lang {
        SyntaxLang::Rust => matches!(
            word,
            "fn" | "let"
                | "mut"
                | "pub"
                | "struct"
                | "enum"
                | "impl"
                | "trait"
                | "for"
                | "while"
                | "loop"
                | "if"
                | "else"
                | "match"
                | "return"
                | "use"
                | "mod"
                | "crate"
                | "self"
                | "Self"
                | "const"
                | "static"
                | "async"
                | "await"
                | "move"
                | "where"
                | "type"
                | "unsafe"
                | "true"
                | "false"
        ),
        SyntaxLang::Python => matches!(
            word,
            "def" | "class"
                | "import"
                | "from"
                | "as"
                | "if"
                | "elif"
                | "else"
                | "for"
                | "while"
                | "return"
                | "yield"
                | "with"
                | "try"
                | "except"
                | "finally"
                | "pass"
                | "break"
                | "continue"
                | "in"
                | "is"
                | "not"
                | "and"
                | "or"
                | "lambda"
                | "True"
                | "False"
                | "None"
                | "async"
                | "await"
        ),
        SyntaxLang::JavaScript => matches!(
            word,
            "function"
                | "const"
                | "let"
                | "var"
                | "if"
                | "else"
                | "for"
                | "while"
                | "return"
                | "import"
                | "export"
                | "from"
                | "default"
                | "class"
                | "extends"
                | "new"
                | "try"
                | "catch"
                | "throw"
                | "async"
                | "await"
                | "true"
                | "false"
                | "null"
                | "undefined"
                | "type"
                | "interface"
        ),
        SyntaxLang::Json => matches!(word, "true" | "false" | "null"),
        SyntaxLang::Shell => matches!(
            word,
            "if" | "then"
                | "else"
                | "elif"
                | "fi"
                | "for"
                | "do"
                | "done"
                | "while"
                | "case"
                | "esac"
                | "in"
                | "function"
                | "local"
                | "export"
                | "return"
                | "exit"
                | "set"
                | "echo"
                | "true"
                | "false"
        ),
        SyntaxLang::C => matches!(
            word,
            "if" | "else"
                | "for"
                | "while"
                | "do"
                | "switch"
                | "case"
                | "break"
                | "continue"
                | "return"
                | "struct"
                | "enum"
                | "typedef"
                | "const"
                | "static"
                | "void"
                | "int"
                | "char"
                | "float"
                | "double"
                | "bool"
                | "true"
                | "false"
                | "null"
                | "nullptr"
                | "class"
                | "public"
                | "private"
                | "func"
                | "package"
                | "import"
                | "include"
        ),
        SyntaxLang::Config => matches!(word, "true" | "false" | "yes" | "no" | "on" | "off"),
        SyntaxLang::Plain | SyntaxLang::Markup | SyntaxLang::Markdown => false,
    }
}

/// Tokenizes one line into `(start_char_col, end_char_col, TokenKind)` spans.
pub fn tokenize_line(line: &str, lang: SyntaxLang) -> Vec<(usize, usize, TokenKind)> {
    let chars: Vec<char> = line.chars().collect();
    let n = chars.len();
    if n == 0 || lang == SyntaxLang::Plain {
        return if n == 0 {
            Vec::new()
        } else {
            vec![(0, n, TokenKind::Normal)]
        };
    }

    if lang == SyntaxLang::Markdown {
        if chars.first() == Some(&'#') {
            return vec![(0, n, TokenKind::Keyword)];
        }
        if chars.starts_with(&['`', '`', '`']) || chars.first() == Some(&'>') {
            return vec![(0, n, TokenKind::Comment)];
        }
    }

    let mut out = Vec::new();
    let mut i = 0usize;
    while i < n {
        let ch = chars[i];
        // Line comments
        if (matches!(lang, SyntaxLang::Rust | SyntaxLang::JavaScript | SyntaxLang::C)
            && ch == '/'
            && i + 1 < n
            && chars[i + 1] == '/')
            || (matches!(lang, SyntaxLang::Python | SyntaxLang::Shell | SyntaxLang::Config)
                && ch == '#')
        {
            out.push((i, n, TokenKind::Comment));
            break;
        }
        // Quoted strings
        if ch == '"' || ch == '\'' || (ch == '`' && lang == SyntaxLang::JavaScript) {
            let quote = ch;
            let start = i;
            i += 1;
            while i < n {
                if chars[i] == '\\' && i + 1 < n {
                    i += 2;
                    continue;
                }
                if chars[i] == quote {
                    i += 1;
                    break;
                }
                i += 1;
            }
            out.push((start, i, TokenKind::String));
            continue;
        }
        // Numbers
        if ch.is_ascii_digit() {
            let start = i;
            i += 1;
            while i < n && (chars[i].is_ascii_alphanumeric() || chars[i] == '.' || chars[i] == '_') {
                i += 1;
            }
            out.push((start, i, TokenKind::Number));
            continue;
        }
        // Identifiers / Keywords / Types
        if ch.is_ascii_alphabetic() || ch == '_' {
            let start = i;
            i += 1;
            while i < n && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            let kind = if is_keyword(&word, lang) {
                TokenKind::Keyword
            } else if word.starts_with(|c: char| c.is_ascii_uppercase()) && word.len() > 1 {
                TokenKind::Type
            } else {
                TokenKind::Normal
            };
            out.push((start, i, kind));
            continue;
        }
        // Markup tags
        if lang == SyntaxLang::Markup && (ch == '<' || ch == '>') {
            out.push((i, i + 1, TokenKind::Keyword));
            i += 1;
            continue;
        }
        // Punctuation vs whitespace
        let start = i;
        let is_punct = !ch.is_whitespace();
        i += 1;
        while i < n
            && !chars[i].is_ascii_alphanumeric()
            && chars[i] != '_'
            && chars[i] != '"'
            && chars[i] != '\''
            && chars[i] != '#'
            && chars[i] != '/'
            && !(lang == SyntaxLang::JavaScript && chars[i] == '`')
        {
            if lang == SyntaxLang::Markup && (chars[i] == '<' || chars[i] == '>') {
                break;
            }
            i += 1;
        }
        out.push((start, i, if is_punct { TokenKind::Punct } else { TokenKind::Normal }));
    }
    out
}

#[derive(Clone)]
struct UndoSnap {
    lines: Vec<String>,
    cursor: (usize, usize),
    dirty: bool,
    bytes: usize,
}

pub struct TextBuffer {
    pub path: Option<PathBuf>,
    pub lines: Vec<String>,
    pub cursor: (usize, usize),
    pub anchor: Option<(usize, usize)>,
    pub dirty: bool,
    pub lang: SyntaxLang,
    pub scroll_line: usize,
    pub scroll_col: usize,
    undo: Vec<UndoSnap>,
    redo: Vec<UndoSnap>,
    newline: &'static str,
}

fn char_to_byte(s: &str, col: usize) -> usize {
    s.char_indices()
        .nth(col)
        .map(|(b, _)| b)
        .unwrap_or(s.len())
}

impl TextBuffer {
    pub const MAX_MATCHES: usize = 250_000;

    pub fn new_empty() -> Self {
        Self {
            path: None,
            lines: vec![String::new()],
            cursor: (0, 0),
            anchor: None,
            dirty: false,
            lang: SyntaxLang::Plain,
            scroll_line: 0,
            scroll_col: 0,
            undo: Vec::new(),
            redo: Vec::new(),
            newline: "\n",
        }
    }

    pub fn from_file(path: PathBuf) -> Result<Self, String> {
        let lang = SyntaxLang::from_path(Some(&path));
        if matches!(path.try_exists(), Ok(false)) {
            return Ok(Self {
                path: Some(path),
                lang,
                ..Self::new_empty()
            });
        }
        let bytes = rustx_common::shell_files::read_regular(&path, 32 * 1024 * 1024)
            .map_err(|e| format!("Failed to open {}: {}", path.display(), e))?;
        let raw = String::from_utf8(bytes).map_err(|_| "File is not UTF-8".to_string())?;
        if raw.matches('\n').count() >= 1_000_000 {
            return Err("File exceeds one million lines".into());
        }
        let newline = if raw.contains("\r\n") && raw.split_inclusive('\n').all(|s| !s.ends_with('\n') || s.ends_with("\r\n")) {
            "\r\n"
        } else {
            "\n"
        };
        Ok(Self {
            path: Some(path),
            lines: raw.split(newline).map(str::to_owned).collect(),
            newline,
            lang,
            ..Self::new_empty()
        })
    }

    pub fn save(&mut self) -> Result<(), String> {
        let Some(ref path) = self.path else {
            return Err("No file path assigned".to_string());
        };
        self.save_as(path.clone())
    }

    /// Saves the buffer to `path`. If `path` is a symbolic link, this
    /// intentionally resolves and writes through to the link target via
    /// `fs::canonicalize` so editing a symlinked file preserves the link.
    pub fn save_as(&mut self, path: PathBuf) -> Result<(), String> {
        use std::io::{BufWriter, Write};
        let dest = if path.is_symlink() {
            fs::canonicalize(&path).map_err(|e| format!("Save failed: {e}"))?
        } else {
            path.clone()
        };
        rustx_common::shell_files::save_document(&dest, |file| {
            let mut out = BufWriter::new(file);
            for (i, line) in self.lines.iter().enumerate() {
                if i > 0 {
                    out.write_all(self.newline.as_bytes())?;
                }
                out.write_all(line.as_bytes())?;
            }
            out.flush()
        }).map_err(|e| format!("Save failed: {e}"))?;
        self.lang = SyntaxLang::from_path(Some(&path));
        self.path = Some(path);
        self.dirty = false;
        for snap in self.undo.iter_mut().chain(&mut self.redo) {
            snap.dirty = true;
        }
        Ok(())
    }

    pub fn title(&self) -> String {
        self.path
            .as_ref()
            .and_then(|p| p.file_name())
            .and_then(|n| n.to_str())
            .unwrap_or("Untitled")
            .to_string()
    }

    #[inline]
    pub fn line_len(&self, line: usize) -> usize {
        self.lines.get(line).map(|l| l.chars().count()).unwrap_or(0)
    }

    pub fn clamp_pos(&self, pos: (usize, usize)) -> (usize, usize) {
        let l = pos.0.min(self.lines.len().saturating_sub(1));
        let c = pos.1.min(self.line_len(l));
        (l, c)
    }

    fn snapshot(&self) -> UndoSnap {
        UndoSnap {
            lines: self.lines.clone(),
            cursor: self.cursor,
            dirty: self.dirty,
            bytes: self.lines.iter().map(|l| l.len() + size_of::<String>()).sum(),
        }
    }

    fn push_undo(&mut self) {
        self.redo.clear();
        self.undo.push(self.snapshot());
        while self.undo.len() > 1 && (self.undo.len() > 200
            || self.undo.iter().map(|s| s.bytes).sum::<usize>() > 64 * 1024 * 1024)
        {
            self.undo.remove(0);
        }
    }

    pub fn undo(&mut self) -> bool {
        let Some(snap) = self.undo.pop() else {
            return false;
        };
        self.redo.push(self.snapshot());
        self.lines = snap.lines;
        self.cursor = self.clamp_pos(snap.cursor);
        self.anchor = None;
        self.dirty = snap.dirty;
        true
    }

    pub fn redo(&mut self) -> bool {
        let Some(snap) = self.redo.pop() else {
            return false;
        };
        self.undo.push(self.snapshot());
        self.lines = snap.lines;
        self.cursor = self.clamp_pos(snap.cursor);
        self.anchor = None;
        self.dirty = snap.dirty;
        true
    }

    pub fn selection_range(&self) -> Option<((usize, usize), (usize, usize))> {
        let a = self.anchor?;
        let b = self.cursor;
        if a == b {
            None
        } else if a < b {
            Some((a, b))
        } else {
            Some((b, a))
        }
    }

    pub fn selected_text(&self) -> String {
        let Some(((l0, c0), (l1, c1))) = self.selection_range() else {
            return String::new();
        };
        if l0 == l1 {
            let line = &self.lines[l0];
            let b0 = char_to_byte(line, c0);
            let b1 = char_to_byte(line, c1);
            return line[b0..b1].to_string();
        }
        let mut out = String::new();
        let first = &self.lines[l0];
        out.push_str(&first[char_to_byte(first, c0)..]);
        for l in (l0 + 1)..l1 {
            out.push('\n');
            out.push_str(&self.lines[l]);
        }
        let last = &self.lines[l1];
        out.push('\n');
        out.push_str(&last[..char_to_byte(last, c1)]);
        out
    }

    fn delete_selection_raw(&mut self) -> bool {
        let Some(((l0, c0), (l1, c1))) = self.selection_range() else {
            return false;
        };
        if l0 == l1 {
            let b0 = char_to_byte(&self.lines[l0], c0);
            let b1 = char_to_byte(&self.lines[l0], c1);
            self.lines[l0].replace_range(b0..b1, "");
        } else {
            let head = self.lines[l0][..char_to_byte(&self.lines[l0], c0)].to_string();
            let tail = self.lines[l1][char_to_byte(&self.lines[l1], c1)..].to_string();
            self.lines[l0] = format!("{}{}", head, tail);
            self.lines.drain((l0 + 1)..=l1);
        }
        self.cursor = (l0, c0);
        self.anchor = None;
        self.dirty = true;
        true
    }

    pub fn delete_selection(&mut self) -> bool {
        if self.selection_range().is_none() {
            return false;
        }
        self.push_undo();
        self.delete_selection_raw()
    }

    pub fn insert_char(&mut self, ch: char) {
        self.push_undo();
        self.delete_selection_raw();
        let (l, c) = self.cursor;
        let b = char_to_byte(&self.lines[l], c);
        self.lines[l].insert(b, ch);
        self.cursor = (l, c + 1);
        self.dirty = true;
    }

    pub fn insert_text(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        self.push_undo();
        self.delete_selection_raw();
        let clean = text.replace("\r\n", "\n").replace('\r', "\n");
        let (l, c) = self.cursor;
        let b = char_to_byte(&self.lines[l], c);
        if let Some((first, rest)) = clean.split_once('\n') {
            let tail = self.lines[l].split_off(b);
            self.lines[l].push_str(first);
            let before = self.lines.len();
            self.lines.splice(l + 1..l + 1, rest.split('\n').map(str::to_owned));
            let last = l + (self.lines.len() - before);
            self.cursor = (last, self.line_len(last));
            self.lines[last].push_str(&tail);
        } else {
            self.lines[l].insert_str(b, &clean);
            self.cursor = (l, c + clean.chars().count());
        }
        self.dirty = true;
    }

    pub fn insert_newline(&mut self) {
        self.push_undo();
        self.delete_selection_raw();
        let (l, c) = self.cursor;
        let indent: String = self.lines[l]
            .chars()
            .take(c)
            .take_while(|&ch| ch == ' ' || ch == '\t')
            .collect();
        let b = char_to_byte(&self.lines[l], c);
        let tail = self.lines[l].split_off(b);
        let indent_len = indent.chars().count();
        self.lines.insert(l + 1, format!("{}{}", indent, tail));
        self.cursor = (l + 1, indent_len);
        self.dirty = true;
    }

    pub fn insert_tab(&mut self) {
        self.insert_text("    ");
    }

    pub fn backspace(&mut self) {
        if self.selection_range().is_some() {
            self.delete_selection();
            return;
        }
        let (l, c) = self.cursor;
        if l == 0 && c == 0 {
            return;
        }
        self.push_undo();
        if c > 0 {
            let b0 = char_to_byte(&self.lines[l], c - 1);
            let b1 = char_to_byte(&self.lines[l], c);
            self.lines[l].replace_range(b0..b1, "");
            self.cursor = (l, c - 1);
        } else {
            let tail = self.lines.remove(l);
            let prev_len = self.line_len(l - 1);
            self.lines[l - 1].push_str(&tail);
            self.cursor = (l - 1, prev_len);
        }
        self.dirty = true;
    }

    pub fn delete_forward(&mut self) {
        if self.selection_range().is_some() {
            self.delete_selection();
            return;
        }
        let (l, c) = self.cursor;
        let len = self.line_len(l);
        if c == len && l + 1 >= self.lines.len() {
            return;
        }
        self.push_undo();
        if c < len {
            let b0 = char_to_byte(&self.lines[l], c);
            let b1 = char_to_byte(&self.lines[l], c + 1);
            self.lines[l].replace_range(b0..b1, "");
        } else {
            let next = self.lines.remove(l + 1);
            self.lines[l].push_str(&next);
        }
        self.dirty = true;
    }

    fn update_anchor(&mut self, keep_sel: bool) {
        if keep_sel {
            if self.anchor.is_none() {
                self.anchor = Some(self.cursor);
            }
        } else {
            self.anchor = None;
        }
    }

    pub fn move_left(&mut self, keep_sel: bool) {
        self.update_anchor(keep_sel);
        let (l, c) = self.cursor;
        if c > 0 {
            self.cursor = (l, c - 1);
        } else if l > 0 {
            self.cursor = (l - 1, self.line_len(l - 1));
        }
    }

    pub fn move_right(&mut self, keep_sel: bool) {
        self.update_anchor(keep_sel);
        let (l, c) = self.cursor;
        if c < self.line_len(l) {
            self.cursor = (l, c + 1);
        } else if l + 1 < self.lines.len() {
            self.cursor = (l + 1, 0);
        }
    }

    pub fn move_up(&mut self, keep_sel: bool) {
        self.update_anchor(keep_sel);
        let (l, c) = self.cursor;
        if l > 0 {
            self.cursor = (l - 1, c.min(self.line_len(l - 1)));
        } else {
            self.cursor = (0, 0);
        }
    }

    pub fn move_down(&mut self, keep_sel: bool) {
        self.update_anchor(keep_sel);
        let (l, c) = self.cursor;
        if l + 1 < self.lines.len() {
            self.cursor = (l + 1, c.min(self.line_len(l + 1)));
        } else {
            self.cursor = (l, self.line_len(l));
        }
    }

    pub fn move_home(&mut self, keep_sel: bool) {
        self.update_anchor(keep_sel);
        self.cursor.1 = 0;
    }

    pub fn move_end(&mut self, keep_sel: bool) {
        self.update_anchor(keep_sel);
        self.cursor.1 = self.line_len(self.cursor.0);
    }

    pub fn select_all(&mut self) {
        self.anchor = Some((0, 0));
        let last_l = self.lines.len().saturating_sub(1);
        self.cursor = (last_l, self.line_len(last_l));
    }

    pub fn select_word_at(&mut self, line: usize, col: usize) {
        let Some(s) = self.lines.get(line) else {
            return;
        };
        let chars: Vec<char> = s.chars().collect();
        if chars.is_empty() {
            self.cursor = (line, 0);
            self.anchor = None;
            return;
        }
        let idx = col.min(chars.len().saturating_sub(1));
        let is_word = |c: char| c.is_alphanumeric() || c == '_';
        if !is_word(chars[idx]) {
            self.anchor = Some((line, idx));
            self.cursor = (line, (idx + 1).min(chars.len()));
            return;
        }
        let mut start = idx;
        while start > 0 && is_word(chars[start - 1]) {
            start -= 1;
        }
        let mut end = idx + 1;
        while end < chars.len() && is_word(chars[end]) {
            end += 1;
        }
        self.anchor = Some((line, start));
        self.cursor = (line, end);
    }

    pub fn find_all(&self, query: &str, case_sensitive: bool) -> Vec<(usize, usize, usize)> {
        if query.is_empty() {
            return Vec::new();
        }
        let q = if case_sensitive {
            query.to_string()
        } else {
            query.to_lowercase()
        };
        let mut hits = Vec::new();
        for (l_idx, line) in self.lines.iter().enumerate() {
            let lower;
            let hay = if case_sensitive { line } else {
                lower = line.to_lowercase();
                &lower
            };
            // A lowercase character may expand (e.g. İ). Advance through original
            // character boundaries once, ignoring partial matches inside expansions.
            let mut boundaries = line.chars().map(|c| {
                if case_sensitive { c.len_utf8() } else { c.to_lowercase().map(char::len_utf8).sum() }
            });
            let (mut byte, mut col) = (0, 0);
            for (start, _) in hay.match_indices(&q) {
                let mut span = [0; 2];
                let mut valid = true;
                for (i, target) in [start, start + q.len()].into_iter().enumerate() {
                    while byte < target {
                        let Some(len) = boundaries.next() else { break };
                        byte += len;
                        col += 1;
                    }
                    valid &= byte == target;
                    span[i] = col;
                }
                if valid {
                    hits.push((l_idx, span[0], span[1] - span[0]));
                    if hits.len() > Self::MAX_MATCHES { return hits; }
                }
            }
        }
        hits
    }

    pub fn replace_current_or_next(&mut self, query: &str, repl: &str) -> bool {
        if query.is_empty() {
            return false;
        }
        if self.selected_text().to_lowercase() == query.to_lowercase() {
            if repl.is_empty() { self.delete_selection(); } else { self.insert_text(repl); }
            return true;
        }
        let hits = self.find_all(query, false);
        if hits.is_empty() {
            return false;
        }
        let target = hits
            .iter()
            .find(|&&(l, c, _)| (l, c) >= self.cursor)
            .unwrap_or(&hits[0]);
        self.anchor = Some((target.0, target.1));
        self.cursor = (target.0, target.1 + target.2);
        if repl.is_empty() { self.delete_selection(); } else { self.insert_text(repl); }
        true
    }

    pub fn replace_all(&mut self, query: &str, repl: &str) -> Result<usize, &'static str> {
        let hits = self.find_all(query, false);
        if hits.is_empty() {
            return Ok(0);
        }
        if hits.len() > Self::MAX_MATCHES {
            return Err("Too many matches to replace at once; narrow the search");
        }
        if repl.len().saturating_mul(hits.len()) > 32 * 1024 * 1024 {
            return Err("Replacement text exceeds 32 MiB");
        }
        self.push_undo();
        for group in hits.chunk_by(|a, b| a.0 == b.0) {
            let line = &mut self.lines[group[0].0];
            let mut chars = line.chars();
            let mut output = String::with_capacity(line.len());
            let mut col = 0;
            for &(_, start, len) in group {
                output.extend(chars.by_ref().take(start - col));
                chars.nth(len - 1);
                output.push_str(repl);
                col = start + len;
            }
            output.push_str(chars.as_str());
            *line = output;
        }
        self.anchor = None;
        self.cursor = self.clamp_pos(self.cursor);
        self.dirty = true;
        Ok(hits.len())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn save_preserves_crlf_and_undo_tracks_save_point() {
        let path = std::env::temp_dir().join(format!("notepad-test-{}", std::process::id()));
        fs::File::create_new(&path).unwrap();
        fs::write(&path, "one\r\ntwo\r\n").unwrap();
        let mut b = TextBuffer::from_file(path.clone()).unwrap();
        b.insert_char('1');
        assert!(b.save_as(path.join("child")).is_err());
        assert_eq!(b.path.as_ref(), Some(&path));
        assert!(b.dirty);
        b.save().unwrap();
        assert_eq!(fs::read_to_string(&path).unwrap(), "1one\r\ntwo\r\n");
        assert!(b.undo() && b.dirty);
        assert!(b.redo() && !b.dirty);
        fs::remove_file(path).unwrap();
    }

    #[test]
    fn unicode_search_uses_original_columns_and_empty_replacement_deletes() {
        let mut b = TextBuffer::new_empty();
        b.insert_text("İé xyz");
        assert_eq!(b.find_all("É", false), vec![(0, 1, 1)]);
        assert_eq!(b.find_all("i\u{307}", false), vec![(0, 0, 1)]);
        assert!(b.replace_current_or_next("É", ""));
        assert_eq!(b.lines, ["İ xyz"]);
    }

    #[test]
    fn edit_indent_undo_redo_work() {
        let mut buf = TextBuffer::new_empty();
        buf.insert_text("    let x = 42;");
        buf.insert_newline();
        assert_eq!(buf.lines, vec!["    let x = 42;", "    "]);
        assert_eq!(buf.cursor, (1, 4));
        buf.insert_char('y');
        assert_eq!(buf.lines[1], "    y");
        assert!(buf.undo());
        assert_eq!(buf.lines[1], "    ");
        assert!(buf.redo());
        assert_eq!(buf.lines[1], "    y");
    }

    #[test]
    fn find_and_replace_all_works() {
        let mut buf = TextBuffer::new_empty();
        buf.insert_text("foo bar foo\nbaz FOO");
        let hits = buf.find_all("foo", false);
        assert_eq!(hits.len(), 3);
        let replaced = buf.replace_all("foo", "qux").unwrap();
        assert_eq!(replaced, 3);
        assert_eq!(buf.lines, vec!["qux bar qux", "baz qux"]);
        assert_eq!(buf.replace_all("qux", "").unwrap(), 3);
        assert_eq!(buf.lines, [" bar ", "baz "]);
    }

    #[test]
    fn paste_into_the_middle_keeps_the_suffix_and_cursor() {
        let mut buf = TextBuffer::new_empty();
        buf.insert_text("ab\nlast");
        buf.cursor = (0, 1);
        buf.insert_text("α\r\nβ\nγ");
        assert_eq!(buf.lines, ["aα", "β", "γb", "last"]);
        assert_eq!(buf.cursor, (2, 1));
        assert!(buf.undo());
        assert_eq!(buf.lines, ["ab", "last"]);
    }

    #[test]
    fn tokenizer_highlights_rust_keywords_strings_and_comments() {
        let spans = tokenize_line("let s = \"hi\"; // note", SyntaxLang::Rust);
        assert!(spans.iter().any(|&(_, _, k)| k == TokenKind::Keyword));
        assert!(spans.iter().any(|&(_, _, k)| k == TokenKind::String));
        assert!(spans.iter().any(|&(_, _, k)| k == TokenKind::Comment));
    }

    #[test]
    fn tokenizer_handles_hash_and_division_without_hanging() {
        let rust_spans = tokenize_line("#[inline] let x = a / b; // ok", SyntaxLang::Rust);
        assert!(rust_spans.iter().any(|&(_, _, k)| k == TokenKind::Keyword));
        assert!(rust_spans.iter().any(|&(_, _, k)| k == TokenKind::Punct));
        assert!(rust_spans.iter().any(|&(_, _, k)| k == TokenKind::Comment));

        let c_spans = tokenize_line("#include <stdio.h>", SyntaxLang::C);
        assert!(c_spans.iter().any(|&(_, _, k)| k == TokenKind::Punct));
    }
}
