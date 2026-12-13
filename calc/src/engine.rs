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
    Sci,
    Eng,
    Fix(usize),
}

impl NumFormat {
    pub fn label(self) -> String {
        match self {
            NumFormat::Auto => "AUTO".into(),
            NumFormat::Sci => "SCI".into(),
            NumFormat::Eng => "ENG".into(),
            NumFormat::Fix(n) => format!("FIX{}", n),
        }
    }
}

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
                out.push(Tok::Percent);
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
                Some(Tok::Percent) => {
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
                        Some(Tok::Num(_) | Tok::Ident(_) | Tok::LParen | Tok::Plus | Tok::Minus)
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
    let toks = tokenize(trimmed)?;
    if toks.len() >= 3 {
        if let (Tok::Ident(ref name), Tok::Eq) = (&toks[0], &toks[1]) {
            if is_reserved_const(name) {
                return Err(format!("Cannot overwrite constant '{}'", name));
            }
            let mut p = Parser {
                toks: toks[2..].to_vec(),
                pos: 0,
                env,
            };
            let v = p.parse_bitor()?;
            if p.pos != p.toks.len() {
                return Err("Unexpected trailing tokens".into());
            }
            env.vars.insert(name.clone(), v);
            env.ans = v;
            return Ok((v, Some(name.clone())));
        }
    }
    let mut p = Parser { toks, pos: 0, env };
    let v = p.parse_bitor()?;
    if p.pos != p.toks.len() {
        return Err("Unexpected trailing tokens".into());
    }
    env.ans = v;
    Ok((v, None))
}

pub fn eval_with_x(expr: &str, x: f64, env: &CalcEnv) -> Result<f64, String> {
    let toks = tokenize(expr.trim())?;
    let mut tmp = CalcEnv {
        angle: env.angle,
        format: env.format,
        vars: env.vars.clone(),
        memory: env.memory,
        ans: env.ans,
    };
    tmp.vars.insert("x".into(), x);
    let mut p = Parser { toks, pos: 0, env: &tmp };
    let v = p.parse_bitor()?;
    if p.pos != p.toks.len() {
        return Err("Unexpected trailing tokens".into());
    }
    Ok(v)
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
    while d * d <= n {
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
                acc = acc * (n - k + i) as f64 / (i as f64);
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
                Ok(((a / gcd_u64(a, b)) * b) as f64)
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

pub fn approx_fraction(val: f64, max_denom: i64) -> Option<(i64, i64)> {
    if !val.is_finite() || val.abs() > 1e7 || val.fract().abs() < 1e-11 {
        return None;
    }
    let sign = if val < 0.0 { -1 } else { 1 };
    let mut x = val.abs();
    let (mut h0, mut h1) = (0i64, 1i64);
    let (mut k0, mut k1) = (1i64, 0i64);
    for _ in 0..32 {
        let a = x.floor() as i64;
        let next_k = a.saturating_mul(k1).saturating_add(k0);
        if next_k > max_denom {
            break;
        }
        let next_h = a.saturating_mul(h1).saturating_add(h0);
        h0 = h1;
        h1 = next_h;
        k0 = k1;
        k1 = next_k;
        let rem = x - a as f64;
        if rem < 1e-12 {
            break;
        }
        x = 1.0 / rem;
    }
    if k1 <= 1 || k1 > max_denom {
        return None;
    }
    let approx = (sign * h1) as f64 / k1 as f64;
    if (approx - val).abs() < 1e-9 {
        Some((sign * h1, k1))
    } else {
        None
    }
}

pub fn format_number(val: f64, fmt: NumFormat) -> String {
    if val.is_nan() {
        return "NaN".into();
    }
    if val.is_infinite() {
        return if val.is_sign_positive() { "Infinity" } else { "-Infinity" }.into();
    }
    let v = if val.abs() < 1e-14 { 0.0 } else { val };
    match fmt {
        NumFormat::Sci => format!("{:.6e}", v),
        NumFormat::Eng => {
            if v == 0.0 {
                return "0.000e0".into();
            }
            let exp = (v.abs().log10().floor() as i32).div_euclid(3) * 3;
            let mant = v / 10f64.powi(exp);
            let s = format!("{:.6}", mant);
            let m_clean = s.trim_end_matches('0').trim_end_matches('.');
            format!("{}e{}", m_clean, exp)
        }
        NumFormat::Fix(n) => format!("{:.*}", n.min(12), v),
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
    fn precedence_trig_gamma_bitwise_and_fraction() {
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

        assert_eq!(approx_fraction(0.75, 1000), Some((3, 4)));
        assert_eq!(approx_fraction(1.0 / 3.0, 1000), Some((1, 3)));
    }
}
