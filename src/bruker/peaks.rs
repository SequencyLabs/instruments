use crate::binary::decode_text_auto;
use crate::types::{Peak, Trace, prominent_peaks};

const QUIET_HIGH_PPM: f64 = 13.0;
const QUIET_LOW_PPM: f64 = -1.0;
const MIN_WING_POINTS: usize = 64;

/// Finds prominent peaks of a spectrum.
///
/// Each peak has [`x`](Peak::x) and a [`height`](Peak::height) relative to the
/// tallest peak, which is 1. Pass `Some(n)` for `max_peaks` to cap the result
/// count, or `None` for all prominent peaks.
/// It returns no peaks when `x` and `y` have different lengths.
#[must_use]
pub fn pick_peaks(x: &[f64], y: &[f64], max_peaks: Option<usize>) -> Vec<Peak> {
    let (Some(&first), Some(&last)) = (x.first(), x.last()) else {
        return Vec::new();
    };
    if max_peaks == Some(0) || x.len() < 3 || x.len() != y.len() {
        return Vec::new();
    }
    let min_spacing = ((first - last).abs() * 0.0005).max(0.005);
    let peaks = prominent_peaks(x, y, max_peaks, min_spacing, 0.01)
        .into_iter()
        .map(|i| (x[i], y[i]))
        .filter(|&(at, height)| at.is_finite() && height.is_finite() && height > 0.0)
        .collect();
    normalize_peaks(peaks, max_peaks)
}

pub(crate) fn picked(peaklist_xml: Option<&[u8]>, spectrum: Option<&Trace>) -> Vec<Peak> {
    match peaklist_xml.and_then(parse_peaklist_xml) {
        Some(peaks) if !peaks.is_empty() => normalize_peaks(peaks, None),
        _ => spectrum.map_or_else(Vec::new, |trace| {
            let (x, y): (Vec<f64>, Vec<f64>) = trace.points.iter().copied().unzip();
            pick_peaks(&x, &y, None)
        }),
    }
}

fn parse_peaklist_xml(data: &[u8]) -> Option<Vec<(f64, f64)>> {
    let text = decode_text_auto(data);
    let doc = roxmltree::Document::parse(&text).ok()?;
    let number = |v: &str| v.trim().parse::<f64>().ok().filter(|v| v.is_finite());
    Some(
        doc.descendants()
            .filter(|n| n.is_element() && n.tag_name().name() == "Peak1D")
            .filter_map(|n| {
                Some((
                    n.attribute("F1")
                        .or_else(|| n.attribute("F1_ppm"))
                        .and_then(number)?,
                    n.attribute("intensity").and_then(number)?,
                ))
            })
            .collect(),
    )
}

pub(crate) fn integrals(intrng: &[u8], spectrum: &Trace) -> Vec<Peak> {
    let regions = integral_regions(intrng);
    if regions.is_empty() {
        return Vec::new();
    }
    let baseline = quiet_baseline(&spectrum.points, &regions);
    let descending = spectrum.points.windows(2).all(|w| w[0].0 >= w[1].0);
    let out: Vec<Peak> = regions
        .into_iter()
        .map(|(from, to)| Peak {
            area: Some(region_sum(&spectrum.points, to, from, baseline, descending)),
            start: Some(from),
            end: Some(to),
            ..Peak::default()
        })
        .filter(|p| p.area.is_some_and(f64::is_finite))
        .collect();
    normalize_areas(out)
}

fn normalize_areas(mut out: Vec<Peak>) -> Vec<Peak> {
    let max_abs = out
        .iter()
        .filter_map(|p| p.area)
        .map(f64::abs)
        .fold(0.0_f64, f64::max);
    if max_abs > 0.0 {
        for area in out.iter_mut().filter_map(|p| p.area.as_mut()) {
            *area /= max_abs;
        }
    }
    out
}

fn normalize_peaks(mut peaks: Vec<(f64, f64)>, max_peaks: Option<usize>) -> Vec<Peak> {
    if let Some(limit) = max_peaks
        && peaks.len() > limit
    {
        peaks.sort_by(|a, b| {
            b.1.abs()
                .total_cmp(&a.1.abs())
                .then_with(|| b.0.total_cmp(&a.0))
        });
        peaks.truncate(limit);
    }
    let max_abs = peaks.iter().map(|p| p.1.abs()).fold(0.0_f64, f64::max);
    if max_abs > 0.0 {
        for p in &mut peaks {
            p.1 /= max_abs;
        }
    }
    peaks.sort_by(|a, b| b.0.total_cmp(&a.0));
    peaks
        .into_iter()
        .map(|(x, height)| Peak {
            height: Some(height),
            x: Some(x),
            ..Peak::default()
        })
        .collect()
}

fn integral_regions(data: &[u8]) -> Vec<(f64, f64)> {
    let mut regions: Vec<(f64, f64)> = decode_text_auto(data)
        .lines()
        .filter_map(|line| {
            let mut parts = line.split_whitespace();
            let a = parts.next()?.parse::<f64>().ok()?;
            let b = parts.next()?.parse::<f64>().ok()?;
            (a.is_finite() && b.is_finite() && a != b).then(|| (a.max(b), a.min(b)))
        })
        .collect();
    regions.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| b.1.total_cmp(&a.1)));
    regions
}

fn quiet_baseline(points: &[(f64, f64)], regions: &[(f64, f64)]) -> f64 {
    let in_region = |ppm: f64| regions.iter().any(|&(from, to)| (to..=from).contains(&ppm));
    let mut wing: Vec<f64> = points
        .iter()
        .filter(|&&(ppm, y)| {
            y.is_finite() && (ppm > QUIET_HIGH_PPM || ppm < QUIET_LOW_PPM) && !in_region(ppm)
        })
        .map(|&(_, y)| y)
        .collect();
    if wing.len() >= MIN_WING_POINTS {
        return median(&mut wing).unwrap_or(0.0);
    }
    let mut outside: Vec<f64> = points
        .iter()
        .filter(|&&(ppm, y)| y.is_finite() && !in_region(ppm))
        .map(|&(_, y)| y)
        .collect();
    if let Some(base) = median(&mut outside) {
        return base;
    }
    let mut all: Vec<f64> = points
        .iter()
        .filter(|&&(_, y)| y.is_finite())
        .map(|&(_, y)| y)
        .collect();
    median(&mut all).unwrap_or(0.0)
}

fn region_sum(points: &[(f64, f64)], lo: f64, hi: f64, baseline: f64, descending: bool) -> f64 {
    if descending {
        if lo > hi {
            return 0.0;
        }
        let start = points.partition_point(|&(ppm, _)| ppm > hi);
        let end = points.partition_point(|&(ppm, _)| ppm >= lo);
        points[start..end].iter().map(|&(_, y)| y - baseline).sum()
    } else {
        points
            .iter()
            .filter(|&&(ppm, _)| (lo..=hi).contains(&ppm))
            .map(|&(_, y)| y - baseline)
            .sum()
    }
}

fn median(values: &mut [f64]) -> Option<f64> {
    let n = values.len();
    if n == 0 {
        return None;
    }
    let mid = n / 2;
    let (_, &mut hi, _) = values.select_nth_unstable_by(mid, f64::total_cmp);
    if n % 2 == 1 {
        Some(hi)
    } else {
        let lo = values[..mid]
            .iter()
            .copied()
            .max_by(f64::total_cmp)
            .unwrap_or(hi);
        Some((lo + hi) / 2.0)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn picked_peaklist_xml_keeps_all_peaks_without_cap() {
        let mut xml = String::from("<PeakList><PeakList1D>");
        for i in 0..80 {
            let ppm = 10.0 - f64::from(i) * 0.1;
            let intensity = 100.0 + f64::from(i);
            xml.push_str(&format!(
                r#"<Peak1D F1="{ppm:.3}" intensity="{intensity:.1}"/>"#
            ));
        }
        xml.push_str("</PeakList1D></PeakList>");
        let peaks = picked(Some(xml.as_bytes()), None);
        assert_eq!(peaks.len(), 80);
    }

    #[test]
    fn pick_peaks_uncapped_returns_all_prominent_peaks() {
        let n = 80;
        let mut x = Vec::with_capacity(n * 4);
        let mut y = Vec::with_capacity(n * 4);
        for i in 0..n {
            let base = (n - i) as f64;
            x.extend([base + 0.3, base + 0.2, base + 0.1, base]);
            y.extend([0.0, 10.0, 0.0, 0.0]);
        }
        let peaks = pick_peaks(&x, &y, None);
        assert_eq!(peaks.len(), 80);
    }
}
