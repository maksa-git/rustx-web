use crate::engine::{eval_with_x, CalcEnv};
use chrono::{Datelike, Duration, Months, NaiveDate};

pub fn numeric_derivative(expr: &str, x: f64, env: &CalcEnv) -> Option<f64> {
    let h = (1e-5 * x.abs().max(1.0)).max(1e-6);
    let f1 = eval_with_x(expr, x + h, env).ok()?;
    let f0 = eval_with_x(expr, x - h, env).ok()?;
    if f1.is_finite() && f0.is_finite() {
        Some((f1 - f0) / (2.0 * h))
    } else {
        None
    }
}

pub fn composite_simpson_integral(expr: &str, a: f64, b: f64, n_half: usize, env: &CalcEnv) -> Result<f64, String> {
    if !a.is_finite() || !b.is_finite() {
        return Err("Invalid bounds".into());
    }
    if (b - a).abs() < 1e-15 {
        return Ok(0.0);
    }
    let n = (n_half * 2).clamp(20, 4000);
    let h = (b - a) / (n as f64);
    let mut sum = eval_with_x(expr, a, env)? + eval_with_x(expr, b, env)?;
    for i in 1..n {
        let x = a + (i as f64) * h;
        let y = eval_with_x(expr, x, env)?;
        if !y.is_finite() {
            return Err("Singularity inside integration range".into());
        }
        sum += if i % 2 == 1 { 4.0 * y } else { 2.0 * y };
    }
    Ok(sum * h / 3.0)
}

pub fn find_roots_in_range(expr: &str, xmin: f64, xmax: f64, env: &CalcEnv) -> Vec<f64> {
    let steps = 400usize;
    let dx = (xmax - xmin) / (steps as f64);
    let mut roots = Vec::new();
    let mut prev_x = xmin;
    let mut prev_y = eval_with_x(expr, prev_x, env).ok();

    for i in 1..=steps {
        let cur_x = xmin + (i as f64) * dx;
        let cur_y = eval_with_x(expr, cur_x, env).ok();
        if let (Some(y0), Some(y1)) = (prev_y, cur_y) {
            if y0.is_finite() && y1.is_finite() {
                if y0.abs() < 1e-10 {
                    push_unique_root(&mut roots, prev_x);
                } else if y0 * y1 < 0.0 && (y1 - y0).abs() < 1e4 {
                    let mut lo = prev_x;
                    let mut hi = cur_x;
                    let mut y_lo = y0;
                    for _ in 0..48 {
                        let mid = 0.5 * (lo + hi);
                        let ym = match eval_with_x(expr, mid, env) {
                            Ok(v) if v.is_finite() => v,
                            _ => break,
                        };
                        if ym.abs() < 1e-12 {
                            lo = mid;
                            hi = mid;
                            break;
                        }
                        if y_lo * ym <= 0.0 {
                            hi = mid;
                        } else {
                            lo = mid;
                            y_lo = ym;
                        }
                    }
                    let r = 0.5 * (lo + hi);
                    if let Ok(check) = eval_with_x(expr, r, env) {
                        if check.abs() < 1e-3 {
                            push_unique_root(&mut roots, r);
                        }
                    }
                }
            }
        }
        prev_x = cur_x;
        prev_y = cur_y;
    }
    roots
}

fn push_unique_root(roots: &mut Vec<f64>, val: f64) {
    let clean = if val.abs() < 1e-11 { 0.0 } else { val };
    if !roots.iter().any(|&r| (r - clean).abs() < 1e-4) {
        roots.push(clean);
    }
}

pub struct LoanResult {
    pub monthly: f64,
    pub total_paid: f64,
    pub total_interest: f64,
}

pub fn solve_loan(principal: f64, annual_rate_pct: f64, months: f64) -> LoanResult {
    let n = months.max(1.0);
    let r = (annual_rate_pct / 100.0) / 12.0;
    let monthly = if r.abs() < 1e-12 {
        principal / n
    } else {
        let pow = (1.0 + r).powf(n);
        principal * (r * pow) / (pow - 1.0)
    };
    let total_paid = monthly * n;
    let total_interest = total_paid - principal;
    LoanResult {
        monthly,
        total_paid,
        total_interest,
    }
}

pub struct CompoundResult {
    pub future_value: f64,
    pub total_contrib: f64,
    pub interest_earned: f64,
}

pub fn solve_compound(
    principal: f64,
    monthly_contrib: f64,
    annual_rate_pct: f64,
    years: f64,
    comp_per_year: f64,
) -> CompoundResult {
    let n = comp_per_year.max(1.0);
    let r = annual_rate_pct / 100.0;
    let t = years.max(0.0);
    let fv_p = principal * (1.0 + r / n).powf(n * t);
    let m_months = (t * 12.0).round() as usize;
    let rm = (1.0 + r / n).powf(n / 12.0) - 1.0;
    let fv_c = if rm.abs() < 1e-12 {
        monthly_contrib * (m_months as f64)
    } else {
        monthly_contrib * (((1.0 + rm).powi(m_months as i32) - 1.0) / rm)
    };
    let future_value = fv_p + fv_c;
    let total_contrib = principal + monthly_contrib * (m_months as f64);
    CompoundResult {
        future_value,
        total_contrib,
        interest_earned: future_value - total_contrib,
    }
}

pub struct DateDiffResult {
    pub days: i64,
    pub weeks: i64,
    pub rem_days: i64,
    pub approx_years: f64,
    pub approx_months: f64,
}

pub fn date_difference(from_str: &str, to_str: &str) -> Result<DateDiffResult, String> {
    let d1 = NaiveDate::parse_from_str(from_str.trim(), "%Y-%m-%d")
        .map_err(|_| "Start date must be YYYY-MM-DD".to_string())?;
    let d2 = NaiveDate::parse_from_str(to_str.trim(), "%Y-%m-%d")
        .map_err(|_| "End date must be YYYY-MM-DD".to_string())?;
    let days = (d2 - d1).num_days();
    let abs_d = days.abs();
    Ok(DateDiffResult {
        days,
        weeks: abs_d / 7,
        rem_days: abs_d % 7,
        approx_years: days as f64 / 365.2425,
        approx_months: (d2.year() - d1.year()) as f64 * 12.0
            + (d2.month() as f64 - d1.month() as f64)
            + (d2.day() as f64 - d1.day() as f64) / 30.4375,
    })
}

pub fn date_add(start_str: &str, days: i64, months: i32) -> Result<String, String> {
    let d = NaiveDate::parse_from_str(start_str.trim(), "%Y-%m-%d")
        .map_err(|_| "Date must be YYYY-MM-DD".to_string())?;
    let shifted = if months >= 0 {
        d.checked_add_months(Months::new(months as u32))
    } else {
        d.checked_sub_months(Months::new((-months) as u32))
    }
    .ok_or("Month offset out of range")?;
    let out = shifted
        .checked_add_signed(Duration::days(days))
        .ok_or("Day offset out of range")?;
    Ok(out.format("%Y-%m-%d").to_string())
}

pub fn solve_quadratic(a: f64, b: f64, c: f64) -> Vec<String> {
    if a.abs() < 1e-12 {
        if b.abs() < 1e-12 {
            return vec![if c.abs() < 1e-12 { "All x satisfy equation".into() } else { "No solution".into() }];
        }
        return vec![format!("x = {:.8}", -c / b)];
    }
    let disc = b * b - 4.0 * a * c;
    let two_a = 2.0 * a;
    if disc > 1e-12 {
        let sd = disc.sqrt();
        vec![
            format!("x1 = {}", fmt_clean((-b + sd) / two_a)),
            format!("x2 = {}", fmt_clean((-b - sd) / two_a)),
        ]
    } else if disc.abs() <= 1e-12 {
        vec![format!("x = {} (double)", fmt_clean(-b / two_a))]
    } else {
        let re = -b / two_a;
        let im = (-disc).sqrt() / two_a.abs();
        vec![
            format!("x1 = {} + {}i", fmt_clean(re), fmt_clean(im)),
            format!("x2 = {} - {}i", fmt_clean(re), fmt_clean(im)),
        ]
    }
}

pub fn solve_cubic(a: f64, b: f64, c: f64, d: f64) -> Vec<String> {
    if a.abs() < 1e-12 {
        return solve_quadratic(b, c, d);
    }
    let b1 = b / a;
    let c1 = c / a;
    let d1 = d / a;
    let p = c1 - b1 * b1 / 3.0;
    let q = (2.0 * b1.powi(3)) / 27.0 - (b1 * c1) / 3.0 + d1;
    let disc = (q * q) / 4.0 + (p * p * p) / 27.0;
    let shift = -b1 / 3.0;
    if disc > 1e-12 {
        let s = disc.sqrt();
        let u = (-q / 2.0 + s).cbrt();
        let v = (-q / 2.0 - s).cbrt();
        let r1 = u + v + shift;
        let re = -0.5 * (u + v) + shift;
        let im = (3.0f64.sqrt() * 0.5) * (u - v).abs();
        vec![
            format!("x1 = {}", fmt_clean(r1)),
            format!("x2 = {} + {}i", fmt_clean(re), fmt_clean(im)),
            format!("x3 = {} - {}i", fmt_clean(re), fmt_clean(im)),
        ]
    } else if disc.abs() <= 1e-12 && p.abs() < 1e-12 {
        vec![format!("x = {} (triple)", fmt_clean(shift))]
    } else {
        let r = (-p / 3.0).max(0.0).sqrt();
        let phi = ((-q / 2.0) / (r.powi(3).max(1e-15))).clamp(-1.0, 1.0).acos();
        let x1 = 2.0 * r * (phi / 3.0).cos() + shift;
        let x2 = 2.0 * r * ((phi + std::f64::consts::TAU) / 3.0).cos() + shift;
        let x3 = 2.0 * r * ((phi + 2.0 * std::f64::consts::TAU) / 3.0).cos() + shift;
        vec![
            format!("x1 = {}", fmt_clean(x1)),
            format!("x2 = {}", fmt_clean(x2)),
            format!("x3 = {}", fmt_clean(x3)),
        ]
    }
}

pub fn solve_matrix(n: usize, a: &[Vec<f64>], rhs: &[f64]) -> Result<(f64, Vec<Vec<f64>>, Vec<Vec<f64>>, Vec<f64>), String> {
    let mut aug = vec![vec![0.0; n * 2]; n];
    let mut lin = vec![vec![0.0; n + 1]; n];
    for r in 0..n {
        for c in 0..n {
            aug[r][c] = a[r][c];
            lin[r][c] = a[r][c];
        }
        aug[r][n + r] = 1.0;
        lin[r][n] = rhs[r];
    }

    let mut det = 1.0f64;
    for col in 0..n {
        let mut pivot = col;
        let mut best = aug[col][col].abs();
        for r in (col + 1)..n {
            if aug[r][col].abs() > best {
                best = aug[r][col].abs();
                pivot = r;
            }
        }
        if best < 1e-12 {
            return Err("Singular matrix (determinant ≈ 0)".into());
        }
        if pivot != col {
            aug.swap(pivot, col);
            lin.swap(pivot, col);
            det = -det;
        }
        let piv = aug[col][col];
        det *= piv;
        for c in 0..(n * 2) {
            aug[col][c] /= piv;
        }
        for c in 0..=n {
            lin[col][c] /= piv;
        }
        for r in 0..n {
            if r != col {
                let f = aug[r][col];
                for c in 0..(n * 2) {
                    aug[r][c] -= f * aug[col][c];
                }
                let fl = lin[r][col];
                for c in 0..=n {
                    lin[r][c] -= fl * lin[col][c];
                }
            }
        }
    }

    let inv: Vec<Vec<f64>> = aug.into_iter().map(|row| row[n..].to_vec()).collect();
    let mut transpose = vec![vec![0.0; n]; n];
    for r in 0..n {
        for c in 0..n {
            transpose[c][r] = a[r][c];
        }
    }
    let sol: Vec<f64> = lin.into_iter().map(|row| row[n]).collect();
    Ok((det, transpose, inv, sol))
}

pub struct StatsSummary {
    pub count: usize,
    pub sum: f64,
    pub mean: f64,
    pub median: f64,
    pub mode: String,
    pub min: f64,
    pub max: f64,
    pub range: f64,
    pub pop_sd: f64,
    pub sample_sd: f64,
    pub q1: f64,
    pub q3: f64,
    pub iqr: f64,
}

fn percentile_sorted(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    if sorted.len() == 1 {
        return sorted[0];
    }
    let pos = p * ((sorted.len() - 1) as f64);
    let lo = pos.floor() as usize;
    let hi = pos.ceil() as usize;
    let frac = pos - (lo as f64);
    sorted[lo] * (1.0 - frac) + sorted[hi] * frac
}

pub fn compute_stats(raw: &str) -> Result<StatsSummary, String> {
    let mut vals: Vec<f64> = Vec::new();
    for tok in raw.split(|c: char| c == ',' || c == ';' || c.is_whitespace()) {
        let t = tok.trim();
        if !t.is_empty() {
            let v: f64 = t.parse().map_err(|_| format!("Invalid number '{}'", t))?;
            if v.is_finite() {
                vals.push(v);
            }
        }
    }
    if vals.is_empty() {
        return Err("Enter numbers separated by space or comma".into());
    }
    let count = vals.len();
    let sum: f64 = vals.iter().sum();
    let mean = sum / count as f64;
    vals.sort_by(|a, b| a.total_cmp(b));
    let min = vals[0];
    let max = vals[count - 1];
    let range = max - min;
    let median = percentile_sorted(&vals, 0.5);
    let q1 = percentile_sorted(&vals, 0.25);
    let q3 = percentile_sorted(&vals, 0.75);
    let var_num: f64 = vals.iter().map(|x| (x - mean) * (x - mean)).sum();
    let pop_sd = (var_num / count as f64).sqrt();
    let sample_sd = if count > 1 {
        (var_num / (count - 1) as f64).sqrt()
    } else {
        0.0
    };

    let mut counts: Vec<(String, usize)> = Vec::new();
    for &v in &vals {
        let k = fmt_clean(v);
        if let Some(entry) = counts.iter_mut().find(|(s, _)| s == &k) {
            entry.1 += 1;
        } else {
            counts.push((k, 1));
        }
    }
    let best_c = counts.iter().map(|(_, c)| *c).max().unwrap_or(1);
    let mode = if best_c <= 1 {
        "None".into()
    } else {
        counts
            .into_iter()
            .filter(|(_, c)| *c == best_c)
            .map(|(k, _)| k)
            .take(3)
            .collect::<Vec<_>>()
            .join(", ")
    };

    Ok(StatsSummary {
        count,
        sum,
        mean,
        median,
        mode,
        min,
        max,
        range,
        pop_sd,
        sample_sd,
        q1,
        q3,
        iqr: q3 - q1,
    })
}

pub fn fmt_clean(v: f64) -> String {
    if !v.is_finite() {
        return v.to_string();
    }
    if v.abs() < 1e-12 {
        return "0".into();
    }
    let s = format!("{:.8}", v);
    let t = s.trim_end_matches('0').trim_end_matches('.');
    if t == "-0" { "0".into() } else { t.to_string() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::engine::AngleMode;

    #[test]
    fn integral_roots_loan_date_matrix_and_stats() {
        let mut env = CalcEnv::default();
        env.angle = AngleMode::Rad;
        let area = composite_simpson_integral("sin(x)", 0.0, std::f64::consts::PI, 100, &env).unwrap();
        assert!((area - 2.0).abs() < 1e-7);
        let roots = find_roots_in_range("x^2 - 4", -5.0, 5.0, &env);
        assert_eq!(roots.len(), 2);
        assert!((roots[0] + 2.0).abs() < 1e-6);
        assert!((roots[1] - 2.0).abs() < 1e-6);

        let loan = solve_loan(200_000.0, 6.0, 360.0);
        assert!((loan.monthly - 1199.10).abs() < 0.05);

        let diff = date_difference("2026-01-01", "2026-01-31").unwrap();
        assert_eq!(diff.days, 30);

        let q = solve_quadratic(1.0, 0.0, 1.0);
        assert!(q[0].contains('i'));

        let a = vec![
            vec![2.0, 1.0, -1.0],
            vec![-3.0, -1.0, 2.0],
            vec![-2.0, 1.0, 2.0],
        ];
        let b = vec![8.0, -11.0, -3.0];
        let (det, _, _, sol) = solve_matrix(3, &a, &b).unwrap();
        assert!((det + 1.0).abs() < 1e-6);
        assert!((sol[0] - 2.0).abs() < 1e-6);
        assert!((sol[1] - 3.0).abs() < 1e-6);
        assert!((sol[2] + 1.0).abs() < 1e-6);

        let st = compute_stats("10, 20, 20, 40, 50").unwrap();
        assert_eq!(st.count, 5);
        assert!((st.mean - 28.0).abs() < 1e-9);
        assert_eq!(st.mode, "20");
    }
}
