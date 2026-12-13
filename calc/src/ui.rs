use crate::engine::{close_open_parens, eval_expr, eval_forgiving, format_number, AngleMode, CalcEnv};
use rustx_common::app::draw_btn;
use rustx_common::gfx::{FontCache, ScaledCanvas};
use rustx_common::theme::AccentPalette;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

pub const BASIC_W: u32 = 340;
pub const BASIC_H: u32 = 480;
pub const SCI_W: u32 = 580;
pub const SCI_H: u32 = 480;

pub const PAD: i32 = 12;
pub const TOP_H: i32 = 42;
pub const GAP: i32 = 6;
pub const GROUP_GAP: i32 = 10;
const MAX_HISTORY: usize = 50;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum CalcMode {
    Basic,
    Scientific,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum HoverZone {
    None,
    ModeTab(CalcMode),
    HistoryBtn,
    CopyBtn,
    AngleBtn,
    SecondBtn,
    MemBtn(usize),
    SciKey(usize),
    BasicKey(usize),
    HistRow(usize),
    HistClear,
    HistClose,
}

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq, Eq)]
pub struct HistoryEntry {
    pub expr: String,
    pub result: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum BasicKind {
    Utility,
    Digit,
    Operator,
    Equals,
}

struct BasicKeySpec {
    label: &'static str,
    kind: BasicKind,
}

const BASIC_KEYS: [BasicKeySpec; 20] = [
    BasicKeySpec { label: "C", kind: BasicKind::Utility },
    BasicKeySpec { label: "⌫", kind: BasicKind::Utility },
    BasicKeySpec { label: "%", kind: BasicKind::Utility },
    BasicKeySpec { label: "÷", kind: BasicKind::Operator },
    BasicKeySpec { label: "7", kind: BasicKind::Digit },
    BasicKeySpec { label: "8", kind: BasicKind::Digit },
    BasicKeySpec { label: "9", kind: BasicKind::Digit },
    BasicKeySpec { label: "×", kind: BasicKind::Operator },
    BasicKeySpec { label: "4", kind: BasicKind::Digit },
    BasicKeySpec { label: "5", kind: BasicKind::Digit },
    BasicKeySpec { label: "6", kind: BasicKind::Digit },
    BasicKeySpec { label: "−", kind: BasicKind::Operator },
    BasicKeySpec { label: "1", kind: BasicKind::Digit },
    BasicKeySpec { label: "2", kind: BasicKind::Digit },
    BasicKeySpec { label: "3", kind: BasicKind::Digit },
    BasicKeySpec { label: "+", kind: BasicKind::Operator },
    BasicKeySpec { label: "±", kind: BasicKind::Digit },
    BasicKeySpec { label: "0", kind: BasicKind::Digit },
    BasicKeySpec { label: ".", kind: BasicKind::Digit },
    BasicKeySpec { label: "=", kind: BasicKind::Equals },
];

const SCI_KEYS_PRIMARY: [&str; 15] = [
    "(", ")", "1/x",
    "sin", "cos", "tan",
    "x²", "xʸ", "√",
    "ln", "log", "n!",
    "π", "e", "|x|",
];

const SCI_KEYS_SECOND: [&str; 15] = [
    "(", ")", "mod",
    "sin⁻¹", "cos⁻¹", "tan⁻¹",
    "x³", "10ˣ", "³√",
    "eˣ", "log₂", "n!",
    "π", "e", "ans",
];

const MEM_LABELS: [&str; 4] = ["MC", "MR", "M+", "M−"];

pub struct CalcApp {
    pub mode: CalcMode,
    pub env: CalcEnv,
    pub expr: String,
    pub prev_line: String,
    pub live_preview: Option<String>,
    pub last_error: Option<String>,
    pub just_evaluated: bool,
    pub second_fn: bool,
    pub show_history: bool,
    pub hist_scroll: usize,
    pub history: Vec<HistoryEntry>,
    pub hover: HoverZone,
    pub pressed: Option<HoverZone>,
    pub copied_until: Option<Instant>,
}

fn history_path() -> PathBuf {
    let home = std::env::var("HOME").unwrap_or_else(|_| "/tmp".into());
    PathBuf::from(home).join(".config/rustx-calc/history.json")
}

pub fn load_history() -> Vec<HistoryEntry> {
    fs::read_to_string(history_path())
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default()
}

pub fn save_history(items: &[HistoryEntry]) {
    let p = history_path();
    if let Some(dir) = p.parent() {
        let _ = fs::create_dir_all(dir);
    }
    if let Ok(json) = serde_json::to_string_pretty(items) {
        let _ = fs::write(p, json);
    }
}

impl Default for CalcApp {
    fn default() -> Self {
        Self::new(AngleMode::Deg)
    }
}

impl CalcApp {
    pub fn new(angle: AngleMode) -> Self {
        let mut env = CalcEnv::default();
        env.angle = angle;
        Self {
            mode: CalcMode::Basic,
            env,
            expr: String::new(),
            prev_line: String::new(),
            live_preview: None,
            last_error: None,
            just_evaluated: false,
            second_fn: false,
            show_history: false,
            hist_scroll: 0,
            history: load_history(),
            hover: HoverZone::None,
            pressed: None,
            copied_until: None,
        }
    }

    pub fn display_value(&self) -> String {
        if self.expr.is_empty() {
            "0".into()
        } else {
            format_display_expr(&self.expr)
        }
    }

    pub fn copy_text(&self) -> String {
        if self.just_evaluated && !self.expr.is_empty() {
            return self.expr.clone();
        }
        if let Some(ref preview) = self.live_preview {
            return preview.clone();
        }
        if self.expr.is_empty() {
            "0".into()
        } else {
            self.expr.clone()
        }
    }

    pub fn mark_copied(&mut self) {
        self.copied_until = Some(Instant::now() + Duration::from_millis(1400));
    }

    pub fn clear_expired_copied(&mut self) -> bool {
        if let Some(until) = self.copied_until {
            if Instant::now() >= until {
                self.copied_until = None;
                return true;
            }
        }
        false
    }

    pub fn update_preview(&mut self) {
        self.last_error = None;
        if self.just_evaluated || self.expr.trim().is_empty() {
            self.live_preview = None;
            return;
        }
        let Ok((val, _)) = eval_forgiving(&self.expr, &mut self.env) else {
            self.live_preview = None;
            return;
        };
        let formatted = format_number(val, self.env.format);
        let disp = format_display_expr(&self.expr);
        if formatted == disp || formatted == self.expr {
            self.live_preview = None;
        } else {
            self.live_preview = Some(formatted);
        }
    }

    pub fn clear_all(&mut self) {
        self.expr.clear();
        self.prev_line.clear();
        self.live_preview = None;
        self.last_error = None;
        self.just_evaluated = false;
    }

    pub fn push_digit(&mut self, ch: char) {
        self.last_error = None;
        if self.just_evaluated {
            self.expr.clear();
            self.just_evaluated = false;
        }
        let seg = trailing_number_segment(&self.expr);
        if ch == '.' {
            if seg.contains('.') {
                return;
            }
            if seg.is_empty() {
                if self.expr.ends_with(')') || self.expr.ends_with('%') || self.expr.ends_with('!') {
                    self.expr.push_str("*0.");
                } else {
                    self.expr.push_str("0.");
                }
            } else {
                self.expr.push('.');
            }
        } else if ch.is_ascii_digit() {
            if seg == "0" {
                if ch == '0' {
                    return;
                }
                self.expr.pop();
            }
            self.expr.push(ch);
        }
        self.update_preview();
    }

    pub fn push_binary_op(&mut self, op: &str) {
        self.last_error = None;
        if self.just_evaluated {
            self.just_evaluated = false;
        }
        if self.expr.is_empty() {
            if op == "-" {
                self.expr.push('-');
                self.update_preview();
                return;
            }
            self.expr.push('0');
            self.expr.push_str(op);
            self.update_preview();
            return;
        }
        if self.expr == "-" {
            if op != "-" {
                self.expr = format!("0{}", op);
                self.update_preview();
            }
            return;
        }
        if self.expr.ends_with('(') {
            if op == "-" {
                self.expr.push('-');
                self.update_preview();
            }
            return;
        }
        if self.expr.ends_with("(-") {
            return;
        }
        if self.expr.ends_with(" mod ") {
            let new_len = self.expr.len() - 5;
            self.expr.truncate(new_len);
        } else if let Some(last) = self.expr.chars().last() {
            if matches!(last, '+' | '-' | '*' | '/' | '^') {
                self.expr.pop();
            }
        }
        self.expr.push_str(op);
        self.update_preview();
    }

    pub fn push_percent(&mut self) {
        self.last_error = None;
        if self.just_evaluated {
            self.just_evaluated = false;
        }
        if ends_with_value(&self.expr) && !self.expr.ends_with('%') {
            self.expr.push('%');
            self.update_preview();
        }
    }

    pub fn push_lparen(&mut self) {
        self.last_error = None;
        if self.just_evaluated {
            self.expr.clear();
            self.just_evaluated = false;
        }
        self.expr.push('(');
        self.update_preview();
    }

    pub fn push_rparen(&mut self) {
        self.last_error = None;
        if self.just_evaluated {
            return;
        }
        if open_paren_depth(&self.expr) > 0 && ends_with_value(&self.expr) {
            self.expr.push(')');
            self.update_preview();
        }
    }

    pub fn push_sci_fn(&mut self, fn_token: &str) {
        self.last_error = None;
        if self.just_evaluated {
            self.just_evaluated = false;
            if !self.expr.is_empty() {
                self.expr = format!("{}{})", fn_token, self.expr);
                self.update_preview();
                return;
            }
        }
        if ends_with_ident_token(&self.expr) {
            self.expr.push('*');
        }
        self.expr.push_str(fn_token);
        self.update_preview();
    }

    pub fn push_const(&mut self, token: &str) {
        self.last_error = None;
        if self.just_evaluated {
            self.expr.clear();
            self.just_evaluated = false;
        }
        if ends_with_ident_token(&self.expr) {
            self.expr.push('*');
        }
        self.expr.push_str(token);
        self.update_preview();
    }

    pub fn push_reciprocal(&mut self) {
        self.last_error = None;
        if self.just_evaluated {
            self.just_evaluated = false;
            if !self.expr.is_empty() {
                self.expr = format!("1/({})", self.expr);
                self.update_preview();
                return;
            }
        }
        if !self.expr.is_empty()
            && !self.expr.chars().any(|c| matches!(c, '+' | '-' | '*' | '/' | '^' | '('))
        {
            self.expr = format!("1/({})", self.expr);
        } else {
            if ends_with_ident_token(&self.expr) {
                self.expr.push('*');
            }
            self.expr.push_str("1/(");
        }
        self.update_preview();
    }

    pub fn push_ten_pow(&mut self) {
        self.last_error = None;
        if self.just_evaluated {
            self.just_evaluated = false;
            if !self.expr.is_empty() {
                self.expr = format!("10^({})", self.expr);
                self.update_preview();
                return;
            }
        }
        if ends_with_ident_token(&self.expr) {
            self.expr.push('*');
        }
        self.expr.push_str("10^");
        self.update_preview();
    }

    pub fn push_power_suffix(&mut self, suffix: &str) {
        self.last_error = None;
        if self.just_evaluated {
            self.just_evaluated = false;
            if self.expr.starts_with('-') && suffix.starts_with('^') {
                self.expr = format!("({}){}", self.expr, suffix);
                self.update_preview();
                return;
            }
        }
        if ends_with_value(&self.expr) {
            self.expr.push_str(suffix);
            self.update_preview();
        }
    }

    pub fn toggle_sign(&mut self) {
        self.last_error = None;
        if self.expr.is_empty() || self.expr == "0" {
            return;
        }
        self.just_evaluated = false;

        let trimmed = self.expr.as_str();
        let num_start = trailing_num_start(trimmed);
        if num_start < trimmed.len() {
            let prefix = &trimmed[..num_start];
            let num = &trimmed[num_start..];
            if prefix.is_empty() {
                self.expr = format!("-{}", num);
            } else if prefix == "-" {
                self.expr = num.to_string();
            } else if prefix.ends_with("(-") {
                let before_paren = &prefix[..prefix.len() - 2];
                if before_paren.ends_with(|c: char| c.is_ascii_alphabetic()) {
                    // e.g. "sin(-5" -> "sin(5"
                    self.expr = format!("{}{}", &prefix[..prefix.len() - 1], num);
                } else {
                    // e.g. "12*(-5" -> "12*5"
                    self.expr = format!("{}{}", before_paren, num);
                }
            } else if prefix.ends_with('(') {
                self.expr = format!("{}-{}", prefix, num);
            } else if let Some(last_op) = prefix.chars().last() {
                let before_op = &prefix[..prefix.len() - last_op.len_utf8()];
                let prev_is_val = ends_with_value(before_op);
                match last_op {
                    '+' if prev_is_val => {
                        self.expr = format!("{}-{}", before_op, num);
                    }
                    '-' if prev_is_val => {
                        self.expr = format!("{}+{}", before_op, num);
                    }
                    _ => {
                        self.expr = format!("{}(-{}", prefix, num);
                    }
                }
            }
        } else if trimmed.starts_with("-(") && trimmed.ends_with(')') && parens_match_outer(&trimmed[1..]) {
            self.expr = trimmed[2..trimmed.len() - 1].to_string();
        } else if trimmed.starts_with('-') && !trimmed[1..].contains(['+', '-', '*', '/', '^']) {
            self.expr = trimmed[1..].to_string();
        } else if ends_with_value(trimmed) {
            if trimmed.starts_with('(') && trimmed.ends_with(')') && parens_match_outer(trimmed) {
                self.expr = format!("-{}", trimmed);
            } else {
                self.expr = format!("-({})", trimmed);
            }
        }
        self.update_preview();
    }

    pub fn backspace(&mut self) {
        self.last_error = None;
        self.just_evaluated = false;
        if self.expr.is_empty() {
            return;
        }
        const TOKENS: &[&str] = &[
            "cbrt(", "sqrt(", "asin(", "acos(", "atan(", "log2(", " mod ",
            "sin(", "cos(", "tan(", "exp(", "abs(", "log(", "ln(", "ans", "10^", "pi",
        ];
        for tok in TOKENS {
            if self.expr.ends_with(tok) {
                let new_len = self.expr.len() - tok.len();
                self.expr.truncate(new_len);
                self.update_preview();
                return;
            }
        }
        self.expr.pop();
        self.update_preview();
    }

    pub fn commit_eval(&mut self) {
        if self.expr.trim().is_empty() {
            return;
        }
        let closed = close_open_parens(&self.expr);
        match eval_expr(&closed, &mut self.env) {
            Ok((v, _)) => {
                if !v.is_finite() {
                    self.last_error = Some("Math error".into());
                    self.live_preview = None;
                    return;
                }
                let formatted = format_number(v, self.env.format);
                self.prev_line = format!("{} =", format_display_expr(&closed));
                let entry = HistoryEntry {
                    expr: closed,
                    result: formatted.clone(),
                };
                if self.history.first() != Some(&entry) {
                    self.history.insert(0, entry);
                    if self.history.len() > MAX_HISTORY {
                        self.history.truncate(MAX_HISTORY);
                    }
                    save_history(&self.history);
                }
                self.expr = formatted;
                self.live_preview = None;
                self.last_error = None;
                self.just_evaluated = true;
            }
            Err(e) => {
                self.last_error = Some(e);
                self.live_preview = None;
            }
        }
    }

    pub fn press_basic_key(&mut self, idx: usize) {
        let Some(spec) = BASIC_KEYS.get(idx) else {
            return;
        };
        match spec.label {
            "C" => self.clear_all(),
            "⌫" => self.backspace(),
            "%" => self.push_percent(),
            "÷" => self.push_binary_op("/"),
            "×" => self.push_binary_op("*"),
            "−" => self.push_binary_op("-"),
            "+" => self.push_binary_op("+"),
            "±" => self.toggle_sign(),
            "=" => self.commit_eval(),
            "." => self.push_digit('.'),
            d if d.len() == 1 => {
                if let Some(c) = d.chars().next() {
                    self.push_digit(c);
                }
            }
            _ => {}
        }
    }

    pub fn press_sci_key(&mut self, idx: usize) {
        let labels = if self.second_fn {
            &SCI_KEYS_SECOND
        } else {
            &SCI_KEYS_PRIMARY
        };
        let Some(&lbl) = labels.get(idx) else {
            return;
        };
        match lbl {
            "(" => self.push_lparen(),
            ")" => self.push_rparen(),
            "1/x" => self.push_reciprocal(),
            "mod" => self.push_binary_op(" mod "),
            "sin" => self.push_sci_fn("sin("),
            "cos" => self.push_sci_fn("cos("),
            "tan" => self.push_sci_fn("tan("),
            "sin⁻¹" => self.push_sci_fn("asin("),
            "cos⁻¹" => self.push_sci_fn("acos("),
            "tan⁻¹" => self.push_sci_fn("atan("),
            "x²" => self.push_power_suffix("^2"),
            "x³" => self.push_power_suffix("^3"),
            "xʸ" => self.push_binary_op("^"),
            "10ˣ" => self.push_ten_pow(),
            "√" => self.push_sci_fn("sqrt("),
            "³√" => self.push_sci_fn("cbrt("),
            "ln" => self.push_sci_fn("ln("),
            "log" => self.push_sci_fn("log("),
            "eˣ" => self.push_sci_fn("exp("),
            "log₂" => self.push_sci_fn("log2("),
            "n!" => self.push_power_suffix("!"),
            "π" => self.push_const("pi"),
            "e" => self.push_const("e"),
            "|x|" => self.push_sci_fn("abs("),
            "ans" => self.push_const("ans"),
            _ => {}
        }
    }

    pub fn press_mem_btn(&mut self, idx: usize) {
        let cur: f64 = if self.just_evaluated || self.expr.is_empty() {
            self.expr.parse().unwrap_or(self.env.ans)
        } else {
            self.live_preview
                .as_deref()
                .and_then(|s| s.parse::<f64>().ok())
                .or_else(|| self.expr.parse::<f64>().ok())
                .unwrap_or(0.0)
        };
        match idx {
            0 => self.env.memory = 0.0, // MC
            1 => {
                // MR
                if self.env.memory == 0.0 {
                    return;
                }
                let s = format_number(self.env.memory, self.env.format);
                if self.just_evaluated {
                    self.expr.clear();
                    self.just_evaluated = false;
                }
                self.expr.push_str(&s);
                self.update_preview();
            }
            2 => self.env.memory += cur, // M+
            3 => self.env.memory -= cur, // M-
            _ => {}
        }
    }

    pub fn select_history(&mut self, idx: usize) {
        if let Some(entry) = self.history.get(idx).cloned() {
            self.expr = entry.expr;
            self.prev_line.clear();
            self.just_evaluated = false;
            self.show_history = false;
            self.update_preview();
        }
    }

    pub fn clear_history(&mut self) {
        self.history.clear();
        self.hist_scroll = 0;
        save_history(&self.history);
    }

    pub fn paste_text(&mut self, raw: &str) {
        let line = raw.lines().next().unwrap_or("").trim();
        for ch in line.chars().take(64) {
            match ch {
                '0'..='9' | '.' => self.push_digit(ch),
                '+' => self.push_binary_op("+"),
                '-' | '−' => self.push_binary_op("-"),
                '*' | '×' => self.push_binary_op("*"),
                '/' | '÷' => self.push_binary_op("/"),
                '^' => self.push_binary_op("^"),
                '%' => self.push_percent(),
                '(' => self.push_lparen(),
                ')' => self.push_rparen(),
                _ => {}
            }
        }
    }
}

fn trailing_number_segment(expr: &str) -> &str {
    let start = trailing_num_start(expr);
    &expr[start..]
}

fn trailing_num_start(expr: &str) -> usize {
    let bytes = expr.as_bytes();
    let mut i = bytes.len();
    while i > 0 && (bytes[i - 1].is_ascii_digit() || bytes[i - 1] == b'.') {
        i -= 1;
    }
    i
}

fn open_paren_depth(expr: &str) -> usize {
    let mut depth = 0usize;
    for ch in expr.chars() {
        match ch {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    depth
}

fn parens_match_outer(expr: &str) -> bool {
    if !expr.starts_with('(') || !expr.ends_with(')') {
        return false;
    }
    let mut depth = 0i32;
    for (idx, ch) in expr.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 && idx + ch.len_utf8() < expr.len() {
                    return false;
                }
            }
            _ => {}
        }
    }
    depth == 0
}

fn ends_with_ident_token(expr: &str) -> bool {
    expr.chars().last().is_some_and(|c| c.is_ascii_alphabetic())
}

fn ends_with_value(expr: &str) -> bool {
    expr.chars().last().is_some_and(|c| {
        c.is_ascii_digit() || c == '.' || c == ')' || c == '!' || c == '%' || c.is_ascii_alphabetic()
    })
}

pub fn format_display_expr(expr: &str) -> String {
    let mut out = String::with_capacity(expr.len());
    let chars: Vec<char> = expr.chars().collect();
    let mut i = 0usize;
    while i < chars.len() {
        if starts_with_slice(&chars[i..], "cbrt(") {
            out.push_str("³√(");
            i += 5;
        } else if starts_with_slice(&chars[i..], "sqrt(") {
            out.push_str("√(");
            i += 5;
        } else if starts_with_slice(&chars[i..], "pi")
            && (i == 0 || !chars[i - 1].is_ascii_alphabetic())
            && (i + 2 >= chars.len() || !chars[i + 2].is_ascii_alphanumeric())
        {
            out.push('π');
            i += 2;
        } else {
            match chars[i] {
                '*' => out.push('×'),
                '/' => out.push('÷'),
                '-' => out.push('−'),
                c => out.push(c),
            }
            i += 1;
        }
    }
    out
}

fn starts_with_slice(chars: &[char], pat: &str) -> bool {
    let mut ci = chars.iter();
    for pc in pat.chars() {
        if ci.next() != Some(&pc) {
            return false;
        }
    }
    true
}

fn grid_cell(origin: i32, span: i32, count: i32, gap: i32, idx: i32) -> (i32, i32) {
    let total = (span - gap * (count - 1)).max(count);
    let base = total / count;
    let rem = total % count;
    let pos = origin + idx * (base + gap) + idx.min(rem);
    let size = base + if idx < rem { 1 } else { 0 };
    (pos, size)
}

fn header_rects() -> ((i32, i32, i32, i32), (i32, i32, i32, i32)) {
    // Segmented pill at (PAD, 8): Basic (54) + Scientific (76)
    ((PAD + 2, 10, 54, 22), (PAD + 58, 10, 76, 22))
}

fn header_action_rects(lw: i32) -> ((i32, i32, i32, i32), (i32, i32, i32, i32)) {
    let copy_r = (lw - PAD - 46, 8, 46, 26);
    let hist_r = (copy_r.0 - 6 - 44, 8, 44, 26);
    (hist_r, copy_r)
}

fn body_rects(mode: CalcMode, lw: i32, lh: i32) -> ((i32, i32, i32, i32), (i32, i32, i32, i32), i32) {
    let inner_w = (lw - PAD * 2).max(200);
    let disp_y = TOP_H + 4;
    let disp_h = if mode == CalcMode::Basic { 108 } else { 100 };
    let disp_r = (PAD, disp_y, inner_w, disp_h);
    let keypad_y = if mode == CalcMode::Basic {
        disp_y + disp_h + 10
    } else {
        disp_y + disp_h + 8 + 28 + 8
    };
    let keypad_h = (lh - keypad_y - PAD).max(150);
    let keypad_r = (PAD, keypad_y, inner_w, keypad_h);
    let strip_y = disp_y + disp_h + 8;
    (disp_r, keypad_r, strip_y)
}

fn keypad_areas(mode: CalcMode, kx: i32, kw: i32) -> (Option<(i32, i32)>, (i32, i32)) {
    if mode == CalcMode::Scientific {
        let usable = (kw - GROUP_GAP - 5 * GAP).max(70);
        let sci_inner = (usable * 3) / 7;
        let sci_w = sci_inner + 2 * GAP;
        let basic_x = kx + sci_w + GROUP_GAP;
        let basic_w = kw - sci_w - GROUP_GAP;
        (Some((kx, sci_w)), (basic_x, basic_w))
    } else {
        (None, (kx, kw))
    }
}

fn strip_rects(strip_y: i32, lw: i32) -> ((i32, i32, i32, i32), (i32, i32, i32, i32), [(i32, i32, i32, i32); 4]) {
    let angle_r = (PAD, strip_y, 52, 28);
    let sec_r = (PAD + 58, strip_y, 48, 28);
    let mw = 42;
    let total_m = mw * 4 + GAP * 3;
    let mx0 = lw - PAD - total_m;
    let mem = [
        (mx0, strip_y, mw, 28),
        (mx0 + (mw + GAP), strip_y, mw, 28),
        (mx0 + 2 * (mw + GAP), strip_y, mw, 28),
        (mx0 + 3 * (mw + GAP), strip_y, mw, 28),
    ];
    (angle_r, sec_r, mem)
}

fn history_overlay_rect(disp_r: (i32, i32, i32, i32), lw: i32, lh: i32) -> (i32, i32, i32, i32) {
    let y = disp_r.1 + disp_r.3 + 6;
    let h = (lh - y - PAD).max(160);
    (PAD, y, (lw - PAD * 2).max(200), h)
}

fn in_rect(x: i32, y: i32, r: (i32, i32, i32, i32)) -> bool {
    x >= r.0 && y >= r.1 && x < r.0 + r.2 && y < r.1 + r.3
}

pub fn hit_test_calc(app: &CalcApp, lx: i32, ly: i32, lw: i32, lh: i32) -> HoverZone {
    let (tab_basic, tab_sci) = header_rects();
    if in_rect(lx, ly, tab_basic) {
        return HoverZone::ModeTab(CalcMode::Basic);
    }
    if in_rect(lx, ly, tab_sci) {
        return HoverZone::ModeTab(CalcMode::Scientific);
    }
    let (hist_r, copy_r) = header_action_rects(lw);
    if in_rect(lx, ly, hist_r) {
        return HoverZone::HistoryBtn;
    }
    if in_rect(lx, ly, copy_r) {
        return HoverZone::CopyBtn;
    }

    let (disp_r, keypad_r, strip_y) = body_rects(app.mode, lw, lh);

    if app.show_history {
        let ov = history_overlay_rect(disp_r, lw, lh);
        if !in_rect(lx, ly, ov) {
            return HoverZone::None;
        }
        let close_r = (ov.0 + ov.2 - 32, ov.1 + 6, 24, 24);
        if in_rect(lx, ly, close_r) {
            return HoverZone::HistClose;
        }
        if !app.history.is_empty() {
            let clear_r = (close_r.0 - 54, ov.1 + 6, 48, 24);
            if in_rect(lx, ly, clear_r) {
                return HoverZone::HistClear;
            }
        }
        let list_y = ov.1 + 40;
        let row_h = 46;
        if ly >= list_y && ly < ov.1 + ov.3 - 8 {
            let idx = app.hist_scroll + ((ly - list_y) / row_h) as usize;
            if idx < app.history.len() {
                return HoverZone::HistRow(idx);
            }
        }
        return HoverZone::None;
    }

    if app.mode == CalcMode::Scientific {
        let (angle_r, sec_r, mem_rs) = strip_rects(strip_y, lw);
        if in_rect(lx, ly, angle_r) {
            return HoverZone::AngleBtn;
        }
        if in_rect(lx, ly, sec_r) {
            return HoverZone::SecondBtn;
        }
        for (i, &mr) in mem_rs.iter().enumerate() {
            if in_rect(lx, ly, mr) {
                return HoverZone::MemBtn(i);
            }
        }
    }

    let (sci_opt, (bx, bw)) = keypad_areas(app.mode, keypad_r.0, keypad_r.2);
    if let Some((sx, sw)) = sci_opt {
        for r in 0..5 {
            let (ry, rh) = grid_cell(keypad_r.1, keypad_r.3, 5, GAP, r);
            for c in 0..3 {
                let (cx, cw) = grid_cell(sx, sw, 3, GAP, c);
                if in_rect(lx, ly, (cx, ry, cw, rh)) {
                    return HoverZone::SciKey((r * 3 + c) as usize);
                }
            }
        }
    }

    for r in 0..5 {
        let (ry, rh) = grid_cell(keypad_r.1, keypad_r.3, 5, GAP, r);
        for c in 0..4 {
            let (cx, cw) = grid_cell(bx, bw, 4, GAP, c);
            if in_rect(lx, ly, (cx, ry, cw, rh)) {
                return HoverZone::BasicKey((r * 4 + c) as usize);
            }
        }
    }

    HoverZone::None
}

fn fit_right_text(sc: &mut ScaledCanvas, fonts: &mut FontCache, text: &str, px: f32, bold: bool, max_w: i32) -> String {
    if sc.measure_text_w(fonts, text, px, bold) <= max_w {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    for start in 1..chars.len() {
        let cand = format!("…{}", chars[start..].iter().collect::<String>());
        if sc.measure_text_w(fonts, &cand, px, bold) <= max_w {
            return cand;
        }
    }
    "…".into()
}

pub fn draw_calc(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    app: &CalcApp,
    lw: i32,
    lh: i32,
    accent: AccentPalette,
) {
    sc.inner.clear(accent.bg_base);

    // Header bar: M3 Expressive connected segmented control
    let (tab_basic, tab_sci) = header_rects();
    let pill_w = 136;
    sc.fill_rounded_rect(PAD, 8, pill_w, 26, 13, accent.surface, 255);
    sc.stroke_rounded_rect(PAD, 8, pill_w, 26, 13, accent.border_hairline, 210);

    for (mode, rect, label, is_left) in [
        (CalcMode::Basic, tab_basic, "Basic", true),
        (CalcMode::Scientific, tab_sci, "Scientific", false),
    ] {
        let active = app.mode == mode;
        let hover = app.hover == HoverZone::ModeTab(mode);
        let (rl, rr) = if is_left { (11, 4) } else { (4, 11) };
        let fg = if active {
            accent.on_primary
        } else if hover {
            accent.text_primary
        } else {
            accent.text_secondary
        };
        if active {
            let fill = if hover { accent.hover } else { accent.primary };
            sc.fill_rounded_rect_corners(rect.0, rect.1, rect.2, rect.3, rl, rr, rr, rl, fill, 255);
        } else if hover {
            sc.fill_rounded_rect_corners(rect.0, rect.1, rect.2, rect.3, rl, rr, rr, rl, accent.surface_elevated, 240);
        }
        let tw = sc.measure_text_w(fonts, label, 11.0, active);
        sc.draw_text_w(
            fonts,
            label,
            rect.0 + (rect.2 - tw) / 2,
            rect.1 + (rect.3 + 8) / 2,
            11.0,
            fg,
            active,
        );
    }

    let (hist_r, copy_r) = header_action_rects(lw);
    draw_btn(
        sc,
        fonts,
        hist_r.0,
        hist_r.1,
        hist_r.2,
        hist_r.3,
        "Hist",
        app.hover == HoverZone::HistoryBtn,
        app.show_history,
        accent,
    );
    draw_btn(
        sc,
        fonts,
        copy_r.0,
        copy_r.1,
        copy_r.2,
        copy_r.3,
        "Copy",
        app.hover == HoverZone::CopyBtn,
        false,
        accent,
    );

    // Display Card (M3 22px container)
    let (disp_r, keypad_r, strip_y) = body_rects(app.mode, lw, lh);
    let (dx, dy, dw, dh) = disp_r;
    sc.fill_rounded_rect(dx, dy, dw, dh, 22, accent.bg_header, 255);
    sc.stroke_rounded_rect(dx, dy, dw, dh, 22, accent.border_hairline, 210);

    let inner_max_w = dw - 28;
    if app.copied_until.is_some_and(|t| Instant::now() < t) {
        sc.fill_rounded_rect(dx + 12, dy + 10, 56, 20, 10, accent.tertiary_bg, 255);
        sc.draw_text_bold(fonts, "Copied", dx + 19, dy + 24, 10.5, accent.tertiary_fg);
    } else if app.mode == CalcMode::Scientific && app.env.memory != 0.0 {
        sc.fill_rounded_rect(dx + 12, dy + 10, 22, 20, 10, accent.soft_bg, 255);
        sc.draw_text_bold(fonts, "M", dx + 18, dy + 24, 10.5, accent.soft_fg);
    }

    if let Some(ref err) = app.last_error {
        let fitted = fit_right_text(sc, fonts, err, 12.0, false, inner_max_w - 52);
        let tw = sc.measure_text(fonts, &fitted, 12.0);
        sc.draw_text(fonts, &fitted, dx + dw - 14 - tw, dy + 22, 12.0, accent.danger);
    } else if !app.prev_line.is_empty() {
        let fitted = fit_right_text(sc, fonts, &app.prev_line, 12.0, false, inner_max_w - 52);
        let tw = sc.measure_text(fonts, &fitted, 12.0);
        sc.draw_text(fonts, &fitted, dx + dw - 14 - tw, dy + 22, 12.0, accent.text_secondary);
    }

    let main_txt = app.display_value();
    let mut main_px = 16.0;
    for candidate in [36.0f32, 30.0, 24.0, 19.0, 16.0] {
        main_px = candidate;
        if sc.measure_text_bold(fonts, &main_txt, candidate) <= inner_max_w {
            break;
        }
    }
    let main_fitted = fit_right_text(sc, fonts, &main_txt, main_px, true, inner_max_w);
    let main_w = sc.measure_text_bold(fonts, &main_fitted, main_px);
    let main_y = if app.live_preview.is_some() {
        dy + dh - 28
    } else {
        dy + dh - 22
    };
    sc.draw_text_bold(fonts, &main_fitted, dx + dw - 14 - main_w, main_y, main_px, accent.text_primary);

    if let Some(ref preview) = app.live_preview {
        let ptxt = format!("= {}", preview);
        let pfitted = fit_right_text(sc, fonts, &ptxt, 12.5, false, inner_max_w);
        let pw = sc.measure_text(fonts, &pfitted, 12.5);
        sc.draw_text(fonts, &pfitted, dx + dw - 14 - pw, dy + dh - 10, 12.5, accent.text_muted);
    }

    // Scientific toolbar strip (Scientific mode only)
    if app.mode == CalcMode::Scientific {
        let (angle_r, sec_r, mem_rs) = strip_rects(strip_y, lw);
        draw_btn(
            sc,
            fonts,
            angle_r.0,
            angle_r.1,
            angle_r.2,
            angle_r.3,
            app.env.angle.label(),
            app.hover == HoverZone::AngleBtn,
            false,
            accent,
        );
        draw_btn(
            sc,
            fonts,
            sec_r.0,
            sec_r.1,
            sec_r.2,
            sec_r.3,
            "2nd",
            app.hover == HoverZone::SecondBtn,
            app.second_fn,
            accent,
        );
        for (i, &mr) in mem_rs.iter().enumerate() {
            let dimmed = (i == 0 || i == 1) && app.env.memory == 0.0;
            let hov = app.hover == HoverZone::MemBtn(i);
            let press = app.pressed == Some(HoverZone::MemBtn(i));
            let rad = mr.3 / 2;
            let (bg, brd, fg) = if press {
                (accent.surface_active, accent.border_subtle, accent.text_primary)
            } else if hov && !dimmed {
                (accent.surface_elevated, accent.border_subtle, accent.text_primary)
            } else {
                (
                    accent.surface,
                    accent.border_hairline,
                    if dimmed { accent.text_muted } else { accent.text_secondary },
                )
            };
            sc.fill_rounded_rect(mr.0, mr.1, mr.2, mr.3, rad, bg, 255);
            sc.stroke_rounded_rect(mr.0, mr.1, mr.2, mr.3, rad, brd, 190);
            let tw = sc.measure_text(fonts, MEM_LABELS[i], 11.0);
            sc.draw_text(
                fonts,
                MEM_LABELS[i],
                mr.0 + (mr.2 - tw) / 2,
                mr.1 + (mr.3 + 8) / 2,
                11.0,
                fg,
            );
        }
    }

    // Keypads: M3 Expressive pill / morphing squircle shapes
    let (sci_opt, (bx, bw)) = keypad_areas(app.mode, keypad_r.0, keypad_r.2);
    if let Some((sx, sw)) = sci_opt {
        let labels = if app.second_fn {
            &SCI_KEYS_SECOND
        } else {
            &SCI_KEYS_PRIMARY
        };
        for r in 0..5 {
            let (ry, rh) = grid_cell(keypad_r.1, keypad_r.3, 5, GAP, r);
            for c in 0..3 {
                let idx = (r * 3 + c) as usize;
                let (cx, cw) = grid_cell(sx, sw, 3, GAP, c);
                let z = HoverZone::SciKey(idx);
                let hov = app.hover == z;
                let press = app.pressed == Some(z);
                let rad = if press { 10 } else { (rh / 2).min(20) };
                let (bg, brd, fg) = if press {
                    (accent.input_bg, accent.border_subtle, accent.text_primary)
                } else if hov {
                    (accent.surface_elevated, accent.border_subtle, accent.text_primary)
                } else {
                    (accent.surface, accent.border_hairline, accent.text_secondary)
                };
                sc.fill_rounded_rect(cx, ry, cw, rh, rad, bg, 255);
                if hov || press {
                    sc.stroke_rounded_rect(cx, ry, cw, rh, rad, brd, 190);
                }
                let lbl = labels[idx];
                let tw = sc.measure_text_w(fonts, lbl, 13.0, false);
                sc.draw_text(fonts, lbl, cx + (cw - tw) / 2, ry + (rh + 9) / 2, 13.0, fg);
            }
        }
    }

    for r in 0..5 {
        let (ry, rh) = grid_cell(keypad_r.1, keypad_r.3, 5, GAP, r);
        for c in 0..4 {
            let idx = (r * 4 + c) as usize;
            let spec = &BASIC_KEYS[idx];
            let label = if idx == 0 && app.expr.is_empty() {
                "AC"
            } else {
                spec.label
            };
            let (cx, cw) = grid_cell(bx, bw, 4, GAP, c);
            let z = HoverZone::BasicKey(idx);
            let hov = app.hover == z;
            let press = app.pressed == Some(z);
            let rad = if press { 12 } else { (rh / 2).min(24) };

            match spec.kind {
                BasicKind::Equals => {
                    let bg = if press {
                        accent.dark
                    } else if hov {
                        accent.hover
                    } else {
                        accent.primary
                    };
                    sc.fill_rounded_rect(cx, ry, cw, rh, rad, bg, 255);
                    let tw = sc.measure_text_bold(fonts, label, 20.0);
                    sc.draw_text_bold(fonts, label, cx + (cw - tw) / 2, ry + (rh + 13) / 2, 20.0, accent.on_primary);
                }
                BasicKind::Operator => {
                    let (bg, fg) = if press {
                        (accent.surface_active, accent.soft_fg)
                    } else if hov {
                        (accent.primary, accent.on_primary)
                    } else {
                        (accent.soft_bg, accent.soft_fg)
                    };
                    sc.fill_rounded_rect(cx, ry, cw, rh, rad, bg, 255);
                    let tw = sc.measure_text_bold(fonts, label, 18.0);
                    sc.draw_text_bold(fonts, label, cx + (cw - tw) / 2, ry + (rh + 12) / 2, 18.0, fg);
                }
                BasicKind::Utility => {
                    let is_clear = label == "C" || label == "AC";
                    let (bg, fg) = if is_clear {
                        if press {
                            (accent.surface_active, accent.tertiary_fg)
                        } else if hov {
                            (accent.tertiary, accent.on_tertiary)
                        } else {
                            (accent.tertiary_bg, accent.tertiary_fg)
                        }
                    } else if press {
                        (accent.surface_active, accent.secondary_fg)
                    } else if hov {
                        (accent.surface_elevated, accent.text_primary)
                    } else {
                        (accent.secondary_bg, accent.secondary_fg)
                    };
                    sc.fill_rounded_rect(cx, ry, cw, rh, rad, bg, 255);
                    let px = if is_clear { 14.0 } else { 15.5 };
                    let tw = sc.measure_text_bold(fonts, label, px);
                    sc.draw_text_bold(fonts, label, cx + (cw - tw) / 2, ry + (rh + 10) / 2, px, fg);
                }
                BasicKind::Digit => {
                    let (bg, fg) = if press {
                        (accent.input_bg, accent.text_primary)
                    } else if hov {
                        (accent.surface_active, accent.text_primary)
                    } else {
                        (accent.surface_elevated, accent.text_primary)
                    };
                    sc.fill_rounded_rect(cx, ry, cw, rh, rad, bg, 255);
                    let px = if label == "±" { 15.5 } else { 16.5 };
                    let tw = sc.measure_text_bold(fonts, label, px);
                    sc.draw_text_bold(fonts, label, cx + (cw - tw) / 2, ry + (rh + 11) / 2, px, fg);
                }
            }
        }
    }

    // Optional floating History popover over keypad
    if app.show_history {
        let ov = history_overlay_rect(disp_r, lw, lh);
        sc.fill_rounded_rect(ov.0, ov.1, ov.2, ov.3, 22, accent.bg_sidebar, 252);
        sc.stroke_rounded_rect(ov.0, ov.1, ov.2, ov.3, 22, accent.border_subtle, 235);

        sc.draw_text_bold(fonts, "History", ov.0 + 16, ov.1 + 23, 13.0, accent.text_primary);
        let close_r = (ov.0 + ov.2 - 32, ov.1 + 6, 24, 24);
        let close_hov = app.hover == HoverZone::HistClose;
        if close_hov {
            sc.fill_circle(close_r.0 + 12, close_r.1 + 12, 12.0, accent.surface_active, 255);
        }
        let xw = sc.measure_text_bold(fonts, "×", 14.0);
        sc.draw_text_bold(
            fonts,
            "×",
            close_r.0 + (close_r.2 - xw) / 2,
            close_r.1 + 17,
            14.0,
            if close_hov { accent.text_primary } else { accent.text_secondary },
        );

        if !app.history.is_empty() {
            let clear_r = (close_r.0 - 54, ov.1 + 6, 48, 24);
            draw_btn(
                sc,
                fonts,
                clear_r.0,
                clear_r.1,
                clear_r.2,
                clear_r.3,
                "Clear",
                app.hover == HoverZone::HistClear,
                false,
                accent,
            );
        }

        sc.fill_rect(ov.0 + 12, ov.1 + 35, ov.2 - 24, 1, accent.border_hairline, 200);

        let list_y = ov.1 + 40;
        let row_h = 46;
        if app.history.is_empty() {
            let msg = "No history yet";
            let mw = sc.measure_text(fonts, msg, 12.0);
            sc.draw_text(
                fonts,
                msg,
                ov.0 + (ov.2 - mw) / 2,
                ov.1 + ov.3 / 2 + 4,
                12.0,
                accent.text_muted,
            );
        } else {
            let max_vis = ((ov.3 - 48) / row_h).max(1) as usize;
            let row_w = ov.2 - 16;
            for vi in 0..max_vis {
                let idx = app.hist_scroll + vi;
                if idx >= app.history.len() {
                    break;
                }
                let ry = list_y + vi as i32 * row_h;
                let entry = &app.history[idx];
                if app.hover == HoverZone::HistRow(idx) {
                    sc.fill_rounded_rect(ov.0 + 8, ry, row_w, row_h - 4, 12, accent.surface_elevated, 255);
                }
                let e_disp = fit_right_text(sc, fonts, &format_display_expr(&entry.expr), 11.5, false, row_w - 16);
                let r_disp = fit_right_text(sc, fonts, &format!("= {}", entry.result), 14.5, true, row_w - 16);
                let ew = sc.measure_text(fonts, &e_disp, 11.5);
                let rw = sc.measure_text_bold(fonts, &r_disp, 14.5);
                sc.draw_text(fonts, &e_disp, ov.0 + ov.2 - 16 - ew, ry + 16, 11.5, accent.text_secondary);
                sc.draw_text_bold(fonts, &r_disp, ov.0 + ov.2 - 16 - rw, ry + 35, 14.5, accent.text_primary);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classic_basic_and_chaining() {
        let mut app = CalcApp::new(AngleMode::Deg);
        assert_eq!(app.display_value(), "0");

        app.push_digit('0');
        app.push_digit('0');
        app.push_digit('7');
        assert_eq!(app.expr, "7");

        app.push_binary_op("+");
        app.push_binary_op("*"); // replaces '+' cleanly
        app.push_digit('6');
        assert_eq!(app.expr, "7*6");
        assert_eq!(app.live_preview.as_deref(), Some("42"));

        app.commit_eval();
        assert_eq!(app.expr, "42");
        assert!(app.just_evaluated);
        assert_eq!(app.prev_line, "7×6 =");

        // Operator after '=' continues from result
        app.push_binary_op("+");
        app.push_digit('8');
        app.commit_eval();
        assert_eq!(app.expr, "50");

        // Digit after '=' starts fresh expression
        app.push_digit('9');
        assert_eq!(app.expr, "9");
        assert!(!app.just_evaluated);
    }

    #[test]
    fn sci_auto_close_2nd_backspace_and_sign() {
        let mut app = CalcApp::new(AngleMode::Deg);
        app.push_digit('9');
        app.commit_eval();
        // Unary sci func wraps result after '='
        app.press_sci_key(8); // "√"
        assert_eq!(app.expr, "sqrt(9)");
        app.commit_eval();
        assert_eq!(app.expr, "3");

        // Auto-close unmatched '(' on '='
        app.clear_all();
        app.press_sci_key(3); // "sin" -> "sin("
        app.push_digit('3');
        app.push_digit('0');
        app.commit_eval();
        assert_eq!(app.expr, "0.5");

        // Backspace removes whole function token in one press
        app.clear_all();
        app.press_sci_key(3); // "sin("
        assert_eq!(app.expr, "sin(");
        app.backspace();
        assert_eq!(app.expr, "");

        // 2nd key mode
        app.second_fn = true;
        app.press_sci_key(8); // "³√"
        assert_eq!(app.expr, "cbrt(");
        app.push_digit('8');
        app.commit_eval();
        assert_eq!(app.expr, "2");

        // Sign toggle round trip
        app.clear_all();
        app.push_digit('5');
        app.toggle_sign();
        assert_eq!(app.expr, "-5");
        app.toggle_sign();
        assert_eq!(app.expr, "5");

        app.push_binary_op("+");
        app.push_digit('3');
        app.toggle_sign();
        assert_eq!(app.expr, "5-3");
        app.toggle_sign();
        assert_eq!(app.expr, "5+3");

        app.push_binary_op("*");
        app.push_digit('4');
        app.toggle_sign();
        assert_eq!(app.expr, "5+3*(-4");
        app.toggle_sign();
        assert_eq!(app.expr, "5+3*4");
    }

    #[test]
    fn history_select_and_clear() {
        let mut app = CalcApp::new(AngleMode::Deg);
        app.history.clear();
        app.push_digit('2');
        app.push_binary_op("+");
        app.push_digit('3');
        app.commit_eval();
        assert_eq!(app.history.len(), 1);
        assert_eq!(app.history[0].result, "5");

        app.clear_all();
        app.select_history(0);
        assert_eq!(app.expr, "2+3");
        assert_eq!(app.live_preview.as_deref(), Some("5"));

        app.clear_history();
        assert!(app.history.is_empty());
    }
}
