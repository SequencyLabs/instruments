//! Strongest chromatographic ion extraction for LC-MS runs.

use crate::types::Polarity;

const ION_COUNT: usize = 15;
const SMOOTH: usize = 5;
const SKIP_START_MIN: f64 = 0.3;
const SKIP_END_FRAC: f64 = 0.1;
const MIN_MZ_GAP: f64 = 1.5;

/// One chromatographic ion peak extracted from an LC-MS polarity trace.
#[derive(Debug, Clone, Copy, PartialEq)]
#[cfg_attr(feature = "python", pyo3::pyclass(get_all))]
pub struct IonPeak {
    /// Mass-to-charge ratio of the ion bin.
    pub mz: f64,
    /// Baseline-subtracted smoothed peak height.
    pub height: f64,
    /// Retention time of the smoothed apex, in minutes.
    pub rt_min: f64,
}

/// Strongest chromatographic ions for one MS polarity.
#[derive(Debug, Clone, PartialEq)]
#[cfg_attr(feature = "python", pyo3::pyclass(get_all))]
pub struct IonSpectrum {
    /// Ion polarity.
    pub polarity: Polarity,
    /// Strongest distinct ions, sorted by descending height.
    pub peaks: Vec<IonPeak>,
}

pub(crate) struct IonWindow<'a> {
    rt: &'a [f64],
    keep: Vec<bool>,
    merged: Vec<(usize, f64)>,
    sort_buf: Vec<f64>,
    dense_buf: Vec<f64>,
}

impl<'a> IonWindow<'a> {
    pub(crate) fn new(rt: &'a [f64]) -> Option<Self> {
        if rt.len() < SMOOTH {
            return None;
        }
        let mut rt_max = f64::NEG_INFINITY;
        for &t in rt {
            if t.is_nan() {
                return None;
            }
            if t > rt_max {
                rt_max = t;
            }
        }
        let hi_rt = rt_max * (1.0 - SKIP_END_FRAC);
        let half = SMOOTH / 2;
        let times = &rt[half..rt.len() - half];
        let keep: Vec<bool> = times
            .iter()
            .map(|&t| t >= SKIP_START_MIN && t <= hi_rt)
            .collect();
        if !keep.iter().any(|&k| k) {
            return None;
        }
        Some(Self {
            rt,
            keep,
            merged: Vec::new(),
            sort_buf: Vec::new(),
            dense_buf: Vec::new(),
        })
    }

    pub(crate) fn column_peak_sparse(
        &mut self,
        mz: f64,
        entries: &[(u32, f64)],
    ) -> Option<IonPeak> {
        self.merged.clear();
        for &(row_u32, val) in entries {
            let row = row_u32 as usize;
            if let Some(last) = self.merged.last_mut()
                && last.0 == row
            {
                last.1 += val;
            } else {
                self.merged.push((row, val));
            }
        }
        self.merged.retain(|&(_, v)| v != 0.0);
        if self.merged.is_empty() {
            return None;
        }
        if self.merged.iter().any(|&(_, v)| v.is_nan()) {
            return None;
        }

        let nrows = self.rt.len();
        let med = sparse_median(&self.merged, nrows, &mut self.sort_buf);
        let (best_h, best_w) = if med < 0.0 || self.merged.len() * 4 >= nrows {
            self.dense_buf.clear();
            self.dense_buf.resize(nrows, 0.0);
            for &(row, val) in &self.merged {
                self.dense_buf[row] = val;
            }
            max_smoothed_dense(&self.dense_buf, med, &self.keep)
        } else {
            max_smoothed_sparse(&self.merged, med, &self.keep)
        };
        (best_h > 0.0).then_some(IonPeak {
            mz,
            height: best_h,
            rt_min: self.rt[best_w + SMOOTH / 2],
        })
    }
}

pub(crate) fn select_strongest(
    polarity: Polarity,
    mut candidates: Vec<IonPeak>,
) -> Option<IonSpectrum> {
    candidates.sort_by(|a, b| {
        b.height
            .total_cmp(&a.height)
            .then_with(|| b.mz.total_cmp(&a.mz))
    });
    let mut found: Vec<IonPeak> = Vec::with_capacity(ION_COUNT);
    for cand in candidates {
        if cand.height <= 0.0 || found.len() == ION_COUNT {
            break;
        }
        if found.iter().all(|p| (cand.mz - p.mz).abs() >= MIN_MZ_GAP) {
            found.push(cand);
        }
    }
    (!found.is_empty()).then_some(IonSpectrum {
        polarity,
        peaks: found,
    })
}

fn sparse_median(merged: &[(usize, f64)], nrows: usize, buf: &mut Vec<f64>) -> f64 {
    let neg = merged.iter().filter(|&&(_, v)| v < 0.0).count();
    let zeros = nrows - merged.len();
    let neg_and_zero = neg + zeros;
    let mid = nrows / 2;

    if nrows % 2 == 1 {
        return sparse_order_stat(merged, neg, neg_and_zero, mid, buf);
    }
    let lo_idx = mid - 1;
    if lo_idx >= neg && mid < neg_and_zero {
        return 0.0;
    }
    let lo_val = sparse_order_stat(merged, neg, neg_and_zero, lo_idx, buf);
    let hi_val = sparse_order_stat(merged, neg, neg_and_zero, mid, buf);
    0.5 * (lo_val + hi_val)
}

fn sparse_order_stat(
    merged: &[(usize, f64)],
    neg: usize,
    neg_and_zero: usize,
    idx: usize,
    buf: &mut Vec<f64>,
) -> f64 {
    if idx < neg {
        buf.clear();
        buf.extend(merged.iter().map(|&(_, v)| v).filter(|&v| v < 0.0));
        let (_, val, _) = buf.select_nth_unstable_by(idx, f64::total_cmp);
        *val
    } else if idx < neg_and_zero {
        0.0
    } else {
        buf.clear();
        buf.extend(merged.iter().map(|&(_, v)| v).filter(|&v| v > 0.0));
        let target = idx - neg_and_zero;
        let (_, val, _) = buf.select_nth_unstable_by(target, f64::total_cmp);
        *val
    }
}

fn max_smoothed_dense(values: &[f64], med: f64, keep: &[bool]) -> (f64, usize) {
    let mut best_h = f64::NEG_INFINITY;
    let mut best_w = 0usize;
    for (w, &kept) in keep.iter().enumerate() {
        if !kept {
            continue;
        }
        let sum = (values[w] - med)
            + (values[w + 1] - med)
            + (values[w + 2] - med)
            + (values[w + 3] - med)
            + (values[w + 4] - med);
        let avg = sum / SMOOTH as f64;
        if avg > best_h {
            best_h = avg;
            best_w = w;
        }
    }
    (best_h, best_w)
}

fn max_smoothed_sparse(merged: &[(usize, f64)], med: f64, keep: &[bool]) -> (f64, usize) {
    let w_len = keep.len();
    let mut best_h = 0.0_f64;
    let mut best_w = 0usize;
    let mut lo = 0usize;
    let mut hi = 0usize;
    let mut w = 0usize;

    while hi < merged.len() || lo < hi {
        if lo == hi {
            w = w.max(merged[hi].0.saturating_sub(SMOOTH - 1));
            if w >= w_len {
                break;
            }
        }
        while hi < merged.len() && merged[hi].0 < w + SMOOTH {
            hi += 1;
        }
        while lo < hi && merged[lo].0 < w {
            lo += 1;
        }
        if lo == hi {
            continue;
        }
        if keep[w] {
            let sum: f64 = merged[lo..hi].iter().map(|&(_, v)| v).sum();
            let avg = sum / SMOOTH as f64 - med;
            if avg > best_h {
                best_h = avg;
                best_w = w;
            }
        }
        w += 1;
        if w >= w_len {
            break;
        }
    }

    (best_h, best_w)
}
