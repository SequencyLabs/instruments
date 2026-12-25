//! Penalized B-spline baseline estimation.

use crate::error::{Error, Kind, Result};
use crate::types::VendorFormat;

const DEFAULT_NUM_KNOTS: usize = 100;
const DEFAULT_MAX_ITER: usize = 100;
const DEFAULT_TOL: f64 = 1e-6;
const D3_COEFFS: [f64; 4] = [-1.0, 3.0, -3.0, 1.0];

/// Fits a baseline using Iterative Reweighted Spline Quantile Regression (IRSQR).
///
/// Matches `pybaselines.Baseline(x_data=x).irsqr(y, lam=lam, quantile=quantile)` with
/// cubic P-splines (`num_knots=100`, `spline_degree=3`, `diff_order=3`, `max_iter=100`,
/// `tol=1e-6`).
///
/// # Errors
///
/// Returns [`Error::Invalid`] if `x` and `y` differ in length, have fewer than four points,
/// contain non-finite values, span zero width, or have out-of-range parameters.
pub fn irsqr(x: &[f64], y: &[f64], lam: f64, quantile: f64) -> Result<Vec<f64>> {
    irsqr_with(
        x,
        y,
        lam,
        quantile,
        DEFAULT_NUM_KNOTS,
        DEFAULT_MAX_ITER,
        DEFAULT_TOL,
    )
}

pub(crate) fn irsqr_with(
    x: &[f64],
    y: &[f64],
    lam: f64,
    quantile: f64,
    num_knots: usize,
    max_iter: usize,
    tol: f64,
) -> Result<Vec<f64>> {
    if x.len() != y.len() || x.len() < 4 {
        return Err(bad(
            "irsqr requires equal-length x and y with at least 4 points",
        ));
    }
    if !lam.is_finite() || lam <= 0.0 {
        return Err(bad("lam must be finite and positive"));
    }
    if !quantile.is_finite() || quantile <= 0.0 || quantile >= 1.0 {
        return Err(bad("quantile must be between 0 and 1"));
    }
    if num_knots < 2 {
        return Err(bad("num_knots must be at least 2"));
    }
    if !tol.is_finite() || tol < 0.0 {
        return Err(bad("tol must be finite and non-negative"));
    }

    let mut x_min = f64::INFINITY;
    let mut x_max = f64::NEG_INFINITY;
    for (&xi, &yi) in x.iter().zip(y) {
        if !xi.is_finite() || !yi.is_finite() {
            return Err(bad("x and y must contain only finite values"));
        }
        x_min = x_min.min(xi);
        x_max = x_max.max(xi);
    }
    let span = x_max - x_min;
    if !span.is_finite() || span <= 0.0 {
        return Err(bad("x must span a positive finite interval"));
    }

    let num_bases = num_knots + 2;
    let max_seg = num_knots - 2;
    let inv_dx = (num_knots - 1) as f64 / span;

    let mut basis = Vec::with_capacity(x.len());
    for &xi in x {
        let s = (xi - x_min) * inv_dx;
        let seg = (s.floor() as isize).clamp(0, max_seg as isize) as usize;
        let u = (s - seg as f64).clamp(0.0, 1.0);
        let om = 1.0 - u;
        let u2 = u * u;
        let u3 = u2 * u;
        let b = [
            (om * om * om) / 6.0,
            (3.0 * u3 - 6.0 * u2 + 4.0) / 6.0,
            (-3.0 * u3 + 3.0 * u2 + 3.0 * u + 1.0) / 6.0,
            u3 / 6.0,
        ];
        basis.push((seg, b));
    }

    let mut penalty = vec![[0.0; 4]; num_bases];
    for r in 0..num_bases.saturating_sub(3) {
        for a in 0..4 {
            let la = lam * D3_COEFFS[a];
            for b in 0..=a {
                penalty[r + b][a - b] += la * D3_COEFFS[b];
            }
        }
    }

    let mut weights = vec![1.0; y.len()];
    let mut old_coef = vec![0.0; num_bases];
    let mut coef = vec![0.0; num_bases];
    let mut ab = vec![[0.0; 4]; num_bases];
    let mut rhs = vec![0.0; num_bases];
    let mut baseline = vec![0.0; y.len()];

    for _ in 0..=max_iter {
        ab.copy_from_slice(&penalty);
        rhs.fill(0.0);
        for (&(seg, b), (&yi, &wi)) in basis.iter().zip(y.iter().zip(&weights)) {
            for j in 0..4 {
                let wj = b[j] * wi;
                rhs[seg + j] += wj * yi;
                for k in 0..=j {
                    ab[seg + k][j - k] += wj * b[k];
                }
            }
        }

        if !solve_banded_spd(&mut ab, &rhs, &mut coef) {
            return Err(bad("singular or non-positive-definite P-spline system"));
        }

        for (&(seg, b), out) in basis.iter().zip(&mut baseline) {
            *out = b[0] * coef[seg]
                + b[1] * coef[seg + 1]
                + b[2] * coef[seg + 2]
                + b[3] * coef[seg + 3];
        }

        let mut diff_sq = 0.0;
        let mut old_sq = 0.0;
        for (&o, &n) in old_coef.iter().zip(&coef) {
            let d = n - o;
            diff_sq += d * d;
            old_sq += o * o;
        }
        let rel_diff = diff_sq.sqrt() / old_sq.sqrt().max(f64::EPSILON);
        if rel_diff < tol {
            break;
        }

        old_coef.copy_from_slice(&coef);
        let max_abs_fit = baseline
            .iter()
            .fold(0.0_f64, |acc, &val| acc.max(val.abs()));
        let eps = (max_abs_fit * 1e-6).powi(2).max(f64::EPSILON);
        for ((&yi, &bi), wi) in y.iter().zip(&baseline).zip(&mut weights) {
            let r = yi - bi;
            let num = if r > 0.0 { quantile } else { 1.0 - quantile };
            *wi = num / (r * r + eps).sqrt();
        }
    }

    Ok(baseline)
}

fn solve_banded_spd(ab: &mut [[f64; 4]], rhs: &[f64], out: &mut [f64]) -> bool {
    let m = ab.len();
    for j in 0..m {
        let mut diag = ab[j][0];
        for k in j.saturating_sub(3)..j {
            let v = ab[k][j - k];
            diag -= v * v;
        }
        if !diag.is_finite() || diag <= 0.0 {
            return false;
        }
        let ljj = diag.sqrt();
        ab[j][0] = ljj;
        let d_max = 3.min(m - 1 - j);
        for d in 1..=d_max {
            let mut s = ab[j][d];
            let k_lo = (j + d).saturating_sub(3);
            for k in k_lo..j {
                s -= ab[k][j + d - k] * ab[k][j - k];
            }
            ab[j][d] = s / ljj;
        }
    }

    for j in 0..m {
        let mut s = rhs[j];
        for k in j.saturating_sub(3)..j {
            s -= ab[k][j - k] * out[k];
        }
        out[j] = s / ab[j][0];
    }

    for j in (0..m).rev() {
        let mut s = out[j];
        let d_max = 3.min(m - 1 - j);
        for d in 1..=d_max {
            s -= ab[j][d] * out[j + d];
        }
        out[j] = s / ab[j][0];
    }

    true
}

fn bad(message: &'static str) -> Error {
    Error::invalid(VendorFormat::Unknown, Kind::malformed(message))
}
