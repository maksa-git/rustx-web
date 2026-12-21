use std::collections::HashMap;
use std::f64::consts::{PI, TAU};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AngleMode {
    Deg,
    Rad,
    Grad,
}

impl AngleMode {
    pub fn label(self) -> &'static str {
        match self {
            AngleMode::Deg => "DEG",
            AngleMode::Rad => "RAD",
            AngleMode::Grad => "GRAD",
        }
    }

    #[inline]
    pub fn to_rad(self, v: f64) -> f64 {
        match self {
            AngleMode::Deg => v * PI / 180.0,
            AngleMode::Rad => v,
            AngleMode::Grad => v * PI / 200.0,
        }
    }

    #[inline]
    pub fn from_rad(self, r: f64) -> f64 {
        match self {
            AngleMode::Deg => r * 180.0 / PI,
            AngleMode::Rad => r,
            AngleMode::Grad => r * 200.0 / PI,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NumFormat {
    Auto,
}

#[derive(Clone)]
pub struct CalcEnv {
    pub angle: AngleMode,
    pub format: NumFormat,
    pub vars: HashMap<String, f64>,
    pub memory: f64,
    pub ans: f64,
}

impl Default for CalcEnv {
    fn default() -> Self {
        Self {
            angle: AngleMode::Deg,
            format: NumFormat::Auto,
            vars: HashMap::new(),
            memory: 0.0,
            ans: 0.0,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Num(f64),
    Ident(String),
    Plus,
    Minus,
    Star,
    Slash,
    Percent,
    Mod,
    Caret,
    Bang,
    Amp,
    Pipe,
    Tilde,
    Shl,
    Shr,
    LParen,
    RParen,
    Comma,
    Eq,
}

fn tokenize(input: &str) -> Result<Vec<Tok>, String> {
    let chars: Vec<char> = input.chars().collect();
    let mut out = Vec::new();
    let mut i = 0usize;

    while i < chars.len() {
        let c = chars[i];
        if c.is_whitespace() {
            i += 1;
            continue;
        }
        if c == '<' && i + 1 < chars.len() && chars[i + 1] == '<' {
            out.push(Tok::Shl);
            i += 2;
            continue;
        }
        if c == '>' && i + 1 < chars.len() && chars[i + 1] == '>' {
            out.push(Tok::Shr);
            i += 2;
            continue;
        }
        match c {
            '+' => { out.push(Tok::Plus); i += 1; continue; }
            '-' | '−' => { out.push(Tok::Minus); i += 1; continue; }
            '*' | '×' => { out.push(Tok::Star); i += 1; continue; }
            '/' | '÷' => { out.push(Tok::Slash); i += 1; continue; }
            '%' => { out.push(Tok::Percent); i += 1; continue; }
            '^' => { out.push(Tok::Caret); i += 1; continue; }
            '!' => { out.push(Tok::Bang); i += 1; continue; }
            '&' => { out.push(Tok::Amp); i += 1; continue; }
            '|' => { out.push(Tok::Pipe); i += 1; continue; }
            '~' => { out.push(Tok::Tilde); i += 1; continue; }
            '(' => { out.push(Tok::LParen); i += 1; continue; }
            ')' => { out.push(Tok::RParen); i += 1; continue; }
            ',' => { out.push(Tok::Comma); i += 1; continue; }
            '=' => { out.push(Tok::Eq); i += 1; continue; }
            'π' => { out.push(Tok::Ident("pi".into())); i += 1; continue; }
            'τ' => { out.push(Tok::Ident("tau".into())); i += 1; continue; }
            'φ' => { out.push(Tok::Ident("phi".into())); i += 1; continue; }
            '√' => { out.push(Tok::Ident("sqrt".into())); i += 1; continue; }
            _ => {}
        }

        if c.is_ascii_digit() || (c == '.' && i + 1 < chars.len() && chars[i + 1].is_ascii_digit()) {
            if c == '0' && i + 1 < chars.len() && matches!(chars[i + 1], 'x' | 'X' | 'b' | 'B' | 'o' | 'O') {
                let radix = match chars[i + 1] {
                    'x' | 'X' => 16,
                    'b' | 'B' => 2,
                    _ => 8,
                };
                i += 2;
                let mut s = String::new();
                while i < chars.len() && (chars[i].is_digit(radix) || chars[i] == '_') {
                    if chars[i] != '_' {
                        s.push(chars[i]);
                    }
                    i += 1;
                }
                if s.is_empty() {
                    return Err("Empty integer literal".into());
                }
                let v = i64::from_str_radix(&s, radix)
                    .map(|n| n as f64)
                    .map_err(|_| format!("Invalid radix-{} literal", radix))?;
                out.push(Tok::Num(v));
                continue;
            }

            let mut s = String::new();
            let mut has_dot = false;
            while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '_' || (chars[i] == '.' && !has_dot)) {
                if chars[i] == '.' {
                    has_dot = true;
                }
                if chars[i] != '_' {
                    s.push(chars[i]);
                }
                i += 1;
            }
            if i < chars.len() && (chars[i] == 'e' || chars[i] == 'E') {
                let save = i;
                let mut exp = String::from("e");
                i += 1;
                if i < chars.len() && (chars[i] == '+' || chars[i] == '-') {
                    exp.push(chars[i]);
                    i += 1;
                }
                let mut digits = 0;
                while i < chars.len() && chars[i].is_ascii_digit() {
                    exp.push(chars[i]);
                    i += 1;
                    digits += 1;
                }
                if digits > 0 {
                    s.push_str(&exp);
                } else {
                    i = save;
                }
            }
            let val: f64 = s.parse().map_err(|_| format!("Invalid number '{}'", s))?;
            out.push(Tok::Num(val));
            continue;
        }

        if c.is_ascii_alphabetic() || c == '_' {
            let start = i;
            while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                i += 1;
            }
            let word: String = chars[start..i].iter().collect();
            if word.eq_ignore_ascii_case("mod") {
                out.push(Tok::Mod);
            } else {
                out.push(Tok::Ident(word.to_ascii_lowercase()));
            }
            continue;
        }

        return Err(format!("Unexpected character '{}'", c));
    }
    Ok(out)
}

struct Parser<'a> {
    toks: Vec<Tok>,
    pos: usize,
    depth: usize,
    env: &'a CalcEnv,
}

impl<'a> Parser<'a> {
    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.pos)
    }

    fn next(&mut self) -> Option<Tok> {
        let t = self.toks.get(self.pos).cloned();
        if t.is_some() {
            self.pos += 1;
        }
        t
    }

    fn parse_bitor(&mut self) -> Result<f64, String> {
        let mut lhs = self.parse_bitand()?;
        while self.peek() == Some(&Tok::Pipe) {
            self.next();
            let rhs = self.parse_bitand()?;
            lhs = ((lhs as i64) | (rhs as i64)) as f64;
        }
        Ok(lhs)
    }

    fn parse_bitand(&mut self) -> Result<f64, String> {
        let mut lhs = self.parse_shift()?;
        while self.peek() == Some(&Tok::Amp) {
            self.next();
            let rhs = self.parse_shift()?;
            lhs = ((lhs as i64) & (rhs as i64)) as f64;
        }
        Ok(lhs)
    }

    fn parse_shift(&mut self) -> Result<f64, String> {
        let mut lhs = self.parse_add()?;
        while matches!(self.peek(), Some(Tok::Shl | Tok::Shr)) {
            let op = self.next().unwrap();
            let rhs = self.parse_add()?;
            let sh = (rhs as i64).clamp(0, 63) as u32;
            lhs = match op {
                Tok::Shl => ((lhs as i64).wrapping_shl(sh)) as f64,
                Tok::Shr => ((lhs as i64).wrapping_shr(sh)) as f64,
                _ => lhs,
            };
        }
        Ok(lhs)
    }

    fn parse_add(&mut self) -> Result<f64, String> {
        let mut lhs = self.parse_mul()?;
        while matches!(self.peek(), Some(Tok::Plus | Tok::Minus)) {
            let op = self.next().unwrap();
            let rhs = self.parse_mul()?;
            lhs = if op == Tok::Plus { lhs + rhs } else { lhs - rhs };
        }
        Ok(lhs)
    }

    fn parse_mul(&mut self) -> Result<f64, String> {
        let mut lhs = self.parse_unary()?;
        loop {
            match self.peek() {
                Some(Tok::Star) => {
                    self.next();
                    lhs *= self.parse_unary()?;
                }
                Some(Tok::Slash) => {
                    self.next();
                    let r = self.parse_unary()?;
                    if r == 0.0 {
                        return Err("Division by zero".into());
                    }
                    lhs /= r;
                }
                Some(Tok::Percent | Tok::Mod) => {
                    self.next();
                    let r = self.parse_unary()?;
                    if r == 0.0 {
                        return Err("Modulo by zero".into());
                    }
                    lhs %= r;
                }
                Some(Tok::Num(_)) | Some(Tok::Ident(_)) | Some(Tok::LParen) => {
                    lhs *= self.parse_unary()?;
                }
                _ => break,
            }
        }
        Ok(lhs)
    }

    fn parse_unary(&mut self) -> Result<f64, String> {
        // Parentheses, functions, powers and prefixes all recurse through here.
        if self.depth >= 64 {
            return Err("Expression nested too deeply".into());
        }
        self.depth += 1;
        let result = self.parse_operand();
        self.depth -= 1;
        result
    }

    fn parse_operand(&mut self) -> Result<f64, String> {
        match self.peek() {
            Some(Tok::Plus) => {
                self.next();
                self.parse_unary()
            }
            Some(Tok::Minus) => {
                self.next();
                Ok(-self.parse_unary()?)
            }
            Some(Tok::Tilde) => {
                self.next();
                let v = self.parse_unary()?;
                Ok((!(v as i64)) as f64)
            }
            _ => self.parse_power(),
        }
    }

    fn parse_power(&mut self) -> Result<f64, String> {
        let base = self.parse_postfix()?;
        if self.peek() == Some(&Tok::Caret) {
            self.next();
            let exp = self.parse_unary()?;
            return Ok(base.powf(exp));
        }
        Ok(base)
    }

    fn parse_postfix(&mut self) -> Result<f64, String> {
        let mut v = self.parse_primary()?;
        loop {
            match self.peek() {
                Some(Tok::Bang) => {
                    self.next();
                    v = factorial_or_gamma(v)?;
                }
                Some(Tok::Percent) => {
                    // Percent operator only when next token doesn't start a number (modulo case)
                    let is_mod = matches!(
                        self.toks.get(self.pos + 1),
                        Some(Tok::Num(_) | Tok::Ident(_) | Tok::LParen)
                    );
                    if is_mod {
                        break;
                    }
                    self.next();
                    v *= 0.01;
                }
                _ => break,
            }
        }
        Ok(v)
    }

    fn parse_primary(&mut self) -> Result<f64, String> {
        match self.next() {
            Some(Tok::Num(n)) => Ok(n),
            Some(Tok::LParen) => {
                let v = self.parse_bitor()?;
                if self.next() != Some(Tok::RParen) {
                    return Err("Missing closing ')'".into());
                }
                Ok(v)
            }
            Some(Tok::Ident(name)) => {
                if self.peek() == Some(&Tok::LParen) {
                    self.next();
                    let mut args = Vec::new();
                    if self.peek() != Some(&Tok::RParen) {
                        loop {
                            args.push(self.parse_bitor()?);
                            if self.peek() == Some(&Tok::Comma) {
                                self.next();
                            } else {
                                break;
                            }
                        }
                    }
                    if self.next() != Some(Tok::RParen) {
                        return Err(format!("Missing ')' after function '{}'", name));
                    }
                    eval_builtin_fn(&name, &args, self.env.angle)
                } else {
                    lookup_var_or_const(&name, self.env)
                }
            }
            Some(other) => Err(format!("Unexpected token {:?}", other)),
            None => Err("Unexpected end of expression".into()),
        }
    }
}

pub fn eval_expr(input: &str, env: &mut CalcEnv) -> Result<(f64, Option<String>), String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("Empty expression".into());
    }
    if trimmed.len() > 8192 {
        return Err("Expression too long".into());
    }
    let toks = tokenize(trimmed)?;
    if toks.len() >= 3 {
        if let (Tok::Ident(ref name), Tok::Eq) = (&toks[0], &toks[1]) {
            if is_reserved_const(name) {
                return Err(format!("Cannot overwrite constant '{}'", name));
            }
            let mut p = Parser {
                toks: toks[2..].to_vec(),
                pos: 0,
                depth: 0,
                env,
            };
            let v = p.parse_bitor()?;
            if p.pos != p.toks.len() {
                return Err("Unexpected trailing tokens".into());
            }
            if !v.is_finite() { return Err("Math error".into()); }
            env.vars.insert(name.clone(), v);
            env.ans = v;
            return Ok((v, Some(name.clone())));
        }
    }
    let mut p = Parser { toks, pos: 0, depth: 0, env };
    let v = p.parse_bitor()?;
    if p.pos != p.toks.len() {
        return Err("Unexpected trailing tokens".into());
    }
    if !v.is_finite() { return Err("Math error".into()); }
    env.ans = v;
    Ok((v, None))
}

pub fn close_open_parens(input: &str) -> String {
    let mut depth = 0usize;
    for ch in input.chars() {
        match ch {
            '(' => depth += 1,
            ')' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    let mut out = input.trim().to_string();
    for _ in 0..depth {
        out.push(')');
    }
    out
}

pub fn eval_forgiving(input: &str, env: &mut CalcEnv) -> Result<(f64, Option<String>), String> {
    if input.len() > 8192 { return Err("Expression too long".into()); }
    let mut preview_env = env.clone();
    let closed = close_open_parens(input);
    if let Ok(res) = eval_expr(&closed, &mut preview_env) {
        return Ok(res);
    }

    let mut stripped = input.trim_end().to_string();
    loop {
        let before = stripped.len();
        stripped = stripped.trim_end().to_string();
        let lower = stripped.to_ascii_lowercase();
        if lower.ends_with("mod") && stripped.len() > 3 {
            let prev = stripped.chars().nth(stripped.chars().count() - 4).unwrap_or(' ');
            if prev.is_whitespace() || prev.is_ascii_digit() || prev == ')' {
                stripped.truncate(stripped.len() - 3);
                continue;
            }
        }
        if stripped.ends_with("<<") || stripped.ends_with(">>") {
            stripped.truncate(stripped.len() - 2);
            continue;
        }
        if let Some(last) = stripped.chars().last() {
            if matches!(last, '+' | '-' | '−' | '*' | '×' | '/' | '÷' | '^' | '&' | '|' | '~' | '(' | ',') {
                stripped.pop();
                continue;
            }
        }
        if stripped.len() == before {
            break;
        }
    }
    let fallback = close_open_parens(&stripped);
    if fallback.is_empty() {
        return Err("Empty expression".into());
    }
    eval_expr(&fallback, &mut preview_env)
}

fn is_reserved_const(name: &str) -> bool {
    matches!(name, "pi" | "e" | "tau" | "phi" | "ans")
}

fn lookup_var_or_const(name: &str, env: &CalcEnv) -> Result<f64, String> {
    match name {
        "pi" => Ok(PI),
        "e" => Ok(std::f64::consts::E),
        "tau" => Ok(TAU),
        "phi" => Ok((1.0 + 5.0f64.sqrt()) * 0.5),
        "ans" => Ok(env.ans),
        other => env
            .vars
            .get(other)
            .copied()
            .ok_or_else(|| format!("Unknown variable '{}'", other)),
    }
}

fn lanczos_gamma(z: f64) -> f64 {
    const P: [f64; 9] = [
        0.99999999999980993,
        676.5203681218851,
        -1259.1392167224028,
        771.32342877765313,
        -176.61502916214059,
        12.507343278686905,
        -0.13857109526572012,
        9.9843695780195716e-6,
        1.5056327351493116e-7,
    ];
    if z < 0.5 {
        return PI / ((PI * z).sin() * lanczos_gamma(1.0 - z));
    }
    let z = z - 1.0;
    let mut x = P[0];
    for (i, &c) in P.iter().enumerate().skip(1) {
        x += c / (z + i as f64);
    }
    let t = z + 7.5;
    (2.0 * PI).sqrt() * t.powf(z + 0.5) * (-t).exp() * x
}

fn factorial_or_gamma(v: f64) -> Result<f64, String> {
    if !v.is_finite() {
        return Err("Invalid factorial operand".into());
    }
    if v >= 0.0 && v.fract().abs() < 1e-12 && v <= 170.0 {
        let n = v.round() as u64;
        let mut acc = 1.0f64;
        for k in 2..=n {
            acc *= k as f64;
        }
        return Ok(acc);
    }
    if v < 0.0 && v.fract().abs() < 1e-12 {
        return Err("Pole of Gamma function".into());
    }
    Ok(lanczos_gamma(v + 1.0))
}

fn gcd_u64(mut a: u64, mut b: u64) -> u64 {
    while b != 0 {
        let t = a % b;
        a = b;
        b = t;
    }
    a
}

fn is_prime_u64(n: u64) -> bool {
    if n < 2 {
        return false;
    }
    if n == 2 || n == 3 {
        return true;
    }
    if n % 2 == 0 || n % 3 == 0 {
        return false;
    }
    let mut d = 5u64;
    while d <= n / d {
        if n % d == 0 || n % (d + 2) == 0 {
            return false;
        }
        d += 6;
    }
    true
}

fn need_args(name: &str, args: &[f64], count: usize) -> Result<(), String> {
    if args.len() != count {
        return Err(format!("'{}' expects {} argument(s)", name, count));
    }
    Ok(())
}

fn need_at_least(name: &str, args: &[f64], min_c: usize) -> Result<(), String> {
    if args.len() < min_c {
        return Err(format!("'{}' expects at least {} argument(s)", name, min_c));
    }
    Ok(())
}

fn eval_builtin_fn(name: &str, args: &[f64], angle: AngleMode) -> Result<f64, String> {
    if args.iter().any(|v| !v.is_finite()) {
        return Err("Math error".into());
    }
    if matches!(name, "ncr" | "comb" | "npr" | "perm" | "gcd" | "lcm" | "isprime")
        && args.iter().any(|v| v.fract() != 0.0 || v.abs() > 9_007_199_254_740_991.0)
    {
        return Err("Expected an exactly representable integer".into());
    }
    match name {
        "sin" => { need_args(name, args, 1)?; Ok(angle.to_rad(args[0]).sin()) }
        "cos" => { need_args(name, args, 1)?; Ok(angle.to_rad(args[0]).cos()) }
        "tan" => { need_args(name, args, 1)?; Ok(angle.to_rad(args[0]).tan()) }
        "sec" => { need_args(name, args, 1)?; Ok(1.0 / angle.to_rad(args[0]).cos()) }
        "csc" => { need_args(name, args, 1)?; Ok(1.0 / angle.to_rad(args[0]).sin()) }
        "cot" => { need_args(name, args, 1)?; Ok(1.0 / angle.to_rad(args[0]).tan()) }
        "asin" => { need_args(name, args, 1)?; Ok(angle.from_rad(args[0].asin())) }
        "acos" => { need_args(name, args, 1)?; Ok(angle.from_rad(args[0].acos())) }
        "atan" => { need_args(name, args, 1)?; Ok(angle.from_rad(args[0].atan())) }
        "atan2" => { need_args(name, args, 2)?; Ok(angle.from_rad(args[0].atan2(args[1]))) }
        "sinh" => { need_args(name, args, 1)?; Ok(args[0].sinh()) }
        "cosh" => { need_args(name, args, 1)?; Ok(args[0].cosh()) }
        "tanh" => { need_args(name, args, 1)?; Ok(args[0].tanh()) }
        "asinh" => { need_args(name, args, 1)?; Ok(args[0].asinh()) }
        "acosh" => { need_args(name, args, 1)?; Ok(args[0].acosh()) }
        "atanh" => { need_args(name, args, 1)?; Ok(args[0].atanh()) }
        "ln" => { need_args(name, args, 1)?; Ok(args[0].ln()) }
        "log" | "log10" => { need_args(name, args, 1)?; Ok(args[0].log10()) }
        "log2" => { need_args(name, args, 1)?; Ok(args[0].log2()) }
        "exp" => { need_args(name, args, 1)?; Ok(args[0].exp()) }
        "sqrt" => { need_args(name, args, 1)?; Ok(args[0].sqrt()) }
        "cbrt" => { need_args(name, args, 1)?; Ok(args[0].cbrt()) }
        "root" => { need_args(name, args, 2)?; Ok(args[1].powf(1.0 / args[0])) }
        "abs" => { need_args(name, args, 1)?; Ok(args[0].abs()) }
        "floor" => { need_args(name, args, 1)?; Ok(args[0].floor()) }
        "ceil" => { need_args(name, args, 1)?; Ok(args[0].ceil()) }
        "round" => { need_args(name, args, 1)?; Ok(args[0].round()) }
        "trunc" => { need_args(name, args, 1)?; Ok(args[0].trunc()) }
        "fract" => { need_args(name, args, 1)?; Ok(args[0].fract()) }
        "sign" => {
            need_args(name, args, 1)?;
            Ok(if args[0] > 0.0 { 1.0 } else if args[0] < 0.0 { -1.0 } else { 0.0 })
        }
        "hypot" => { need_args(name, args, 2)?; Ok(args[0].hypot(args[1])) }
        "fact" => { need_args(name, args, 1)?; factorial_or_gamma(args[0]) }
        "gamma" => { need_args(name, args, 1)?; factorial_or_gamma(args[0] - 1.0) }
        "deg" => { need_args(name, args, 1)?; Ok(args[0].to_degrees()) }
        "rad" => { need_args(name, args, 1)?; Ok(args[0].to_radians()) }
        "ncr" | "comb" => {
            need_args(name, args, 2)?;
            let n = args[0] as u64;
            let k = args[1] as u64;
            if k > n || args[0] < 0.0 || args[1] < 0.0 {
                return Err("Invalid nCr domain".into());
            }
            let k = k.min(n - k);
            let mut acc = 1.0f64;
            for i in 1..=k {
                acc *= (n - k + i) as f64 / i as f64;
                if !acc.is_finite() { return Err("Result too large".into()); }
            }
            Ok(acc.round())
        }
        "npr" | "perm" => {
            need_args(name, args, 2)?;
            let n = args[0] as u64;
            let k = args[1] as u64;
            if k > n || args[0] < 0.0 || args[1] < 0.0 {
                return Err("Invalid nPr domain".into());
            }
            let mut acc = 1.0f64;
            for i in 0..k {
                acc *= (n - i) as f64;
                if !acc.is_finite() { return Err("Result too large".into()); }
            }
            Ok(acc.round())
        }
        "gcd" => {
            need_args(name, args, 2)?;
            Ok(gcd_u64(args[0].abs() as u64, args[1].abs() as u64) as f64)
        }
        "lcm" => {
            need_args(name, args, 2)?;
            let a = args[0].abs() as u64;
            let b = args[1].abs() as u64;
            if a == 0 || b == 0 {
                Ok(0.0)
            } else {
                Ok((a / gcd_u64(a, b)) as f64 * b as f64)
            }
        }
        "isprime" => {
            need_args(name, args, 1)?;
            Ok(if args[0] >= 0.0 && is_prime_u64(args[0] as u64) { 1.0 } else { 0.0 })
        }
        "clamp" => {
            need_args(name, args, 3)?;
            Ok(args[0].clamp(args[1].min(args[2]), args[1].max(args[2])))
        }
        "min" => {
            need_at_least(name, args, 1)?;
            Ok(args.iter().copied().fold(f64::INFINITY, f64::min))
        }
        "max" => {
            need_at_least(name, args, 1)?;
            Ok(args.iter().copied().fold(f64::NEG_INFINITY, f64::max))
        }
        "sum" => Ok(args.iter().sum()),
        "mean" | "avg" => {
            need_at_least(name, args, 1)?;
            Ok(args.iter().sum::<f64>() / args.len() as f64)
        }
        "median" => {
            need_at_least(name, args, 1)?;
            let mut s = args.to_vec();
            s.sort_by(|a, b| a.total_cmp(b));
            let n = s.len();
            Ok(if n % 2 == 1 { s[n / 2] } else { (s[n / 2 - 1] + s[n / 2]) * 0.5 })
        }
        "stdev" => {
            need_at_least(name, args, 1)?;
            let m = args.iter().sum::<f64>() / args.len() as f64;
            let v = args.iter().map(|x| (x - m) * (x - m)).sum::<f64>() / args.len() as f64;
            Ok(v.sqrt())
        }
        "and" => { need_args(name, args, 2)?; Ok(((args[0] as i64) & (args[1] as i64)) as f64) }
        "or" => { need_args(name, args, 2)?; Ok(((args[0] as i64) | (args[1] as i64)) as f64) }
        "xor" => { need_args(name, args, 2)?; Ok(((args[0] as i64) ^ (args[1] as i64)) as f64) }
        "not" => { need_args(name, args, 1)?; Ok((!(args[0] as i64)) as f64) }
        "shl" => { need_args(name, args, 2)?; Ok(((args[0] as i64).wrapping_shl((args[1] as u32).min(63))) as f64) }
        "shr" => { need_args(name, args, 2)?; Ok(((args[0] as i64).wrapping_shr((args[1] as u32).min(63))) as f64) }
        _ => Err(format!("Unknown function '{}'", name)),
    }
}

pub fn format_number(val: f64, fmt: NumFormat) -> String {
    if val.is_nan() {
        return "NaN".into();
    }
    if val.is_infinite() {
        return if val.is_sign_positive() { "Infinity" } else { "-Infinity" }.into();
    }
    let v = val;
    match fmt {
        NumFormat::Auto => {
            if v == 0.0 {
                return "0".into();
            }
            if v.abs() >= 1e12 || v.abs() < 1e-7 {
                return format!("{:.6e}", v);
            }
            let s = format!("{:.10}", v);
            let trimmed = s.trim_end_matches('0').trim_end_matches('.');
            if trimmed == "-0" { "0".into() } else { trimmed.to_string() }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn invalid_math_does_not_change_answers_or_variables() {
        let mut env = CalcEnv::default();
        eval_expr("x=23", &mut env).unwrap();
        for expr in ["x=sqrt(-1)", "1e999", "clamp(1,sqrt(-2),sqrt(-1))",
                     "ncr(4,1.5)", "npr(1000000000,999999999)", "10 mod"] {
            assert!(eval_expr(expr, &mut env).is_err(), "{expr}");
        }
        assert_eq!(env.ans, 23.0);
        assert_eq!(env.vars["x"], 23.0);
        for op in ["-", "1^", "sin("] {
            assert!(eval_expr(&(op.repeat(200) + "1"), &mut env).is_err());
        }
    }

    #[test]
    fn percentages_signed_modulo_and_small_results() {
        let mut env = CalcEnv::default();
        assert_eq!(eval_expr("50%+2", &mut env).unwrap().0, 2.5);
        assert_eq!(eval_expr("5 mod -2", &mut env).unwrap().0, 1.0);
        assert_ne!(format_number(1e-16, NumFormat::Auto), "0");
    }

    #[test]
    fn precedence_trig_gamma_bitwise_and_forgiving() {
        let mut env = CalcEnv::default();
        let (v, _) = eval_expr("sin(30) + sqrt(16) + 2^3", &mut env).unwrap();
        assert!((v - 12.5).abs() < 1e-9);
        assert_eq!(format_number(v, env.format), "12.5");

        let (b, _) = eval_expr("0xFF & 0x0F", &mut env).unwrap();
        assert_eq!(b as i64, 15);

        let (g, _) = eval_expr("5! + ncr(6, 2) + gcd(24, 36)", &mut env).unwrap();
        assert_eq!(g as i64, 120 + 15 + 12);

        let (imp, _) = eval_expr("2(3 + 4)", &mut env).unwrap();
        assert_eq!(imp, 14.0);

        let (assign, name) = eval_expr("r = 10", &mut env).unwrap();
        assert_eq!(name.as_deref(), Some("r"));
        assert_eq!(assign, 10.0);
        let (area, _) = eval_expr("2r", &mut env).unwrap();
        assert_eq!(area, 20.0);

        let (fp, _) = eval_forgiving("sqrt(9", &mut env).unwrap();
        assert_eq!(fp, 3.0);
        let (fp2, _) = eval_forgiving("12 + 3 *", &mut env).unwrap();
        assert_eq!(fp2, 15.0);
        // Live forgiving preview must not clobber ans
        assert_eq!(env.ans, 20.0);
    }
}
