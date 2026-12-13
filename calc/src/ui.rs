use crate::engine::{
    approx_fraction, eval_expr, eval_with_x, format_number, CalcEnv, NumFormat,
};
use crate::programmer::{BitOp, ProgrammerState, Radix};
use crate::solvers::{
    composite_simpson_integral, compute_stats, date_add, date_difference, find_roots_in_range,
    fmt_clean, numeric_derivative, solve_compound, solve_cubic, solve_loan, solve_matrix,
    solve_quadratic,
};
use crate::units::{convert, CATEGORIES};
use rustx_common::app::{draw_btn, draw_input, draw_pill, draw_primary_btn, draw_status_bar};
use rustx_common::gfx::{FontCache, ScaledCanvas};
use rustx_common::theme::{self as th, AccentPalette};
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

pub const TOP_H: i32 = 44;
pub const STATUS_H: i32 = 24;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum CalcMode {
    Scientific,
    Programmer,
    Graphing,
    Converter,
    FinanceDate,
    Solvers,
}

pub const MODES: &[(CalcMode, &str)] = &[
    (CalcMode::Scientific, "Scientific"),
    (CalcMode::Programmer, "Programmer"),
    (CalcMode::Graphing, "Graphing"),
    (CalcMode::Converter, "Converter"),
    (CalcMode::FinanceDate, "Finance & Date"),
    (CalcMode::Solvers, "Solvers"),
];

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum FinTab {
    Loan,
    Compound,
    Percent,
    Date,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum SolverTab {
    Equations,
    Matrix,
    Stats,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub expr: String,
    pub result: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum HoverZone {
    None,
    ModeTab(usize),
    HistoryToggle,
    CopyResult,
    // Scientific
    ExprInput,
    AngleBtn,
    FormatBtn,
    MemBtn(usize),
    SciKey(usize),
    MainKey(usize),
    HistRow(usize),
    // Programmer
    ProgWidthBtn,
    ProgSignBtn,
    ProgRadixRow(usize),
    ProgBit(u32),
    ProgKey(usize),
    // Graphing
    GraphFnInput(usize),
    GraphFnToggle(usize),
    GraphBoundInput(usize),
    GraphAction(usize),
    GraphCanvas,
    // Converter
    ConvCat(usize),
    ConvInput,
    ConvSwap,
    ConvFromRow(usize),
    ConvToRow(usize),
    // Finance & Date
    FinSubTab(usize),
    FinField(usize),
    // Solvers
    SolverSubTab(usize),
    SolverField(usize),
    SolverToggle(usize),
}

pub const GRAPH_COLORS: [u32; 4] = [0x3B82F6, 0x10B981, 0xF59E0B, 0xEC4899];

pub const SCI_KEYS: &[(&str, &str)] = &[
    ("sin", "sin("),
    ("cos", "cos("),
    ("tan", "tan("),
    ("asin", "asin("),
    ("acos", "acos("),
    ("atan", "atan("),
    ("ln", "ln("),
    ("log", "log("),
    ("log2", "log2("),
    ("e^x", "exp("),
    ("x^2", "^2"),
    ("x^3", "^3"),
    ("sqrt", "sqrt("),
    ("cbrt", "cbrt("),
    ("x^y", "^"),
    ("n!", "!"),
    ("gamma", "gamma("),
    ("ncr", "ncr("),
    ("gcd", "gcd("),
    ("1/x", "1/("),
    ("pi", "pi"),
    ("e", "e"),
    ("phi", "phi"),
    ("abs", "abs("),
    ("ans", "ans"),
];

pub const MAIN_KEYS: &[&str] = &[
    "C", "<-", "(", ")", "%",
    "7", "8", "9", "/", "",
    "4", "5", "6", "*", "",
    "1", "2", "3", "-", "",
    "0", ".", "+/-", "+", "=",
];

pub struct ProgKey {
    pub label: &'static str,
    pub col: usize,
    pub row: usize,
}

pub const PROG_KEYS: &[ProgKey] = &[
    ProgKey { label: "A", col: 0, row: 0 }, ProgKey { label: "B", col: 1, row: 0 }, ProgKey { label: "C", col: 2, row: 0 }, ProgKey { label: "D", col: 3, row: 0 }, ProgKey { label: "AND", col: 4, row: 0 }, ProgKey { label: "OR", col: 5, row: 0 },
    ProgKey { label: "E", col: 0, row: 1 }, ProgKey { label: "F", col: 1, row: 1 }, ProgKey { label: "7", col: 2, row: 1 }, ProgKey { label: "8", col: 3, row: 1 }, ProgKey { label: "9", col: 4, row: 1 }, ProgKey { label: "XOR", col: 5, row: 1 },
    ProgKey { label: "NOT", col: 0, row: 2 }, ProgKey { label: "NAND", col: 1, row: 2 }, ProgKey { label: "4", col: 2, row: 2 }, ProgKey { label: "5", col: 3, row: 2 }, ProgKey { label: "6", col: 4, row: 2 }, ProgKey { label: "NOR", col: 5, row: 2 },
    ProgKey { label: "<<", col: 0, row: 3 }, ProgKey { label: ">>", col: 1, row: 3 }, ProgKey { label: "1", col: 2, row: 3 }, ProgKey { label: "2", col: 3, row: 3 }, ProgKey { label: "3", col: 4, row: 3 }, ProgKey { label: "CLR", col: 5, row: 3 },
    ProgKey { label: "ROL", col: 0, row: 4 }, ProgKey { label: "ROR", col: 1, row: 4 }, ProgKey { label: "BSWP", col: 2, row: 4 }, ProgKey { label: "0", col: 3, row: 4 }, ProgKey { label: "<-", col: 4, row: 4 }, ProgKey { label: "=", col: 5, row: 4 },
];

pub struct CalcApp {
    pub mode: CalcMode,
    pub show_history: bool,
    pub hover: HoverZone,
    pub status_msg: Option<String>,

    // Scientific
    pub env: CalcEnv,
    pub expr: String,
    pub expr_focused: bool,
    pub last_result: String,
    pub last_frac: Option<String>,
    pub last_error: Option<String>,
    pub history: Vec<HistoryEntry>,

    // Programmer
    pub prog: ProgrammerState,

    // Graphing
    pub graph_fns: [String; 4],
    pub graph_enabled: [bool; 4],
    pub graph_active: usize,
    pub graph_focus: Option<usize>, // 0..3 fn, 10=a, 11=b
    pub graph_cx: f64,
    pub graph_cy: f64,
    pub graph_ppu: f64, // pixels per unit
    pub graph_panning: bool,
    pub graph_last_mouse: (i32, i32),
    pub graph_hover_px: Option<(i32, i32)>,
    pub int_a: String,
    pub int_b: String,
    pub graph_note: String,

    // Converter
    pub conv_cat: usize,
    pub conv_from: usize,
    pub conv_to: usize,
    pub conv_val: String,
    pub conv_focused: bool,

    // Finance & Date
    pub fin_tab: FinTab,
    pub fin_focus: usize,
    pub fin_fields: [String; 4],

    // Solvers
    pub solver_tab: SolverTab,
    pub solver_focus: usize,
    pub eq_cubic: bool,
    pub eq_coeffs: [String; 4], // a, b, c, d
    pub mat_3x3: bool,
    pub mat_vals: [String; 12], // 3x3 A (0..8) + 3 b (9..11)
    pub stats_input: String,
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

impl CalcApp {
    pub fn new() -> Self {
        let mut s = Self {
            mode: CalcMode::Scientific,
            show_history: true,
            hover: HoverZone::None,
            status_msg: None,
            env: CalcEnv::default(),
            expr: "sin(30) + sqrt(16) + 2^3".into(),
            expr_focused: true,
            last_result: "12.5".into(),
            last_frac: Some("25 / 2".into()),
            last_error: None,
            history: load_history(),
            prog: ProgrammerState::default(),
            graph_fns: [
                "sin(x)".into(),
                "x^2 / 4 - 2".into(),
                "cos(2*x)".into(),
                String::new(),
            ],
            graph_enabled: [true, true, false, false],
            graph_active: 0,
            graph_focus: None,
            graph_cx: 0.0,
            graph_cy: 0.0,
            graph_ppu: 44.0,
            graph_panning: false,
            graph_last_mouse: (0, 0),
            graph_hover_px: None,
            int_a: "0".into(),
            int_b: "3.14159".into(),
            graph_note: String::new(),
            conv_cat: 0,
            conv_from: 6, // Kilometer
            conv_to: 10,  // Mile
            conv_val: "10".into(),
            conv_focused: true,
            fin_tab: FinTab::Loan,
            fin_focus: 0,
            fin_fields: ["250000".into(), "5.5".into(), "360".into(), "12".into()],
            solver_tab: SolverTab::Equations,
            solver_focus: 0,
            eq_cubic: false,
            eq_coeffs: ["1".into(), "-5".into(), "6".into(), "0".into()],
            mat_3x3: false,
            mat_vals: [
                "2".into(), "1".into(), "0".into(),
                "1".into(), "3".into(), "0".into(),
                "0".into(), "0".into(), "1".into(),
                "5".into(), "10".into(), "1".into(),
            ],
            stats_input: "12, 15, 18, 22, 22, 25, 31, 40".into(),
        };
        s.preview_eval();
        s
    }

    pub fn preview_eval(&mut self) {
        if self.expr.trim().is_empty() {
            self.last_result = "0".into();
            self.last_frac = None;
            self.last_error = None;
            return;
        }
        let saved_ans = self.env.ans;
        let saved_vars = self.env.vars.clone();
        match eval_expr(&self.expr, &mut self.env) {
            Ok((v, _)) => {
                self.last_result = format_number(v, self.env.format);
                self.last_frac = approx_fraction(v, 1000).map(|(n, d)| format!("{} / {}", n, d));
                self.last_error = None;
                self.env.ans = saved_ans;
                self.env.vars = saved_vars;
            }
            Err(e) => {
                self.last_error = Some(e);
            }
        }
    }

    pub fn commit_eval(&mut self) {
        let ex = self.expr.trim().to_string();
        if ex.is_empty() {
            return;
        }
        match eval_expr(&ex, &mut self.env) {
            Ok((v, assigned)) => {
                let res_str = format_number(v, self.env.format);
                self.last_result = res_str.clone();
                self.last_frac = approx_fraction(v, 1000).map(|(n, d)| format!("{} / {}", n, d));
                self.last_error = None;
                self.history.insert(0, HistoryEntry { expr: ex, result: res_str.clone() });
                self.history.truncate(40);
                save_history(&self.history);
                if let Some(var) = assigned {
                    self.status_msg = Some(format!("Assigned {} = {}", var, res_str));
                }
            }
            Err(e) => {
                self.last_error = Some(e);
            }
        }
    }

    pub fn copy_text_for_current_mode(&self) -> String {
        match self.mode {
            CalcMode::Scientific => self.last_result.clone(),
            CalcMode::Programmer => self.prog.format_in_radix(self.prog.current_u64(), self.prog.radix),
            CalcMode::Graphing => {
                if !self.graph_note.is_empty() {
                    self.graph_note.clone()
                } else {
                    self.graph_fns[self.graph_active].clone()
                }
            }
            CalcMode::Converter => {
                let v: f64 = self.conv_val.trim().parse().unwrap_or(0.0);
                format_number(convert(self.conv_cat, self.conv_from, self.conv_to, v), NumFormat::Auto)
            }
            CalcMode::FinanceDate | CalcMode::Solvers => self.solve_summary_copy_text(),
        }
    }

    fn solve_summary_copy_text(&self) -> String {
        match self.mode {
            CalcMode::FinanceDate => match self.fin_tab {
                FinTab::Loan => {
                    let p = self.fin_fields[0].parse().unwrap_or(0.0);
                    let r = self.fin_fields[1].parse().unwrap_or(0.0);
                    let n = self.fin_fields[2].parse().unwrap_or(12.0);
                    let res = solve_loan(p, r, n);
                    format!("{:.2}", res.monthly)
                }
                FinTab::Compound => {
                    let p = self.fin_fields[0].parse().unwrap_or(0.0);
                    let mc = self.fin_fields[1].parse().unwrap_or(0.0);
                    let r = self.fin_fields[2].parse().unwrap_or(0.0);
                    let y = self.fin_fields[3].parse().unwrap_or(1.0);
                    format!("{:.2}", solve_compound(p, mc, r, y, 12.0).future_value)
                }
                FinTab::Percent => {
                    let base: f64 = self.fin_fields[0].parse().unwrap_or(0.0);
                    let pct: f64 = self.fin_fields[1].parse().unwrap_or(0.0);
                    format!("{:.2}", base * (1.0 + pct / 100.0))
                }
                FinTab::Date => date_difference(&self.fin_fields[0], &self.fin_fields[1])
                    .map(|d| format!("{} days", d.days))
                    .unwrap_or_default(),
            },
            CalcMode::Solvers => match self.solver_tab {
                SolverTab::Equations => self.equation_lines().join(" ; "),
                SolverTab::Matrix => self.matrix_summary(),
                SolverTab::Stats => compute_stats(&self.stats_input)
                    .map(|st| format!("mean={}, median={}, sd={}", fmt_clean(st.mean), fmt_clean(st.median), fmt_clean(st.sample_sd)))
                    .unwrap_or_default(),
            },
            _ => String::new(),
        }
    }

    pub fn equation_lines(&self) -> Vec<String> {
        let a: f64 = self.eq_coeffs[0].trim().parse().unwrap_or(0.0);
        let b: f64 = self.eq_coeffs[1].trim().parse().unwrap_or(0.0);
        let c: f64 = self.eq_coeffs[2].trim().parse().unwrap_or(0.0);
        let d: f64 = self.eq_coeffs[3].trim().parse().unwrap_or(0.0);
        if self.eq_cubic {
            solve_cubic(a, b, c, d)
        } else {
            solve_quadratic(a, b, c)
        }
    }

    pub fn matrix_result(&self) -> Result<(f64, Vec<Vec<f64>>, Vec<Vec<f64>>, Vec<f64>), String> {
        let n = if self.mat_3x3 { 3 } else { 2 };
        let mut a = vec![vec![0.0; n]; n];
        let mut rhs = vec![0.0; n];
        for r in 0..n {
            for c in 0..n {
                a[r][c] = self.mat_vals[r * 3 + c].trim().parse().unwrap_or(0.0);
            }
            rhs[r] = self.mat_vals[9 + r].trim().parse().unwrap_or(0.0);
        }
        solve_matrix(n, &a, &rhs)
    }

    pub fn matrix_summary(&self) -> String {
        match self.matrix_result() {
            Ok((det, _, _, sol)) => {
                let xs: Vec<String> = sol.iter().enumerate().map(|(i, v)| format!("x{}={}", i + 1, fmt_clean(*v))).collect();
                format!("det={} | {}", fmt_clean(det), xs.join(", "))
            }
            Err(e) => e,
        }
    }

    pub fn switch_fin_tab(&mut self, tab: FinTab) {
        self.fin_tab = tab;
        self.fin_focus = 0;
        self.fin_fields = match tab {
            FinTab::Loan => ["250000".into(), "5.5".into(), "360".into(), "12".into()],
            FinTab::Compound => ["10000".into(), "250".into(), "7.0".into(), "15".into()],
            FinTab::Percent => ["120".into(), "18".into(), "20".into(), "3".into()],
            FinTab::Date => [
                chrono::Local::now().format("%Y-%m-%d").to_string(),
                "2027-01-01".into(),
                "30".into(),
                "0".into(),
            ],
        };
    }

    pub fn press_sci_key(&mut self, idx: usize) {
        if let Some(&(_, ins)) = SCI_KEYS.get(idx) {
            self.expr.push_str(ins);
            self.preview_eval();
        }
    }

    pub fn press_main_key(&mut self, idx: usize) {
        let Some(&lbl) = MAIN_KEYS.get(idx) else { return };
        if lbl.is_empty() {
            return;
        }
        match lbl {
            "C" => {
                self.expr.clear();
                self.preview_eval();
            }
            "<-" => {
                self.expr.pop();
                self.preview_eval();
            }
            "+/-" => {
                if self.expr.starts_with("-(") && self.expr.ends_with(')') {
                    self.expr = self.expr[2..self.expr.len() - 1].to_string();
                } else if !self.expr.is_empty() {
                    self.expr = format!("-({})", self.expr);
                }
                self.preview_eval();
            }
            "=" => self.commit_eval(),
            tok => {
                self.expr.push_str(tok);
                self.preview_eval();
            }
        }
    }

    pub fn press_prog_key(&mut self, idx: usize) {
        let Some(k) = PROG_KEYS.get(idx) else { return };
        match k.label {
            "A" | "B" | "C" | "D" | "E" | "F" | "0" | "1" | "2" | "3" | "4" | "5" | "6" | "7"
            | "8" | "9" => {
                if let Some(ch) = k.label.chars().next() {
                    self.prog.push_digit(ch);
                }
            }
            "CLR" => {
                self.prog.pending = None;
                self.prog.set_val(0);
            }
            "<-" => self.prog.backspace(),
            "=" => self.prog.commit_equals(),
            "AND" => self.prog.apply_binary(BitOp::And),
            "OR" => self.prog.apply_binary(BitOp::Or),
            "XOR" => self.prog.apply_binary(BitOp::Xor),
            "NAND" => self.prog.apply_binary(BitOp::Nand),
            "NOR" => self.prog.apply_binary(BitOp::Nor),
            "<<" => self.prog.apply_binary(BitOp::Shl),
            ">>" => self.prog.apply_binary(BitOp::Shr),
            "NOT" => {
                let v = !self.prog.current_u64();
                self.prog.set_val(v);
            }
            "ROL" => self.prog.rol1(),
            "ROR" => self.prog.ror1(),
            "BSWP" => self.prog.bswap(),
            _ => {}
        }
    }

    pub fn graph_canvas_rect(&self, win_w: i32, win_h: i32) -> (i32, i32, i32, i32) {
        let side_w = 250;
        (side_w + 8, TOP_H + 8, (win_w - side_w - 20).max(200), (win_h - TOP_H - STATUS_H - 16).max(200))
    }

    pub fn graph_analyze(&mut self, action: usize, win_w: i32, win_h: i32) {
        let expr = self.graph_fns[self.graph_active].clone();
        match action {
            0 => {
                let a = self.int_a.trim().parse::<f64>().unwrap_or(0.0);
                let b = self.int_b.trim().parse::<f64>().unwrap_or(1.0);
                match composite_simpson_integral(&expr, a, b, 150, &self.env) {
                    Ok(v) => self.graph_note = format!("Integral f{}(x) [{}, {}] = {}", self.graph_active + 1, a, b, fmt_clean(v)),
                    Err(e) => self.graph_note = e,
                }
            }
            1 => {
                let (_, _, gw, _) = self.graph_canvas_rect(win_w, win_h);
                let half_w = (gw as f64 / 2.0) / self.graph_ppu;
                let roots = find_roots_in_range(&expr, self.graph_cx - half_w, self.graph_cx + half_w, &self.env);
                if roots.is_empty() {
                    self.graph_note = format!("No roots found for f{}(x) in view", self.graph_active + 1);
                } else {
                    let s: Vec<String> = roots.iter().take(6).map(|r| fmt_clean(*r)).collect();
                    self.graph_note = format!("Roots f{}(x)=0: {}", self.graph_active + 1, s.join(", "));
                }
            }
            2 => self.graph_ppu = (self.graph_ppu * 1.35).clamp(6.0, 400.0),
            3 => self.graph_ppu = (self.graph_ppu / 1.35).clamp(6.0, 400.0),
            4 => {
                self.graph_cx = 0.0;
                self.graph_cy = 0.0;
                self.graph_ppu = 44.0;
                self.graph_note.clear();
            }
            _ => {}
        }
    }
}

pub fn hit_test_calc(app: &CalcApp, lx: i32, ly: i32, win_w: i32, win_h: i32) -> HoverZone {
    if ly < TOP_H {
        let mut mx = 10;
        for (i, &(_, lbl)) in MODES.iter().enumerate() {
            let w = (lbl.len() as i32 * 7 + 20).clamp(68, 128);
            if lx >= mx && lx <= mx + w && ly >= 9 && ly <= 35 {
                return HoverZone::ModeTab(i);
            }
            mx += w + 5;
        }
        if lx >= win_w - 64 && lx <= win_w - 10 && ly >= 9 && ly <= 35 {
            return HoverZone::CopyResult;
        }
        if app.mode == CalcMode::Scientific && lx >= win_w - 126 && lx <= win_w - 70 && ly >= 9 && ly <= 35 {
            return HoverZone::HistoryToggle;
        }
        return HoverZone::None;
    }

    match app.mode {
        CalcMode::Scientific => {
            let hist_w = if app.show_history && win_w > 700 { 228 } else { 0 };
            let main_w = win_w - hist_w - 24;
            if hist_w > 0 && lx >= win_w - hist_w {
                let ry0 = TOP_H + 40;
                if ly >= ry0 {
                    let row = ((ly - ry0) / 42) as usize;
                    if row < app.history.len() {
                        return HoverZone::HistRow(row);
                    }
                }
                return HoverZone::None;
            }
            if lx >= 12 && lx <= 12 + main_w && ly >= TOP_H + 10 && ly <= TOP_H + 54 {
                return HoverZone::ExprInput;
            }
            if ly >= TOP_H + 102 && ly <= TOP_H + 128 {
                if lx >= 18 && lx <= 74 {
                    return HoverZone::AngleBtn;
                }
                if lx >= 80 && lx <= 138 {
                    return HoverZone::FormatBtn;
                }
                let mx0 = 150;
                for m in 0..5 {
                    let bx = mx0 + (m as i32) * 42;
                    if lx >= bx && lx <= bx + 38 {
                        return HoverZone::MemBtn(m);
                    }
                }
            }
            let ky0 = TOP_H + 138;
            let kh = (win_h - STATUS_H - ky0 - 10).max(200);
            let sci_w = (main_w as f32 * 0.49) as i32;
            let gap = 10;
            let right_x = 12 + sci_w + gap;
            let right_w = (main_w - sci_w - gap).max(160);

            if lx >= 12 && lx <= 12 + sci_w && ly >= ky0 && ly <= ky0 + kh {
                let cw = sci_w / 5;
                let rh = kh / 5;
                let col = ((lx - 12) / cw).clamp(0, 4) as usize;
                let row = ((ly - ky0) / rh).clamp(0, 4) as usize;
                return HoverZone::SciKey(row * 5 + col);
            }
            if lx >= right_x && lx <= right_x + right_w && ly >= ky0 && ly <= ky0 + kh {
                let cw = right_w / 5;
                let rh = kh / 5;
                let col = ((lx - right_x) / cw).clamp(0, 4) as usize;
                let row = ((ly - ky0) / rh).clamp(0, 4) as usize;
                let idx = row * 5 + col;
                if MAIN_KEYS.get(idx).map(|s| !s.is_empty()).unwrap_or(false) {
                    return HoverZone::MainKey(idx);
                }
                // Tall '=' button spanning right-most column on row 3..4
                if col == 4 && row >= 1 {
                    if row >= 3 {
                        return HoverZone::MainKey(24);
                    }
                }
            }
        }
        CalcMode::Programmer => {
            if lx >= 14 && lx <= 104 && ly >= TOP_H + 10 && ly <= TOP_H + 36 {
                return HoverZone::ProgWidthBtn;
            }
            if lx >= 112 && lx <= 198 && ly >= TOP_H + 10 && ly <= TOP_H + 36 {
                return HoverZone::ProgSignBtn;
            }
            for i in 0..4 {
                let ry = TOP_H + 44 + (i as i32) * 28;
                if lx >= 14 && lx <= win_w - 14 && ly >= ry && ly <= ry + 24 {
                    return HoverZone::ProgRadixRow(i);
                }
            }
            let grid_y = TOP_H + 166;
            let nibble_w = ((win_w - 40) / 4).max(96);
            for r in 0..4 {
                let ry = grid_y + (r as i32) * 38;
                for nib in 0..4 {
                    let nx = 14 + (nib as i32) * (nibble_w + 4);
                    let bw = (nibble_w - 12) / 4;
                    for b in 0..4 {
                        let bx = nx + (b as i32) * (bw + 2);
                        if lx >= bx && lx <= bx + bw && ly >= ry && ly <= ry + 24 {
                            let bit = 63 - (r * 16 + nib * 4 + b) as u32;
                            return HoverZone::ProgBit(bit);
                        }
                    }
                }
            }
            let kp_y = grid_y + 164;
            let kp_h = (win_h - STATUS_H - kp_y - 10).max(150);
            let cw = (win_w - 28) / 6;
            let rh = kp_h / 5;
            for (idx, k) in PROG_KEYS.iter().enumerate() {
                let bx = 14 + (k.col as i32) * cw;
                let by = kp_y + (k.row as i32) * rh;
                if lx >= bx && lx <= bx + cw - 4 && ly >= by && ly <= by + rh - 4 {
                    return HoverZone::ProgKey(idx);
                }
            }
        }
        CalcMode::Graphing => {
            let (gx, gy, gw, gh) = app.graph_canvas_rect(win_w, win_h);
            if lx >= gx && lx < gx + gw && ly >= gy && ly < gy + gh {
                return HoverZone::GraphCanvas;
            }
            for i in 0..4 {
                let fy = TOP_H + 14 + (i as i32) * 42;
                if lx >= 12 && lx <= 36 && ly >= fy + 3 && ly <= fy + 27 {
                    return HoverZone::GraphFnToggle(i);
                }
                if lx >= 42 && lx <= 246 && ly >= fy && ly <= fy + 30 {
                    return HoverZone::GraphFnInput(i);
                }
            }
            let ay = TOP_H + 206;
            if lx >= 12 && lx <= 122 && ly >= ay && ly <= ay + 28 {
                return HoverZone::GraphBoundInput(10);
            }
            if lx >= 132 && lx <= 244 && ly >= ay && ly <= ay + 28 {
                return HoverZone::GraphBoundInput(11);
            }
            let act_y = ay + 38;
            let btns = [(12, act_y, 112, 0), (132, act_y, 112, 1), (12, act_y + 34, 72, 2), (90, act_y + 34, 72, 3), (168, act_y + 34, 76, 4)];
            for (bx, by, bw, id) in btns {
                if lx >= bx && lx <= bx + bw && ly >= by && ly <= by + 28 {
                    return HoverZone::GraphAction(id);
                }
            }
        }
        CalcMode::Converter => {
            let mut cx = 12;
            let mut cy = TOP_H + 10;
            for (i, cat) in CATEGORIES.iter().enumerate() {
                let w = (cat.name.len() as i32 * 7 + 20).clamp(58, 108);
                if cx + w > win_w - 12 {
                    cx = 12;
                    cy += 30;
                }
                if lx >= cx && lx <= cx + w && ly >= cy && ly <= cy + 24 {
                    return HoverZone::ConvCat(i);
                }
                cx += w + 6;
            }
            let body_y = TOP_H + 78;
            if lx >= 14 && lx <= 220 && ly >= body_y && ly <= body_y + 32 {
                return HoverZone::ConvInput;
            }
            if lx >= 230 && lx <= 296 && ly >= body_y && ly <= body_y + 32 {
                return HoverZone::ConvSwap;
            }
            let list_y = body_y + 46;
            let col_w = ((win_w - 40) / 3).max(160);
            let units = CATEGORIES[app.conv_cat].units;
            for i in 0..units.len() {
                let ry = list_y + (i as i32) * 26;
                if ry + 24 > win_h - STATUS_H {
                    break;
                }
                if lx >= 14 && lx <= 14 + col_w && ly >= ry && ly <= ry + 24 {
                    return HoverZone::ConvFromRow(i);
                }
                if lx >= 24 + col_w && lx <= 24 + col_w * 2 && ly >= ry && ly <= ry + 24 {
                    return HoverZone::ConvToRow(i);
                }
            }
        }
        CalcMode::FinanceDate => {
            for i in 0..4 {
                let bx = 14 + (i as i32) * 142;
                if lx >= bx && lx <= bx + 134 && ly >= TOP_H + 10 && ly <= TOP_H + 36 {
                    return HoverZone::FinSubTab(i);
                }
            }
            for i in 0..4 {
                let fy = TOP_H + 62 + (i as i32) * 56;
                if lx >= 16 && lx <= 330 && ly >= fy + 16 && ly <= fy + 46 {
                    return HoverZone::FinField(i);
                }
            }
        }
        CalcMode::Solvers => {
            for i in 0..3 {
                let bx = 14 + (i as i32) * 150;
                if lx >= bx && lx <= bx + 142 && ly >= TOP_H + 10 && ly <= TOP_H + 36 {
                    return HoverZone::SolverSubTab(i);
                }
            }
            match app.solver_tab {
                SolverTab::Equations => {
                    if lx >= 16 && lx <= 176 && ly >= TOP_H + 52 && ly <= TOP_H + 78 {
                        return HoverZone::SolverToggle(0);
                    }
                    let count = if app.eq_cubic { 4 } else { 3 };
                    for i in 0..count {
                        let bx = 16 + (i as i32) * 108;
                        if lx >= bx && lx <= bx + 98 && ly >= TOP_H + 108 && ly <= TOP_H + 138 {
                            return HoverZone::SolverField(i);
                        }
                    }
                }
                SolverTab::Matrix => {
                    if lx >= 16 && lx <= 176 && ly >= TOP_H + 52 && ly <= TOP_H + 78 {
                        return HoverZone::SolverToggle(1);
                    }
                    let n = if app.mat_3x3 { 3 } else { 2 };
                    for r in 0..n {
                        for c in 0..n {
                            let bx = 16 + (c as i32) * 76;
                            let by = TOP_H + 110 + (r as i32) * 38;
                            if lx >= bx && lx <= bx + 68 && ly >= by && ly <= by + 30 {
                                return HoverZone::SolverField(r * 3 + c);
                            }
                        }
                        let rx = 16 + (n as i32) * 76 + 24;
                        let by = TOP_H + 110 + (r as i32) * 38;
                        if lx >= rx && lx <= rx + 76 && ly >= by && ly <= by + 30 {
                            return HoverZone::SolverField(9 + r);
                        }
                    }
                }
                SolverTab::Stats => {
                    if lx >= 16 && lx <= win_w - 16 && ly >= TOP_H + 74 && ly <= TOP_H + 108 {
                        return HoverZone::SolverField(0);
                    }
                }
            }
        }
    }
    HoverZone::None
}

pub fn draw_calc(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    app: &CalcApp,
    win_w: i32,
    win_h: i32,
    accent: AccentPalette,
) {
    sc.fill_rect(0, 0, win_w, win_h, th::BG_BASE, 255);

    // Top mode bar
    sc.fill_vgradient_rounded_rect(0, 0, win_w, TOP_H, 0, th::BG_HEADER, th::BG_SIDEBAR, 255);
    sc.fill_rect(0, TOP_H - 1, win_w, 1, th::BORDER_HAIRLINE, 255);
    let mut mx = 10;
    for (i, &(m, lbl)) in MODES.iter().enumerate() {
        let w = (lbl.len() as i32 * 7 + 20).clamp(68, 128);
        draw_pill(
            sc,
            fonts,
            mx,
            9,
            w,
            26,
            lbl,
            app.mode == m,
            app.hover == HoverZone::ModeTab(i),
            accent,
        );
        mx += w + 5;
    }
    if app.mode == CalcMode::Scientific {
        draw_btn(
            sc,
            fonts,
            win_w - 126,
            9,
            56,
            26,
            "Hist",
            app.hover == HoverZone::HistoryToggle,
            app.show_history,
            accent,
        );
    }
    draw_primary_btn(
        sc,
        fonts,
        win_w - 64,
        9,
        54,
        26,
        "Copy",
        app.hover == HoverZone::CopyResult,
        accent,
    );

    match app.mode {
        CalcMode::Scientific => draw_scientific(sc, fonts, app, win_w, win_h, accent),
        CalcMode::Programmer => draw_programmer(sc, fonts, app, win_w, win_h, accent),
        CalcMode::Graphing => draw_graphing(sc, fonts, app, win_w, win_h, accent),
        CalcMode::Converter => draw_converter(sc, fonts, app, win_w, win_h, accent),
        CalcMode::FinanceDate => draw_finance_date(sc, fonts, app, win_w, win_h, accent),
        CalcMode::Solvers => draw_solvers(sc, fonts, app, win_w, win_h, accent),
    }

    let left = app
        .status_msg
        .clone()
        .unwrap_or_else(|| format!("Mode: {} · RustX Calc v2.1", MODES.iter().find(|(m, _)| *m == app.mode).map(|x| x.1).unwrap_or("")));
    let right = match app.mode {
        CalcMode::Scientific => format!("{} · {} · M={}", app.env.angle.label(), app.env.format.label(), fmt_clean(app.env.memory)),
        CalcMode::Programmer => format!("{} · {}", app.prog.width.label(), if app.prog.signed { "Signed" } else { "Unsigned" }),
        CalcMode::Graphing => format!("Center ({:.1}, {:.1}) · {:.0} px/u", app.graph_cx, app.graph_cy, app.graph_ppu),
        _ => "Zero-Latency Pure Rust Math".into(),
    };
    draw_status_bar(sc, fonts, win_w, win_h, STATUS_H, &left, &right, accent);
}

fn draw_scientific(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    app: &CalcApp,
    win_w: i32,
    win_h: i32,
    accent: AccentPalette,
) {
    let hist_w = if app.show_history && win_w > 700 { 228 } else { 0 };
    let main_w = win_w - hist_w - 24;

    draw_input(
        sc,
        fonts,
        12,
        TOP_H + 10,
        main_w,
        42,
        &app.expr,
        "Type expression (e.g. sin(30) + sqrt(16) + 2^3)...",
        app.expr_focused,
        accent,
    );

    sc.fill_rounded_rect(12, TOP_H + 56, main_w, 40, 8, th::SURFACE_ELEVATED, 255);
    sc.stroke_rounded_rect(12, TOP_H + 56, main_w, 40, 8, th::BORDER_SUBTLE, 255);
    if let Some(ref err) = app.last_error {
        let d = sc.truncate_text(fonts, err, 12.0, main_w - 24);
        sc.draw_text(fonts, &d, 22, TOP_H + 80, 12.0, th::DANGER_TEXT);
    } else {
        let res_txt = format!("= {}", app.last_result);
        sc.draw_text_bold(fonts, &res_txt, 22, TOP_H + 83, 19.0, th::TEXT_PRIMARY);
        if let Some(ref frac) = app.last_frac {
            let fl = format!("Exact: {}", frac);
            let fw = sc.measure_text(fonts, &fl, 11.5);
            sc.draw_text(fonts, &fl, 12 + main_w - fw - 14, TOP_H + 80, 11.5, accent.soft_fg);
        }
    }

    draw_btn(sc, fonts, 18, TOP_H + 102, 56, 26, app.env.angle.label(), app.hover == HoverZone::AngleBtn, true, accent);
    let fmt_lbl = app.env.format.label();
    draw_btn(sc, fonts, 80, TOP_H + 102, 58, 26, &fmt_lbl, app.hover == HoverZone::FormatBtn, false, accent);
    for (m, lbl) in ["MC", "MR", "M+", "M-", "MS"].iter().enumerate() {
        draw_btn(
            sc,
            fonts,
            150 + (m as i32) * 42,
            TOP_H + 102,
            38,
            26,
            lbl,
            app.hover == HoverZone::MemBtn(m),
            m == 1 && app.env.memory != 0.0,
            accent,
        );
    }

    let ky0 = TOP_H + 138;
    let kh = (win_h - STATUS_H - ky0 - 10).max(200);
    let sci_w = (main_w as f32 * 0.49) as i32;
    let gap = 10;
    let right_x = 12 + sci_w + gap;
    let right_w = (main_w - sci_w - gap).max(160);

    let scw = sci_w / 5;
    let srh = kh / 5;
    for (idx, &(lbl, _)) in SCI_KEYS.iter().enumerate() {
        let col = (idx % 5) as i32;
        let row = (idx / 5) as i32;
        draw_btn(
            sc,
            fonts,
            12 + col * scw,
            ky0 + row * srh,
            scw - 4,
            srh - 4,
            lbl,
            app.hover == HoverZone::SciKey(idx),
            false,
            accent,
        );
    }

    let mcw = right_w / 5;
    let mrh = kh / 5;
    for (idx, &lbl) in MAIN_KEYS.iter().enumerate() {
        if lbl.is_empty() {
            continue;
        }
        let col = (idx % 5) as i32;
        let row = (idx / 5) as i32;
        let bx = right_x + col * mcw;
        let by = ky0 + row * mrh;
        let hov = app.hover == HoverZone::MainKey(idx);
        if lbl == "=" {
            draw_primary_btn(sc, fonts, bx, by - mrh, mcw - 4, mrh * 2 - 4, "=", hov, accent);
        } else {
            draw_btn(sc, fonts, bx, by, mcw - 4, mrh - 4, lbl, hov, matches!(lbl, "/" | "*" | "-" | "+"), accent);
        }
    }

    if hist_w > 0 {
        let hx = win_w - hist_w;
        sc.fill_rect(hx, TOP_H, hist_w, win_h - TOP_H - STATUS_H, th::BG_SIDEBAR, 255);
        sc.fill_rect(hx, TOP_H, 1, win_h - TOP_H - STATUS_H, th::BORDER_HAIRLINE, 255);
        sc.draw_text_bold(fonts, "Tape & Variables", hx + 12, TOP_H + 24, 12.5, th::TEXT_PRIMARY);
        if app.history.is_empty() {
            sc.draw_text(fonts, "Press = / Enter to record", hx + 12, TOP_H + 54, 11.0, th::TEXT_MUTED);
        } else {
            for (i, h) in app.history.iter().take(11).enumerate() {
                let ry = TOP_H + 40 + (i as i32) * 42;
                if ry + 38 > win_h - STATUS_H {
                    break;
                }
                let hov = app.hover == HoverZone::HistRow(i);
                sc.fill_rounded_rect(hx + 8, ry, hist_w - 16, 36, 7, if hov { th::SURFACE_ACTIVE } else { th::SURFACE }, 255);
                let ex = sc.truncate_text(fonts, &h.expr, 10.5, hist_w - 28);
                sc.draw_text(fonts, &ex, hx + 14, ry + 14, 10.5, th::TEXT_SECONDARY);
                let rs = sc.truncate_text_bold(fonts, &format!("= {}", h.result), 12.0, hist_w - 28);
                sc.draw_text_bold(fonts, &rs, hx + 14, ry + 30, 12.0, th::TEXT_PRIMARY);
            }
        }
    }
}

fn draw_programmer(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    app: &CalcApp,
    win_w: i32,
    win_h: i32,
    accent: AccentPalette,
) {
    draw_btn(sc, fonts, 14, TOP_H + 10, 90, 26, app.prog.width.label(), app.hover == HoverZone::ProgWidthBtn, true, accent);
    draw_btn(
        sc,
        fonts,
        112,
        TOP_H + 10,
        86,
        26,
        if app.prog.signed { "Signed" } else { "Unsigned" },
        app.hover == HoverZone::ProgSignBtn,
        false,
        accent,
    );
    let cur_v = app.prog.current_u64();
    let info = format!(
        "ASCII: \"{}\"   IPv4: {}   {}",
        app.prog.ascii_preview(),
        app.prog.ipv4_preview(),
        app.prog.float_interpret()
    );
    let di = sc.truncate_text(fonts, &info, 11.0, (win_w - 220).max(120));
    sc.draw_text(fonts, &di, 210, TOP_H + 27, 11.0, th::TEXT_SECONDARY);

    let radices = [
        (Radix::Hex, "HEX"),
        (Radix::Dec, "DEC"),
        (Radix::Oct, "OCT"),
        (Radix::Bin, "BIN"),
    ];
    for (i, &(r, lbl)) in radices.iter().enumerate() {
        let ry = TOP_H + 44 + (i as i32) * 28;
        let act = app.prog.radix == r;
        let hov = app.hover == HoverZone::ProgRadixRow(i);
        sc.fill_rounded_rect(
            14,
            ry,
            win_w - 28,
            24,
            6,
            if act { accent.soft_bg } else if hov { th::SURFACE_ACTIVE } else { th::SURFACE },
            255,
        );
        sc.draw_text_bold(fonts, lbl, 24, ry + 16, 11.0, if act { accent.soft_fg } else { th::TEXT_SECONDARY });
        let val_s = if act {
            app.prog.input_buf.clone()
        } else {
            app.prog.format_in_radix(cur_v, r)
        };
        let dv = sc.truncate_text(fonts, &val_s, 11.5, win_w - 100);
        sc.draw_text_bold(fonts, &dv, 76, ry + 16, 11.5, th::TEXT_PRIMARY);
    }

    // 64-bit Interactive Toggle Grid
    let grid_y = TOP_H + 166;
    let nibble_w = ((win_w - 40) / 4).max(96);
    let width_bits = app.prog.width.bits();
    for r in 0..4 {
        let ry = grid_y + (r as i32) * 38;
        for nib in 0..4 {
            let nx = 14 + (nib as i32) * (nibble_w + 4);
            let bw = (nibble_w - 12) / 4;
            let hi_bit = 63 - (r * 16 + nib * 4) as u32;
            for b in 0..4 {
                let bx = nx + (b as i32) * (bw + 2);
                let bit = 63 - (r * 16 + nib * 4 + b) as u32;
                let en = bit < width_bits;
                let is_on = en && ((cur_v >> bit) & 1) == 1;
                let hov = app.hover == HoverZone::ProgBit(bit);
                let bg = if !en {
                    th::INPUT_BG
                } else if is_on {
                    accent.primary
                } else if hov {
                    th::SURFACE_ACTIVE
                } else {
                    th::SURFACE_ELEVATED
                };
                sc.fill_rounded_rect(bx, ry, bw, 22, 4, bg, 255);
                sc.stroke_rounded_rect(bx, ry, bw, 22, 4, if is_on { accent.border } else { th::BORDER_HAIRLINE }, 255);
                let lbl = if is_on { "1" } else { "0" };
                sc.draw_text_bold(fonts, lbl, bx + bw / 2 - 3, ry + 15, 11.0, if !en { th::TEXT_MUTED } else if is_on { 0xFFFFFF } else { th::TEXT_PRIMARY });
            }
            sc.draw_text(fonts, &hi_bit.to_string(), nx + 2, ry + 32, 9.0, th::TEXT_MUTED);
        }
    }

    // Keypad
    let kp_y = grid_y + 164;
    let kp_h = (win_h - STATUS_H - kp_y - 10).max(150);
    let cw = (win_w - 28) / 6;
    let rh = kp_h / 5;
    for (idx, k) in PROG_KEYS.iter().enumerate() {
        let bx = 14 + (k.col as i32) * cw;
        let by = kp_y + (k.row as i32) * rh;
        let hov = app.hover == HoverZone::ProgKey(idx);
        if k.label == "=" {
            draw_primary_btn(sc, fonts, bx, by, cw - 4, rh - 4, k.label, hov, accent);
        } else {
            let valid = match app.prog.radix {
                Radix::Bin => !matches!(k.label, "A" | "B" | "C" | "D" | "E" | "F" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9"),
                Radix::Oct => !matches!(k.label, "A" | "B" | "C" | "D" | "E" | "F" | "8" | "9"),
                Radix::Dec => !matches!(k.label, "A" | "B" | "C" | "D" | "E" | "F"),
                Radix::Hex => true,
            };
            draw_btn(sc, fonts, bx, by, cw - 4, rh - 4, k.label, hov && valid, false, accent);
        }
    }
}

fn draw_graphing(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    app: &CalcApp,
    win_w: i32,
    win_h: i32,
    accent: AccentPalette,
) {
    for i in 0..4 {
        let fy = TOP_H + 14 + (i as i32) * 42;
        let col = GRAPH_COLORS[i];
        let en = app.graph_enabled[i];
        sc.fill_rounded_rect(12, fy + 3, 24, 24, 6, if en { col } else { th::SURFACE }, 255);
        sc.stroke_rounded_rect(12, fy + 3, 24, 24, 6, col, 255);
        sc.draw_text_bold(fonts, &format!("f{}", i + 1), 17, fy + 19, 10.5, if en { 0xFFFFFF } else { th::TEXT_SECONDARY });
        draw_input(
            sc,
            fonts,
            42,
            fy,
            204,
            30,
            &app.graph_fns[i],
            "e.g. sin(x)",
            app.graph_focus == Some(i),
            accent,
        );
    }

    sc.draw_text_bold(fonts, "Integrate [a, b] / Roots:", 12, TOP_H + 198, 11.0, th::TEXT_SECONDARY);
    draw_input(sc, fonts, 12, TOP_H + 206, 110, 28, &app.int_a, "a", app.graph_focus == Some(10), accent);
    draw_input(sc, fonts, 132, TOP_H + 206, 112, 28, &app.int_b, "b", app.graph_focus == Some(11), accent);
    let act_y = TOP_H + 244;
    draw_primary_btn(sc, fonts, 12, act_y, 112, 28, "Integrate", app.hover == HoverZone::GraphAction(0), accent);
    draw_btn(sc, fonts, 132, act_y, 112, 28, "Roots", app.hover == HoverZone::GraphAction(1), false, accent);
    draw_btn(sc, fonts, 12, act_y + 34, 72, 28, "Zoom+", app.hover == HoverZone::GraphAction(2), false, accent);
    draw_btn(sc, fonts, 90, act_y + 34, 72, 28, "Zoom-", app.hover == HoverZone::GraphAction(3), false, accent);
    draw_btn(sc, fonts, 168, act_y + 34, 76, 28, "Reset", app.hover == HoverZone::GraphAction(4), false, accent);

    if !app.graph_note.is_empty() {
        sc.fill_rounded_rect(12, act_y + 74, 232, 64, 8, th::SURFACE_ELEVATED, 255);
        let d = sc.truncate_text(fonts, &app.graph_note, 11.0, 214);
        sc.draw_text(fonts, &d, 20, act_y + 100, 11.0, accent.soft_fg);
    }

    // Plot canvas
    let (gx, gy, gw, gh) = app.graph_canvas_rect(win_w, win_h);
    sc.fill_rounded_rect(gx, gy, gw, gh, 10, th::INPUT_BG, 255);
    sc.stroke_rounded_rect(gx, gy, gw, gh, 10, th::BORDER_SUBTLE, 255);

    let mid_x = gx as f64 + gw as f64 * 0.5;
    let mid_y = gy as f64 + gh as f64 * 0.5;
    let to_sx = |wx: f64| -> i32 { (mid_x + (wx - app.graph_cx) * app.graph_ppu).round() as i32 };
    let to_sy = |wy: f64| -> i32 { (mid_y - (wy - app.graph_cy) * app.graph_ppu).round() as i32 };

    let step = if app.graph_ppu > 80.0 { 0.5 } else if app.graph_ppu < 20.0 { 2.0 } else { 1.0 };
    let xmin = app.graph_cx - (gw as f64 * 0.5) / app.graph_ppu;
    let xmax = app.graph_cx + (gw as f64 * 0.5) / app.graph_ppu;
    let ymin = app.graph_cy - (gh as f64 * 0.5) / app.graph_ppu;
    let ymax = app.graph_cy + (gh as f64 * 0.5) / app.graph_ppu;

    let mut gx_val = (xmin / step).floor() * step;
    while gx_val <= xmax {
        let sx = to_sx(gx_val);
        if sx > gx + 2 && sx < gx + gw - 2 {
            let is_axis = gx_val.abs() < 1e-6;
            sc.fill_rect(sx, gy + 2, 1, gh - 4, if is_axis { th::BORDER_STRONG } else { th::BORDER_HAIRLINE }, if is_axis { 255 } else { 140 });
        }
        gx_val += step;
    }
    let mut gy_val = (ymin / step).floor() * step;
    while gy_val <= ymax {
        let sy = to_sy(gy_val);
        if sy > gy + 2 && sy < gy + gh - 2 {
            let is_axis = gy_val.abs() < 1e-6;
            sc.fill_rect(gx + 2, sy, gw - 4, 1, if is_axis { th::BORDER_STRONG } else { th::BORDER_HAIRLINE }, if is_axis { 255 } else { 140 });
        }
        gy_val += step;
    }

    for i in 0..4 {
        if !app.graph_enabled[i] || app.graph_fns[i].trim().is_empty() {
            continue;
        }
        let col = GRAPH_COLORS[i];
        let mut prev: Option<(i32, i32)> = None;
        for px in (gx + 2)..(gx + gw - 2) {
            let wx = app.graph_cx + ((px as f64) - mid_x) / app.graph_ppu;
            if let Ok(wy) = eval_with_x(&app.graph_fns[i], wx, &app.env) {
                if wy.is_finite() {
                    let sy = to_sy(wy);
                    if let Some((px0, py0)) = prev {
                        if (sy - py0).abs() < gh && sy >= gy - 10 && sy <= gy + gh + 10 && py0 >= gy - 10 && py0 <= gy + gh + 10 {
                            let c_y0 = py0.clamp(gy + 2, gy + gh - 3);
                            let c_y1 = sy.clamp(gy + 2, gy + gh - 3);
                            sc.draw_line(px0, c_y0, px, c_y1, col, 255);
                            sc.draw_line(px0, (c_y0 + 1).min(gy + gh - 3), px, (c_y1 + 1).min(gy + gh - 3), col, 200);
                        }
                    }
                    prev = Some((px, sy));
                    continue;
                }
            }
            prev = None;
        }
    }

    if let Some((mx, _)) = app.graph_hover_px {
        if mx > gx + 2 && mx < gx + gw - 2 {
            let wx = app.graph_cx + ((mx as f64) - mid_x) / app.graph_ppu;
            if let Ok(wy) = eval_with_x(&app.graph_fns[app.graph_active], wx, &app.env) {
                if wy.is_finite() {
                    let sy = to_sy(wy);
                    if sy >= gy + 2 && sy < gy + gh - 2 {
                        sc.fill_rect(mx, gy + 2, 1, gh - 4, accent.soft_fg, 120);
                        sc.fill_circle(mx, sy, 4.5, GRAPH_COLORS[app.graph_active], 255);
                        let deriv = numeric_derivative(&app.graph_fns[app.graph_active], wx, &app.env)
                            .map(|d| format!("  f'={:.3}", d))
                            .unwrap_or_default();
                        let tip = format!("x={:.3}  y={:.3}{}", wx, wy, deriv);
                        sc.fill_rounded_rect(gx + 10, gy + 10, 220, 24, 6, th::BG_DEEP, 230);
                        sc.draw_text(fonts, &tip, gx + 18, gy + 26, 11.0, th::TEXT_PRIMARY);
                    }
                }
            }
        }
    }
}

fn draw_converter(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    app: &CalcApp,
    win_w: i32,
    win_h: i32,
    accent: AccentPalette,
) {
    let mut cx = 12;
    let mut cy = TOP_H + 10;
    for (i, cat) in CATEGORIES.iter().enumerate() {
        let w = (cat.name.len() as i32 * 7 + 20).clamp(58, 108);
        if cx + w > win_w - 12 {
            cx = 12;
            cy += 30;
        }
        draw_pill(sc, fonts, cx, cy, w, 24, cat.name, app.conv_cat == i, app.hover == HoverZone::ConvCat(i), accent);
        cx += w + 6;
    }

    let body_y = TOP_H + 78;
    draw_input(sc, fonts, 14, body_y, 206, 32, &app.conv_val, "Value...", app.conv_focused, accent);
    draw_btn(sc, fonts, 230, body_y, 66, 32, "Swap", app.hover == HoverZone::ConvSwap, false, accent);

    let val: f64 = app.conv_val.trim().parse().unwrap_or(0.0);
    let out_v = convert(app.conv_cat, app.conv_from, app.conv_to, val);
    let units = CATEGORIES[app.conv_cat].units;
    let from_sym = units.get(app.conv_from).map(|u| u.symbol).unwrap_or("");
    let to_sym = units.get(app.conv_to).map(|u| u.symbol).unwrap_or("");
    let headline = format!("{} {}  =  {} {}", app.conv_val.trim(), from_sym, format_number(out_v, NumFormat::Auto), to_sym);
    sc.fill_rounded_rect(310, body_y, (win_w - 324).max(160), 32, 8, th::SURFACE_ELEVATED, 255);
    sc.draw_text_bold(fonts, &headline, 322, body_y + 21, 14.0, accent.soft_fg);

    let list_y = body_y + 46;
    let col_w = ((win_w - 40) / 3).max(160);
    sc.draw_text_bold(fonts, "From Unit", 18, list_y - 4, 11.0, th::TEXT_SECONDARY);
    sc.draw_text_bold(fonts, "To Unit", 28 + col_w, list_y - 4, 11.0, th::TEXT_SECONDARY);
    sc.draw_text_bold(fonts, "All Units Live Comparison", 38 + col_w * 2, list_y - 4, 11.0, th::TEXT_SECONDARY);

    for (i, u) in units.iter().enumerate() {
        let ry = list_y + (i as i32) * 26;
        if ry + 24 > win_h - STATUS_H {
            break;
        }
        let act_f = app.conv_from == i;
        let hov_f = app.hover == HoverZone::ConvFromRow(i);
        sc.fill_rounded_rect(14, ry, col_w, 23, 5, if act_f { accent.soft_bg } else if hov_f { th::SURFACE_ACTIVE } else { th::SURFACE }, 255);
        sc.draw_text(fonts, &format!("{} ({})", u.name, u.symbol), 22, ry + 15, 11.0, if act_f { accent.soft_fg } else { th::TEXT_PRIMARY });

        let act_t = app.conv_to == i;
        let hov_t = app.hover == HoverZone::ConvToRow(i);
        sc.fill_rounded_rect(24 + col_w, ry, col_w, 23, 5, if act_t { accent.soft_bg } else if hov_t { th::SURFACE_ACTIVE } else { th::SURFACE }, 255);
        sc.draw_text(fonts, &format!("{} ({})", u.name, u.symbol), 32 + col_w, ry + 15, 11.0, if act_t { accent.soft_fg } else { th::TEXT_PRIMARY });

        let cv = convert(app.conv_cat, app.conv_from, i, val);
        let row_s = format!("{} {}", format_number(cv, NumFormat::Auto), u.symbol);
        sc.fill_rounded_rect(34 + col_w * 2, ry, col_w - 10, 23, 5, th::BG_SIDEBAR, 255);
        let dr = sc.truncate_text(fonts, &row_s, 11.0, col_w - 22);
        sc.draw_text(fonts, &dr, 42 + col_w * 2, ry + 15, 11.0, th::TEXT_PRIMARY);
    }
}

fn draw_finance_date(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    app: &CalcApp,
    win_w: i32,
    _win_h: i32,
    accent: AccentPalette,
) {
    let tabs = [(FinTab::Loan, "Loan / Mortgage"), (FinTab::Compound, "Compound"), (FinTab::Percent, "Percent & Tip"), (FinTab::Date, "Date Diff")];
    for (i, &(t, lbl)) in tabs.iter().enumerate() {
        draw_pill(sc, fonts, 14 + (i as i32) * 142, TOP_H + 10, 134, 26, lbl, app.fin_tab == t, app.hover == HoverZone::FinSubTab(i), accent);
    }

    let labels: [&str; 4] = match app.fin_tab {
        FinTab::Loan => ["Loan Principal", "Annual Interest (%)", "Term (Months)", "Extra Info (unused)"],
        FinTab::Compound => ["Initial Principal", "Monthly Contribution", "Annual Rate (%)", "Duration (Years)"],
        FinTab::Percent => ["Base Amount", "Percent / Tax / Tip (%)", "Discount (%)", "Split People"],
        FinTab::Date => ["Start Date (YYYY-MM-DD)", "End Date (YYYY-MM-DD)", "Add Days", "Add Months"],
    };
    let active_fields = if app.fin_tab == FinTab::Loan { 3 } else { 4 };
    for (i, lbl) in labels.iter().take(active_fields).enumerate() {
        let fy = TOP_H + 62 + (i as i32) * 56;
        sc.draw_text(fonts, lbl, 18, fy + 10, 11.0, th::TEXT_SECONDARY);
        draw_input(sc, fonts, 16, fy + 16, 314, 30, &app.fin_fields[i], "", app.fin_focus == i, accent);
    }

    let rx = 356;
    let rw = (win_w - rx - 18).max(200);
    sc.fill_vgradient_rounded_rect(rx, TOP_H + 66, rw, 230, 12, th::SURFACE_ELEVATED, th::BG_HEADER, 255);
    sc.stroke_rounded_rect(rx, TOP_H + 66, rw, 230, 12, th::BORDER_STRONG, 255);

    let lines: Vec<String> = match app.fin_tab {
        FinTab::Loan => {
            let r = solve_loan(
                app.fin_fields[0].parse().unwrap_or(0.0),
                app.fin_fields[1].parse().unwrap_or(0.0),
                app.fin_fields[2].parse().unwrap_or(12.0),
            );
            vec![
                format!("Monthly Payment:   {:.2}", r.monthly),
                format!("Total Repaid:      {:.2}", r.total_paid),
                format!("Total Interest:    {:.2}", r.total_interest),
            ]
        }
        FinTab::Compound => {
            let r = solve_compound(
                app.fin_fields[0].parse().unwrap_or(0.0),
                app.fin_fields[1].parse().unwrap_or(0.0),
                app.fin_fields[2].parse().unwrap_or(0.0),
                app.fin_fields[3].parse().unwrap_or(1.0),
                12.0,
            );
            vec![
                format!("Future Value:      {:.2}", r.future_value),
                format!("Contributions:     {:.2}", r.total_contrib),
                format!("Interest Earned:   {:.2}", r.interest_earned),
            ]
        }
        FinTab::Percent => {
            let base: f64 = app.fin_fields[0].parse().unwrap_or(0.0);
            let tip: f64 = app.fin_fields[1].parse().unwrap_or(0.0);
            let disc: f64 = app.fin_fields[2].parse().unwrap_or(0.0);
            let split: f64 = app.fin_fields[3].parse::<f64>().unwrap_or(1.0).max(1.0);
            let after_disc = base * (1.0 - disc / 100.0);
            let total = after_disc * (1.0 + tip / 100.0);
            vec![
                format!("After Discount:    {:.2}", after_disc),
                format!("Plus {}% Tip:      {:.2}", fmt_clean(tip), total),
                format!("Per Person ({:.0}):   {:.2}", split, total / split),
            ]
        }
        FinTab::Date => {
            let mut v = Vec::new();
            match date_difference(&app.fin_fields[0], &app.fin_fields[1]) {
                Ok(d) => {
                    v.push(format!("Difference:        {} days", d.days));
                    v.push(format!("Weeks:             {} wk, {} d", d.weeks, d.rem_days));
                    v.push(format!("Months / Years:    {:.2} mo  ({:.3} yr)", d.approx_months, d.approx_years));
                }
                Err(e) => v.push(e),
            }
            let add_d: i64 = app.fin_fields[2].parse().unwrap_or(0);
            let add_m: i32 = app.fin_fields[3].parse().unwrap_or(0);
            match date_add(&app.fin_fields[0], add_d, add_m) {
                Ok(shifted) => v.push(format!("Start + Offset:    {}", shifted)),
                Err(e) => v.push(e),
            }
            v
        }
    };

    for (i, l) in lines.iter().enumerate() {
        sc.draw_text_bold(fonts, l, rx + 24, TOP_H + 112 + (i as i32) * 34, if i == 0 { 16.0 } else { 13.0 }, if i == 0 { accent.soft_fg } else { th::TEXT_PRIMARY });
    }
}

fn draw_solvers(
    sc: &mut ScaledCanvas,
    fonts: &mut FontCache,
    app: &CalcApp,
    win_w: i32,
    _win_h: i32,
    accent: AccentPalette,
) {
    let tabs = [(SolverTab::Equations, "Equations"), (SolverTab::Matrix, "Matrix Solver"), (SolverTab::Stats, "Statistics")];
    for (i, &(t, lbl)) in tabs.iter().enumerate() {
        draw_pill(sc, fonts, 14 + (i as i32) * 150, TOP_H + 10, 142, 26, lbl, app.solver_tab == t, app.hover == HoverZone::SolverSubTab(i), accent);
    }

    match app.solver_tab {
        SolverTab::Equations => {
            let deg_lbl = if app.eq_cubic { "Degree: Cubic ax^3+bx^2+cx+d" } else { "Degree: Quadratic ax^2+bx+c" };
            draw_btn(sc, fonts, 16, TOP_H + 52, 240, 26, deg_lbl, app.hover == HoverZone::SolverToggle(0), app.eq_cubic, accent);
            let names = ["a", "b", "c", "d"];
            let count = if app.eq_cubic { 4 } else { 3 };
            for i in 0..count {
                let bx = 16 + (i as i32) * 108;
                sc.draw_text(fonts, names[i], bx + 4, TOP_H + 102, 11.5, th::TEXT_SECONDARY);
                draw_input(sc, fonts, bx, TOP_H + 108, 98, 30, &app.eq_coeffs[i], "0", app.solver_focus == i, accent);
            }
            sc.fill_rounded_rect(16, TOP_H + 158, win_w - 32, 150, 10, th::SURFACE_ELEVATED, 255);
            for (i, r) in app.equation_lines().iter().enumerate() {
                sc.draw_text_bold(fonts, r, 34, TOP_H + 198 + (i as i32) * 32, 16.0, accent.soft_fg);
            }
        }
        SolverTab::Matrix => {
            let sz_lbl = if app.mat_3x3 { "Size: 3 x 3 Matrix" } else { "Size: 2 x 2 Matrix" };
            draw_btn(sc, fonts, 16, TOP_H + 52, 160, 26, sz_lbl, app.hover == HoverZone::SolverToggle(1), app.mat_3x3, accent);
            let n = if app.mat_3x3 { 3 } else { 2 };
            sc.draw_text_bold(fonts, "Matrix A", 18, TOP_H + 102, 11.5, th::TEXT_SECONDARY);
            sc.draw_text_bold(fonts, "Vector b", 16 + (n as i32) * 76 + 24, TOP_H + 102, 11.5, th::TEXT_SECONDARY);
            for r in 0..n {
                for c in 0..n {
                    let bx = 16 + (c as i32) * 76;
                    let by = TOP_H + 110 + (r as i32) * 38;
                    draw_input(sc, fonts, bx, by, 68, 30, &app.mat_vals[r * 3 + c], "0", app.solver_focus == r * 3 + c, accent);
                }
                let rx = 16 + (n as i32) * 76 + 24;
                let by = TOP_H + 110 + (r as i32) * 38;
                draw_input(sc, fonts, rx, by, 76, 30, &app.mat_vals[9 + r], "0", app.solver_focus == 9 + r, accent);
            }
            let oy = TOP_H + 250;
            sc.fill_rounded_rect(16, oy, win_w - 32, 175, 10, th::SURFACE_ELEVATED, 255);
            match app.matrix_result() {
                Ok((det, _, inv, sol)) => {
                    let xs: Vec<String> = sol.iter().enumerate().map(|(i, v)| format!("x{} = {}", i + 1, fmt_clean(*v))).collect();
                    sc.draw_text_bold(fonts, &format!("det(A) = {}     Ax = b ->  {}", fmt_clean(det), xs.join("   ")), 32, oy + 32, 14.0, accent.soft_fg);
                    sc.draw_text_bold(fonts, "Inverse A^-1:", 32, oy + 62, 12.0, th::TEXT_SECONDARY);
                    for (ri, row) in inv.iter().enumerate() {
                        let rs: Vec<String> = row.iter().map(|v| format!("{:>9}", fmt_clean(*v))).collect();
                        sc.draw_text(fonts, &format!("[ {} ]", rs.join("  ")), 32, oy + 86 + (ri as i32) * 24, 12.0, th::TEXT_PRIMARY);
                    }
                }
                Err(e) => sc.draw_text(fonts, &e, 32, oy + 36, 13.0, th::DANGER_TEXT),
            }
        }
        SolverTab::Stats => {
            sc.draw_text(fonts, "Enter values separated by space or comma:", 18, TOP_H + 64, 11.5, th::TEXT_SECONDARY);
            draw_input(sc, fonts, 16, TOP_H + 74, win_w - 32, 34, &app.stats_input, "e.g. 10, 20, 30", true, accent);
            sc.fill_rounded_rect(16, TOP_H + 122, win_w - 32, 240, 10, th::SURFACE_ELEVATED, 255);
            match compute_stats(&app.stats_input) {
                Ok(st) => {
                    let rows = [
                        format!("Count: {}    Sum: {}    Mean: {}", st.count, fmt_clean(st.sum), fmt_clean(st.mean)),
                        format!("Median: {}    Mode: {}    Range: {}", fmt_clean(st.median), st.mode, fmt_clean(st.range)),
                        format!("Min: {}    Max: {}", fmt_clean(st.min), fmt_clean(st.max)),
                        format!("Sample SD: {}    Pop SD: {}", fmt_clean(st.sample_sd), fmt_clean(st.pop_sd)),
                        format!("Q1: {}    Q3: {}    IQR: {}", fmt_clean(st.q1), fmt_clean(st.q3), fmt_clean(st.iqr)),
                    ];
                    for (i, line) in rows.iter().enumerate() {
                        sc.draw_text_bold(fonts, line, 32, TOP_H + 160 + (i as i32) * 34, if i == 0 { 14.0 } else { 12.5 }, if i == 0 { accent.soft_fg } else { th::TEXT_PRIMARY });
                    }
                }
                Err(e) => sc.draw_text(fonts, &e, 32, TOP_H + 160, 12.5, th::DANGER_TEXT),
            }
        }
    }
}
