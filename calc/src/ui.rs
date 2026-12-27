use crate::engine::{close_open_parens, eval_expr, eval_forgiving, format_number, AngleMode, CalcEnv};
use rustx_common::gfx::{FontCache, ScaledCanvas};
use rustx_common::icons::{draw_icon_badge, draw_icon_btn, draw_symbol, Symbol};
use rustx_common::motion::{SpringPool, BOUNCY, PRESS, SETTLE, SNAPPY};
use rustx_common::theme::{adwaita, state_layer, AccentPalette};
use rustx_common::ui::{draw_btn, draw_toolbar_background, Rect};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

const S_TAB_X: u64 = 1;
const S_TAB_W: u64 = 2;
const S_HIST: u64 = 3;
const S_RESULT_POP: u64 = 4;
const S_BASIC_BASE: u64 = 100;
const S_SCI_BASE: u64 = 200;
const S_MEM_BASE: u64 = 300;
const S_HIST_BTN: u64 = 310;
const S_COPY_BTN: u64 = 311;
const S_ANGLE_BTN: u64 = 312;
const S_SECOND_BTN: u64 = 313;
const S_HIST_CLOSE: u64 = 314;
const S_HIST_CLEAR: u64 = 315;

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
    pub springs: SpringPool,
}

fn history_path() -> Option<PathBuf> {
    if cfg!(test) { return None; }
    let home = PathBuf::from(std::env::var_os("HOME")?);
    home.is_absolute().then(|| home.join(".config/rustx-calc/history.json"))
}

pub fn load_history() -> Vec<HistoryEntry> {
    let Some(path) = history_path() else { return Vec::new() };
    rustx_common::shell_files::read_config(&path)
        .ok()
        .and_then(|s| serde_json::from_str::<Vec<HistoryEntry>>(&s).ok())
        .map(|mut items| { items.truncate(MAX_HISTORY); items })
        .unwrap_or_default()
}

pub fn save_history(items: &[HistoryEntry]) {
    let Some(p) = history_path() else { return };
    if let Some(dir) = p.parent() {
        let _ = fs::create_dir_all(dir);
    }
    if let Ok(json) = serde_json::to_string_pretty(items) {
        let _ = rustx_common::shell_files::write_config(&p, &json);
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
        let (tab_basic, _) = header_rects();
        let mut springs = if cfg!(test) {
            SpringPool::with_reduced_motion(true)
        } else {
            SpringPool::new()
        };
        springs.snap(S_TAB_X, tab_basic.0 as f32);
        springs.snap(S_TAB_W, tab_basic.2 as f32);
        springs.snap(S_HIST, 0.0);
        springs.snap(S_RESULT_POP, 0.0);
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
            springs,
        }
    }

    pub fn sync_targets(&mut self) {
        let (tab_basic, tab_sci) = header_rects();
        let tab = match self.mode {
            CalcMode::Basic => tab_basic,
            CalcMode::Scientific => tab_sci,
        };
        self.springs.set_target(S_TAB_X, tab.0 as f32, SNAPPY);
        self.springs.set_target(S_TAB_W, tab.2 as f32, SNAPPY);
        self.springs.set_target(S_HIST, if self.show_history { 1.0 } else { 0.0 }, SETTLE);
    }

    pub fn press_key_id(zone: HoverZone) -> Option<u64> {
        match zone {
            HoverZone::BasicKey(i) if i < 20 => Some(S_BASIC_BASE + i as u64),
            HoverZone::SciKey(i) if i < 15 => Some(S_SCI_BASE + i as u64),
            HoverZone::MemBtn(i) if i < 4 => Some(S_MEM_BASE + i as u64),
            HoverZone::HistoryBtn => Some(S_HIST_BTN),
            HoverZone::CopyBtn => Some(S_COPY_BTN),
            HoverZone::AngleBtn => Some(S_ANGLE_BTN),
            HoverZone::SecondBtn => Some(S_SECOND_BTN),
            HoverZone::HistClose => Some(S_HIST_CLOSE),
            HoverZone::HistClear => Some(S_HIST_CLEAR),
            _ => None,
        }
    }

    pub fn set_press_spring(&mut self, zone: HoverZone, down: bool) {
        if let Some(id) = Self::press_key_id(zone) {
            self.springs.set_target(id, if down { 1.0 } else { 0.0 }, PRESS);
        }
    }

    pub fn pulse_key_spring(&mut self, zone: HoverZone) {
        if let Some(id) = Self::press_key_id(zone) {
            self.springs.snap(id, 1.0);
            self.springs.set_target(id, 0.0, PRESS);
        }
    }

    pub fn copied_timeout_ms(&self) -> i32 {
        match self.copied_until {
            Some(until) => {
                let now = Instant::now();
                if now >= until {
                    0
                } else {
                    until.duration_since(now).as_millis().clamp(1, i32::MAX as u128) as i32
                }
            }
            None => -1,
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
                self.springs.snap(S_RESULT_POP, 1.0);
                self.springs.set_target(S_RESULT_POP, 0.0, BOUNCY);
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

    // Flat AdwHeaderBar (42px) with AdwViewSwitcher Basic/Scientific pill tabs
    draw_toolbar_background(sc, lw, TOP_H, accent);
    let (tab_basic, tab_sci) = header_rects();
    let track_w = (tab_sci.0 + tab_sci.2) - tab_basic.0 + 4;
    let track_r = adwaita::RADIUS_SM;
    sc.fill_rounded_rect(PAD, 8, track_w, 26, track_r, accent.bg_sidebar, 255);
    sc.stroke_rounded_rect(PAD, 8, track_w, 26, track_r, accent.border_hairline, 200);

    // Sliding active tab indicator pill
    let ind_x = app.springs.get_or(S_TAB_X, match app.mode {
        CalcMode::Basic => tab_basic.0 as f32,
        CalcMode::Scientific => tab_sci.0 as f32,
    }).round() as i32;
    let ind_w = app.springs.get_or(S_TAB_W, match app.mode {
        CalcMode::Basic => tab_basic.2 as f32,
        CalcMode::Scientific => tab_sci.2 as f32,
    }).round() as i32;
    let ind_w = ind_w.max(12);
    let ind_x = ind_x.clamp(PAD + 2, (PAD + track_w - 2 - ind_w).max(PAD + 2));
    let ind_fill = if app.hover == HoverZone::ModeTab(app.mode) {
        accent.hover
    } else {
        accent.primary
    };
    sc.fill_rounded_rect(ind_x, 10, ind_w, 22, 7, ind_fill, 255);

    for (mode, rect, label) in [
        (CalcMode::Basic, tab_basic, "Basic"),
        (CalcMode::Scientific, tab_sci, "Scientific"),
    ] {
        let active = app.mode == mode;
        let hover = app.hover == HoverZone::ModeTab(mode);
        let fg = if active {
            accent.on_primary
        } else if hover {
            accent.text_primary
        } else {
            accent.text_secondary
        };
        if !active && hover {
            sc.fill_rounded_rect(rect.0, rect.1, rect.2, rect.3, 7, accent.surface_active, 160);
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
    let hp = (app.springs.get(S_HIST_BTN).clamp(0.0, 1.0) * 1.5).round() as i32;
    let cp = (app.springs.get(S_COPY_BTN).clamp(0.0, 1.0) * 1.5).round() as i32;
    draw_icon_btn(
        sc,
        fonts,
        Rect::new(hist_r.0 + hp, hist_r.1 + hp, hist_r.2 - hp * 2, hist_r.3 - hp * 2),
        "",
        Symbol::Timer,
        app.hover == HoverZone::HistoryBtn,
        app.show_history,
        accent,
    );
    draw_icon_btn(
        sc,
        fonts,
        Rect::new(copy_r.0 + cp, copy_r.1 + cp, copy_r.2 - cp * 2, copy_r.3 - cp * 2),
        "",
        Symbol::Copy,
        app.hover == HoverZone::CopyBtn,
        false,
        accent,
    );

    // Display Card (Libadwaita 12px surface with 1px hairline border)
    let (disp_r, keypad_r, strip_y) = body_rects(app.mode, lw, lh);
    let (dx, dy, dw, dh) = disp_r;
    sc.fill_rounded_rect(dx, dy, dw, dh, adwaita::RADIUS_MD, accent.input_bg, 255);
    sc.stroke_rounded_rect(dx, dy, dw, dh, adwaita::RADIUS_MD, accent.border_hairline, 210);

    let inner_max_w = dw - 28;
    if app.copied_until.is_some_and(|t| Instant::now() < t) {
        sc.fill_rounded_rect(dx + 12, dy + 10, 56, 20, adwaita::RADIUS_XS, accent.soft_bg, 255);
        sc.draw_text_bold(fonts, "Copied", dx + 19, dy + 24, 10.5, accent.soft_fg);
    } else if app.mode == CalcMode::Scientific && app.env.memory != 0.0 {
        sc.fill_rounded_rect(dx + 12, dy + 10, 22, 20, adwaita::RADIUS_XS, accent.soft_bg, 255);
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
    let pop = app.springs.get(S_RESULT_POP).clamp(-0.3, 1.25);
    let main_fitted = fit_right_text(sc, fonts, &main_txt, main_px, true, inner_max_w);
    let mut anim_px = (main_px * (1.0 + pop * 0.10)).clamp(14.0, 44.0);
    if anim_px > main_px && sc.measure_text_bold(fonts, &main_fitted, anim_px) > inner_max_w {
        let base_w = sc.measure_text_bold(fonts, &main_fitted, main_px).max(1) as f32;
        let max_px = (main_px * (inner_max_w as f32 / base_w)).max(main_px);
        anim_px = anim_px.min(max_px);
        while anim_px > main_px && sc.measure_text_bold(fonts, &main_fitted, anim_px) > inner_max_w {
            anim_px = (anim_px - 0.5).max(main_px);
        }
    }
    let main_w = sc.measure_text_bold(fonts, &main_fitted, anim_px);
    let base_y = if app.live_preview.is_some() {
        dy + dh - 28
    } else {
        dy + dh - 22
    };
    let main_y = base_y - (pop * 4.0).round() as i32;
    sc.draw_text_bold(fonts, &main_fitted, dx + dw - 14 - main_w, main_y, anim_px, accent.text_primary);

    if let Some(ref preview) = app.live_preview {
        let ptxt = format!("= {}", preview);
        let pfitted = fit_right_text(sc, fonts, &ptxt, 12.5, false, inner_max_w);
        let pw = sc.measure_text(fonts, &pfitted, 12.5);
        sc.draw_text(fonts, &pfitted, dx + dw - 14 - pw, dy + dh - 10, 12.5, accent.text_secondary);
    }

    // Scientific toolbar strip (Scientific mode only)
    if app.mode == CalcMode::Scientific {
        let (angle_r, sec_r, mem_rs) = strip_rects(strip_y, lw);
        let ap = (app.springs.get(S_ANGLE_BTN).clamp(0.0, 1.0) * 1.5).round() as i32;
        let sp = (app.springs.get(S_SECOND_BTN).clamp(0.0, 1.0) * 1.5).round() as i32;
        draw_btn(
            sc,
            fonts,
            angle_r.0 + ap,
            angle_r.1 + ap,
            angle_r.2 - ap * 2,
            angle_r.3 - ap * 2,
            app.env.angle.label(),
            app.hover == HoverZone::AngleBtn,
            false,
            accent,
        );
        draw_btn(
            sc,
            fonts,
            sec_r.0 + sp,
            sec_r.1 + sp,
            sec_r.2 - sp * 2,
            sec_r.3 - sp * 2,
            "2nd",
            app.hover == HoverZone::SecondBtn,
            app.second_fn,
            accent,
        );
        for (i, &mr) in mem_rs.iter().enumerate() {
            let dimmed = (i == 0 || i == 1) && app.env.memory == 0.0;
            let hov = app.hover == HoverZone::MemBtn(i);
            let pt = app.springs.get(S_MEM_BASE + i as u64).clamp(0.0, 1.2);
            let inset = (pt.max(0.0) * 2.0).round() as i32;
            let rad = (adwaita::RADIUS_SM - if pt > 0.2 { 2 } else { 0 }).max(5);
            let (bg, brd, fg) = if app.pressed == Some(HoverZone::MemBtn(i)) {
                (accent.surface_active, accent.border_subtle, accent.text_primary)
            } else if hov && !dimmed {
                (state_layer(accent.surface_elevated, accent.text_primary, 8), accent.border_subtle, accent.text_primary)
            } else {
                (
                    accent.surface_elevated,
                    accent.border_hairline,
                    if dimmed { accent.text_muted } else { accent.text_secondary },
                )
            };
            sc.fill_rounded_rect(mr.0 + inset, mr.1 + inset, mr.2 - inset * 2, mr.3 - inset * 2, rad, bg, 255);
            sc.stroke_rounded_rect(mr.0 + inset, mr.1 + inset, mr.2 - inset * 2, mr.3 - inset * 2, rad, brd, 170);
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

    // Keypads: crisp Adwaita 9px rounded key grid with spring press squish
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
                let pt = app.springs.get(S_SCI_BASE + idx as u64).clamp(0.0, 1.2);
                let inset = (pt.max(0.0) * 2.5).round() as i32;
                let rad = (adwaita::RADIUS_SM - (pt.max(0.0) * 2.0).round() as i32).max(6);
                let (bg, brd, fg) = if press {
                    (accent.surface_active, accent.border_subtle, accent.text_primary)
                } else if hov {
                    (state_layer(accent.surface_elevated, accent.text_primary, 8), accent.border_subtle, accent.text_primary)
                } else {
                    (accent.surface_elevated, accent.border_hairline, accent.text_secondary)
                };
                sc.fill_rounded_rect(cx + inset, ry + inset, cw - inset * 2, rh - inset * 2, rad, bg, 255);
                sc.stroke_rounded_rect(cx + inset, ry + inset, cw - inset * 2, rh - inset * 2, rad, brd, 170);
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
            let pt = app.springs.get(S_BASIC_BASE + idx as u64).clamp(0.0, 1.2);
            let inset = (pt.max(0.0) * 2.5).round() as i32;
            let rad = (adwaita::RADIUS_SM - (pt.max(0.0) * 2.0).round() as i32).max(6);
            let (kx, ky, kw, kh) = (cx + inset, ry + inset, cw - inset * 2, rh - inset * 2);

            match spec.kind {
                BasicKind::Equals => {
                    let bg = if press {
                        accent.dark
                    } else if hov {
                        accent.hover
                    } else {
                        accent.primary
                    };
                    sc.fill_rounded_rect(kx, ky, kw, kh, rad, bg, 255);
                    sc.draw_top_specular(kx, ky, kw, rad, 0xFFFFFF, 26);
                    let tw = sc.measure_text_bold(fonts, label, 20.0);
                    sc.draw_text_bold(fonts, label, cx + (cw - tw) / 2, ry + (rh + 13) / 2, 20.0, accent.on_primary);
                }
                BasicKind::Operator => {
                    let (bg, fg) = if accent.is_light() {
                        let fg_base = accent.text_primary;
                        if press {
                            (state_layer(accent.soft_bg, fg_base, 14), fg_base)
                        } else if hov {
                            (state_layer(accent.soft_bg, fg_base, 8), fg_base)
                        } else {
                            (accent.soft_bg, fg_base)
                        }
                    } else if press {
                        (state_layer(accent.soft_bg, 0x000000, 20), accent.soft_fg)
                    } else if hov {
                        (state_layer(accent.soft_bg, 0x000000, 12), accent.soft_fg)
                    } else {
                        (accent.soft_bg, accent.soft_fg)
                    };
                    sc.fill_rounded_rect(kx, ky, kw, kh, rad, bg, 255);
                    sc.stroke_rounded_rect(kx, ky, kw, kh, rad, accent.border_hairline, 120);
                    let tw = sc.measure_text_bold(fonts, label, 18.0);
                    sc.draw_text_bold(fonts, label, cx + (cw - tw) / 2, ry + (rh + 12) / 2, 18.0, fg);
                }
                BasicKind::Utility => {
                    let is_clear = label == "C" || label == "AC";
                    let (bg, fg) = if is_clear {
                        if press {
                            (state_layer(accent.tertiary_bg, accent.tertiary_fg, 16), accent.tertiary_fg)
                        } else if hov {
                            (state_layer(accent.tertiary_bg, accent.tertiary_fg, 10), accent.tertiary_fg)
                        } else {
                            (accent.tertiary_bg, accent.tertiary_fg)
                        }
                    } else if press {
                        (accent.surface_active, accent.text_primary)
                    } else if hov {
                        (state_layer(accent.surface_elevated, accent.text_primary, 10), accent.text_primary)
                    } else {
                        (accent.surface_elevated, accent.text_secondary)
                    };
                    sc.fill_rounded_rect(kx, ky, kw, kh, rad, bg, 255);
                    sc.stroke_rounded_rect(kx, ky, kw, kh, rad, accent.border_hairline, 150);
                    let px = if is_clear { 14.0 } else { 15.5 };
                    let tw = sc.measure_text_bold(fonts, label, px);
                    sc.draw_text_bold(fonts, label, cx + (cw - tw) / 2, ry + (rh + 10) / 2, px, fg);
                }
                BasicKind::Digit => {
                    let (bg, fg) = if press {
                        (accent.surface_active, accent.text_primary)
                    } else if hov {
                        (state_layer(accent.surface_elevated, accent.text_primary, 8), accent.text_primary)
                    } else {
                        (accent.surface_elevated, accent.text_primary)
                    };
                    sc.fill_rounded_rect(kx, ky, kw, kh, rad, bg, 255);
                    sc.stroke_rounded_rect(kx, ky, kw, kh, rad, accent.border_hairline, 160);
                    let px = if label == "±" { 15.5 } else { 16.5 };
                    let tw = sc.measure_text_bold(fonts, label, px);
                    sc.draw_text_bold(fonts, label, cx + (cw - tw) / 2, ry + (rh + 11) / 2, px, fg);
                }
            }
        }
    }

    // Slide-over History panel (12px radius, 9px rows) animated via S_HIST spring
    let hist_t = app.springs.get(S_HIST).clamp(0.0, 1.0);
    if app.show_history || hist_t > 0.005 {
        let base_ov = history_overlay_rect(disp_r, lw, lh);
        let dy = ((1.0 - hist_t) * 24.0).round() as i32;
        let ov = (base_ov.0, base_ov.1 + dy, base_ov.2, base_ov.3);
        let bg_a = (hist_t * 252.0).round().clamp(0.0, 255.0) as u8;
        let brd_a = (hist_t * 220.0).round().clamp(0.0, 255.0) as u8;
        let txt_pct = (hist_t * 100.0).round().clamp(0.0, 100.0) as u32;
        let fg_primary = state_layer(accent.bg_sidebar, accent.text_primary, txt_pct);
        let fg_secondary = state_layer(accent.bg_sidebar, accent.text_secondary, txt_pct);
        let fg_muted = state_layer(accent.bg_sidebar, accent.text_secondary, txt_pct);

        let shadow_alpha = if accent.is_light() { 42.0 } else { 70.0 };
        sc.fill_rounded_rect(ov.0, ov.1 + 3, ov.2, ov.3, adwaita::RADIUS_MD, 0x000000, (hist_t * shadow_alpha).round() as u8);
        sc.fill_rounded_rect(ov.0, ov.1, ov.2, ov.3, adwaita::RADIUS_MD, accent.bg_sidebar, bg_a);
        sc.stroke_rounded_rect(ov.0, ov.1, ov.2, ov.3, adwaita::RADIUS_MD, accent.border_subtle, brd_a);

        sc.draw_text_bold(fonts, "History", ov.0 + 16, ov.1 + 23, 13.0, fg_primary);
        let close_p = (app.springs.get(S_HIST_CLOSE).clamp(0.0, 1.0) * 1.5).round() as i32;
        let close_r = (ov.0 + ov.2 - 32 + close_p, ov.1 + 6 + close_p, 24 - close_p * 2, 24 - close_p * 2);
        let close_hov = app.hover == HoverZone::HistClose;
        if close_hov && hist_t > 0.1 {
            sc.fill_circle(
                close_r.0 + close_r.2 / 2,
                close_r.1 + close_r.3 / 2,
                (close_r.2 as f32 / 2.0).max(8.0),
                accent.surface_active,
                bg_a,
            );
        }
        draw_symbol(
            sc,
            Symbol::Close,
            close_r.0 + close_r.2 / 2,
            close_r.1 + close_r.3 / 2,
            (14 - close_p).max(10) as u32,
            if close_hov { fg_primary } else { fg_secondary },
        );

        if !app.history.is_empty() && hist_t > 0.05 {
            let clear_p = (app.springs.get(S_HIST_CLEAR).clamp(0.0, 1.0) * 1.5).round() as i32;
            let clear_r = (ov.0 + ov.2 - 86 + clear_p, ov.1 + 6 + clear_p, 48 - clear_p * 2, 24 - clear_p * 2);
            let clear_bg = if app.hover == HoverZone::HistClear && hist_t > 0.5 {
                accent.surface_active
            } else {
                accent.surface_elevated
            };
            sc.fill_rounded_rect(clear_r.0, clear_r.1, clear_r.2, clear_r.3, adwaita::RADIUS_SM, clear_bg, bg_a);
            sc.stroke_rounded_rect(clear_r.0, clear_r.1, clear_r.2, clear_r.3, adwaita::RADIUS_SM, accent.border_hairline, brd_a);
            draw_symbol(
                sc,
                Symbol::Delete,
                clear_r.0 + clear_r.2 / 2,
                clear_r.1 + clear_r.3 / 2,
                (14 - clear_p).max(10) as u32,
                if app.hover == HoverZone::HistClear { fg_primary } else { fg_secondary },
            );
        }

        sc.fill_rect(ov.0 + 12, ov.1 + 35, ov.2 - 24, 1, accent.border_hairline, brd_a);

        let list_y = ov.1 + 40;
        let row_h = 46;
        if app.history.is_empty() {
            if hist_t > 0.05 {
                let badge_bg = state_layer(accent.bg_sidebar, accent.soft_bg, txt_pct);
                let badge_fg = state_layer(accent.bg_sidebar, accent.primary, txt_pct);
                draw_icon_badge(
                    sc,
                    Rect::new(ov.0 + ov.2 / 2 - 18, ov.1 + ov.3 / 2 - 48, 36, 36),
                    Symbol::Calc,
                    true,
                    badge_bg,
                    badge_fg,
                    20,
                );
            }
            let msg = "No history yet";
            let mw = sc.measure_text(fonts, msg, 12.0);
            sc.draw_text(
                fonts,
                msg,
                ov.0 + (ov.2 - mw) / 2,
                ov.1 + ov.3 / 2 + 4,
                12.0,
                fg_muted,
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
                if app.hover == HoverZone::HistRow(idx) && hist_t > 0.5 {
                    sc.fill_rounded_rect(
                        ov.0 + 8,
                        ry,
                        row_w,
                        row_h - 4,
                        adwaita::RADIUS_SM,
                        accent.surface_elevated,
                        bg_a,
                    );
                }
                let e_disp = fit_right_text(sc, fonts, &format_display_expr(&entry.expr), 11.5, false, row_w - 16);
                let r_disp = fit_right_text(sc, fonts, &format!("= {}", entry.result), 14.5, true, row_w - 16);
                let ew = sc.measure_text(fonts, &e_disp, 11.5);
                let rw = sc.measure_text_bold(fonts, &r_disp, 14.5);
                sc.draw_text(fonts, &e_disp, ov.0 + ov.2 - 16 - ew, ry + 16, 11.5, fg_secondary);
                sc.draw_text_bold(fonts, &r_disp, ov.0 + ov.2 - 16 - rw, ry + 35, 14.5, fg_primary);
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
