use std::collections::BTreeSet;
use std::fmt::Write as _;

use roxmltree::Node;
use sha2::{Digest, Sha256};

use crate::binary::{
    FILETIME_UNIX_EPOCH_SECS, civil_from_days, days_from_civil, file_name, format_filetime_utc,
    is_ascii_digits, py_strip, read_f64_le, read_u64_le,
};
use crate::error::{Error, Kind, Result};
use crate::types::{InstrumentReading, Technique, Trace, VendorFormat};
use crate::xml::{decode_xml, named_descendants, parse_strict};

pub(crate) const SIGNAL_TAG: &[u8; 8] = b"SignHdr\0";
pub(crate) const SFD_MAGIC: &[u8; 12] = b"Spc\0RawSpHdr";
const SPC_TAG: &[u8; 4] = b"Spc\0";
const RAW_SP_HDR_TAG: &[u8; 8] = b"RawSpHdr";
const POINTS_LDIFF_TAG: &[u8; 8] = b"PtsLDiff";
const POINTS_LL2DF_TAG: &[u8; 8] = b"PtsLL2Df";
const HEADER_LEN: usize = 16;
const MAX_UNIX_SECS: i64 = 7_258_118_400;
const STANDARD_WAVELENGTHS_NM: [f64; 3] = [210.0, 254.0, 280.0];

fn block(data: &[u8], at: usize) -> Result<(&[u8; 8], &[u8], usize)> {
    let rest = data.get(at..).unwrap_or_default();
    let (Some(tag), Some(size)) = (rest.first_chunk::<8>(), read_u64_le(rest, 8)) else {
        return Err(truncated(at, HEADER_LEN, rest.len()));
    };
    let size = usize::try_from(size).unwrap_or(usize::MAX);
    if size > rest.len() {
        return Err(truncated(at, size, rest.len()));
    }
    if size < HEADER_LEN {
        return Err(bad(Kind::malformed(format!(
            "block size {size} is smaller than its 16-byte header"
        )))
        .at(at));
    }
    Ok((tag, &rest[HEADER_LEN..size], at + size))
}

fn signal_header_body(data: &[u8]) -> Option<&[u8]> {
    if !data.starts_with(SIGNAL_TAG) {
        return None;
    }
    let size = usize::try_from(read_u64_le(data, 8)?).ok()?;
    data.get(HEADER_LEN..size.min(data.len()))
}

fn signal_name(data: &[u8]) -> Option<String> {
    let body = signal_header_body(data)?;
    let name_len = *body.get(14)? as usize;
    let raw = body.get(15..15usize.checked_add(name_len)?)?;
    let name = crate::binary::latin_1(raw);
    let trimmed = name.trim();
    (!trimmed.is_empty()).then(|| trimmed.to_owned())
}

fn signal_acquired_at(data: &[u8]) -> Option<String> {
    let ticks = read_u64_le(signal_header_body(data)?, 5)?;
    let unix_secs = (ticks / 10_000_000) as i64 - FILETIME_UNIX_EPOCH_SECS;
    (1..=MAX_UNIX_SECS)
        .contains(&unix_secs)
        .then(|| format_filetime_utc(ticks))
}

fn decode_pts_ldiff(body: &[u8], at: usize) -> Result<(f64, f64, Vec<f64>)> {
    let Some(x0) = read_f64_le(body, 0) else {
        return Err(truncated(at, 8, body.len()));
    };
    if !x0.is_finite() {
        return Err(bad(Kind::malformed(format!("PtsLDiff start value {x0}"))).at(at));
    }
    let values = decode_varints(&body[8..])?;
    let Some((&[x_num, x_den, y_num, y_den], raw)) = values.split_first_chunk::<4>() else {
        return Err(bad(Kind::malformed("PtsLDiff block missing scale factors")).at(at));
    };
    let (dx, y_scale) = (
        (x_num as f64) / (x_den as f64),
        (y_num as f64) / (y_den as f64),
    );
    if raw.is_empty()
        || x_den == 0
        || y_den == 0
        || !dx.is_finite()
        || dx == 0.0
        || !y_scale.is_finite()
        || y_scale == 0.0
        || !(x0 + ((raw.len() - 1) as f64) * dx).is_finite()
    {
        return Err(bad(Kind::malformed("invalid PtsLDiff scale or range")).at(at));
    }
    let mut acc = 0i64;
    let ys: Vec<f64> = raw
        .iter()
        .map(|&delta| {
            acc = acc.wrapping_add(delta);
            (acc as f64) * y_scale
        })
        .collect();
    if ys.iter().any(|y| !y.is_finite()) {
        return Err(bad(Kind::malformed("PtsLDiff non-finite intensity")).at(at));
    }
    Ok((x0, dx, ys))
}

fn decode_pts_ll2df(
    body: &[u8],
    at: usize,
    minutes: &mut Vec<f64>,
    values: &mut Vec<f64>,
) -> Result<()> {
    let (Some(per_minute), Some(per_unit)) = (read_f64_le(body, 0), read_f64_le(body, 8)) else {
        return Err(truncated(at, 16, body.len()));
    };
    if per_minute == 0.0 || !per_minute.is_finite() || per_unit == 0.0 || !per_unit.is_finite() {
        return Err(bad(Kind::malformed(format!(
            "PtsLL2Df scale factors {per_minute} and {per_unit}"
        ))));
    }

    let pairs = decode_varints(&body[16..])?;
    if pairs.is_empty() || !pairs.len().is_multiple_of(2) {
        return Err(bad(Kind::malformed(format!(
            "PtsLL2Df block has {} values, not time and value pairs",
            pairs.len()
        ))));
    }

    let (pair_chunks, _) = pairs.as_chunks::<2>();
    if let Some((&[t0, v0], rest)) = pair_chunks.split_first() {
        let (mut t_acc, mut v_acc, mut t_step, mut v_step) = (t0, v0, 0i64, 0i64);
        minutes.push((t_acc as f64) / per_minute);
        values.push((v_acc as f64) / per_unit);
        for &[dt, dv] in rest {
            t_step = t_step.wrapping_add(dt);
            t_acc = t_acc.wrapping_add(t_step);
            v_step = v_step.wrapping_add(dv);
            v_acc = v_acc.wrapping_add(v_step);
            minutes.push((t_acc as f64) / per_minute);
            values.push((v_acc as f64) / per_unit);
        }
    }
    Ok(())
}

pub(crate) fn decode_signal(data: &[u8]) -> Result<(Vec<f64>, Vec<f64>)> {
    if !data.starts_with(SIGNAL_TAG) {
        return Err(bad(Kind::malformed("bad SignHdr magic")));
    }

    let mut minutes = Vec::new();
    let mut values = Vec::new();
    let mut at = 0usize;
    while at < data.len() {
        let (tag, body, end) = block(data, at)?;
        match tag {
            SIGNAL_TAG => {}
            POINTS_LDIFF_TAG => {
                let (x0, dx, ys) = decode_pts_ldiff(body, at + HEADER_LEN)?;
                minutes.extend((0..ys.len()).map(|i| x0 + (i as f64) * dx));
                values.extend(ys);
            }
            POINTS_LL2DF_TAG => decode_pts_ll2df(body, at + HEADER_LEN, &mut minutes, &mut values)?,
            tag => {
                return Err(bad(Kind::unsupported(format!(
                    "block type {}",
                    String::from_utf8_lossy(tag)
                )))
                .at(at));
            }
        }
        at = end;
    }

    if minutes.is_empty() {
        return Err(bad(Kind::malformed("signal contains no points")));
    }

    Ok((minutes, values))
}

fn sfd_traces(data: &[u8]) -> Result<Vec<Trace>> {
    if !data.starts_with(SFD_MAGIC) {
        return Err(bad(Kind::malformed("bad SFD magic")));
    }
    let mut grid = None;
    let mut scans = Vec::new();
    let mut at = 0usize;
    while at < data.len() {
        if !data[at..].starts_with(SPC_TAG) {
            return Err(bad(Kind::malformed("expected Spc record marker in .sfd")).at(at));
        }
        let start = at + SPC_TAG.len();
        let (hdr_tag, hdr_body, hdr_end) = block(data, start)?;
        if hdr_tag != RAW_SP_HDR_TAG {
            return Err(bad(Kind::malformed(format!(
                "expected RawSpHdr block, found {}",
                String::from_utf8_lossy(hdr_tag)
            )))
            .at(start));
        }
        let Some(rt) = read_f64_le(hdr_body, 3).filter(|v| v.is_finite()) else {
            return Err(bad(Kind::malformed("invalid retention time in RawSpHdr")).at(start));
        };
        let (pts_tag, pts_body, pts_end) = block(data, hdr_end)?;
        if pts_tag != POINTS_LDIFF_TAG {
            return Err(bad(Kind::unsupported(format!(
                "spectral block type {}",
                String::from_utf8_lossy(pts_tag)
            )))
            .at(hdr_end));
        }
        let (x0, dx, ys) = decode_pts_ldiff(pts_body, hdr_end + HEADER_LEN)?;
        let this_grid = (x0.to_bits(), dx.to_bits(), ys.len());
        match grid {
            None => grid = Some((this_grid, x0, dx)),
            Some((first, _, _)) if first == this_grid => {}
            Some(_) => {
                return Err(bad(Kind::malformed(
                    "spectral field wavelength grid changed mid-run",
                ))
                .at(start));
            }
        }
        scans.push((rt, ys));
        at = pts_end;
    }
    let Some(((_, _, n_wl), x0, dx)) = grid else {
        return Err(bad(Kind::malformed("spectral field contains no scans")));
    };
    let wavelengths: Vec<f64> = (0..n_wl).map(|i| x0 + (i as f64) * dx).collect();

    let mut picked: Vec<usize> = STANDARD_WAVELENGTHS_NM
        .into_iter()
        .filter_map(|target| {
            wavelengths
                .iter()
                .enumerate()
                .map(|(wi, &wl)| (wi, (wl - target).abs()))
                .min_by(|a, b| a.1.total_cmp(&b.1))
                .filter(|&(_, dist)| dist <= 1.0)
                .map(|(wi, _)| wi)
        })
        .collect();
    if picked.is_empty() {
        let peak_wi = scans
            .iter()
            .flat_map(|(_, row)| row.iter().enumerate())
            .rev()
            .max_by(|a, b| a.1.total_cmp(b.1))
            .map_or(0, |(wi, _)| wi);
        picked.push(peak_wi);
    }

    let dad = |label, points, wavelength_nm| Trace {
        label,
        x_unit: "min".to_owned(),
        y_unit: "mAU".to_owned(),
        points,
        wavelength_nm,
    };
    let max_plot = scans
        .iter()
        .map(|(rt, row)| (*rt, row.iter().copied().fold(f64::NEG_INFINITY, f64::max)))
        .collect();
    let mut traces = vec![dad("DAD Max Plot".to_owned(), max_plot, None)];
    for wi in picked {
        let wl = wavelengths[wi];
        let label = if (wl - wl.round()).abs() < 1e-6 {
            format!("DAD {} nm", wl.round() as i64)
        } else {
            format!("DAD {wl:.1} nm")
        };
        let points = scans.iter().map(|(rt, row)| (*rt, row[wi])).collect();
        traces.push(dad(label, points, Some(wl)));
    }
    Ok(traces)
}

pub(crate) fn read(base_lower: &str, data: &[u8]) -> Result<InstrumentReading> {
    if data.starts_with(SIGNAL_TAG) {
        read_signal(data)
    } else if data.starts_with(SFD_MAGIC) || base_lower.ends_with(".sfd") {
        read_sfd(data)
    } else if base_lower.ends_with(".sfd.idx") {
        Err(bad(Kind::missing("paired .sfd file")))
    } else {
        read_header(data, &[])
    }
}

pub(crate) fn read_signal(data: &[u8]) -> Result<InstrumentReading> {
    Ok(reading(vec![signal_trace(data)?], signal_acquired_at(data)))
}

pub(crate) fn read_sfd(data: &[u8]) -> Result<InstrumentReading> {
    Ok(reading(sfd_traces(data)?, None))
}

pub(crate) fn read_bundle(files: &[(&str, &[u8])]) -> Result<InstrumentReading> {
    if let Some((_, header)) = files
        .iter()
        .find(|(path, _)| file_name(path).eq_ignore_ascii_case("header.xml"))
    {
        return read_header(header, files);
    }

    let mut traces = Vec::new();
    let mut acquired_at = None;
    let mut last_err = None;
    for &(path, bytes) in files {
        let parsed = if bytes.starts_with(SIGNAL_TAG) {
            signal_trace(bytes).map(|trace| {
                acquired_at = [acquired_at.take(), signal_acquired_at(bytes)]
                    .into_iter()
                    .flatten()
                    .min();
                vec![trace]
            })
        } else if bytes.starts_with(SFD_MAGIC) || path.to_ascii_lowercase().ends_with(".sfd") {
            sfd_traces(bytes)
        } else {
            continue;
        };
        match parsed {
            Ok(found) => traces.extend(found),
            Err(err) => last_err = Some(err),
        }
    }

    if traces.is_empty() {
        return Err(last_err.unwrap_or_else(|| {
            let what = if files
                .iter()
                .any(|(p, _)| p.to_ascii_lowercase().ends_with(".sfd.idx"))
            {
                "paired .sfd file"
            } else {
                "SignHdr signal or .sfd spectral field file"
            };
            bad(Kind::missing(what))
        }));
    }
    Ok(reading(traces, acquired_at))
}

pub(crate) fn read_signal_head(head: &[u8]) -> Result<InstrumentReading> {
    Ok(reading(vec![channel(head)], signal_acquired_at(head)))
}

fn channel(data: &[u8]) -> Trace {
    let label = signal_name(data).unwrap_or_else(|| "Signal".to_owned());
    Trace {
        y_unit: unit_for_channel(&label).to_owned(),
        label,
        x_unit: "min".to_owned(),
        ..Trace::default()
    }
}

fn signal_trace(data: &[u8]) -> Result<Trace> {
    let (minutes, values) = decode_signal(data)?;
    Ok(Trace {
        points: minutes.into_iter().zip(values).collect(),
        ..channel(data)
    })
}

fn reading(traces: Vec<Trace>, acquired_at: Option<String>) -> InstrumentReading {
    InstrumentReading {
        technique: Technique::Hplc,
        vendor_format: VendorFormat::ChromeleonRaw,
        acquired_at,
        traces,
        ..InstrumentReading::default()
    }
}

const ELEMENT: &str = "ChromeleonElement";
const DATA: &str = "Dionex.Chromeleon.Data.";
const ACQUIRED: [&str; 3] = ["Signal", "SpectralField", "MSRawItem"];
const INSTRUMENTS: [(&str, &str); 2] = [
    ("u3000", "Thermo UltiMate 3000"),
    ("tsq96a2212003", "Thermo TSQ 9610"),
];
const LOGIN: &[u8] = b"<UserName value=\"";

pub(crate) fn read_header(content: &[u8], files: &[(&str, &[u8])]) -> Result<InstrumentReading> {
    let format = VendorFormat::ChromeleonRaw;
    let text = decode_xml(content)
        .ok_or_else(|| Error::invalid(format, crate::Kind::malformed("header.xml is not text")))?;
    let doc = parse_strict(&text, format)?;
    let elements: Vec<Node<'_, '_>> = named_descendants(doc.root_element(), ELEMENT).collect();
    let host = elements
        .iter()
        .find_map(|e| e.attribute("Url").filter(|u| !u.is_empty()))
        .map_or("", |url| url_parts(url).0)
        .to_lowercase();
    let mut logins = BTreeSet::new();
    let runs: Vec<InstrumentReading> = elements
        .iter()
        .filter(|s| kind(**s) == "Sequence")
        .map(|&s| {
            let file = attribute(s, "Filename");
            if let Some((_, cmd)) = files.iter().find(|(path, _)| *path == file) {
                logins.extend(self::logins(cmd));
            }
            InstrumentReading {
                vendor_format: format,
                id: Some(attribute(s, "Name").to_owned()),
                data_file: Some(url_parts(attribute(s, "Url")).1.to_owned()),
                files: children(s)
                    .filter(|m| kind(*m) == "InstrumentMethod")
                    .map(|m| attribute(m, "Name").to_owned())
                    .collect(),
                runs: children(s)
                    .filter(|e| kind(*e) == "Injection")
                    .map(injection)
                    .collect(),
                ..InstrumentReading::default()
            }
        })
        .collect();
    Ok(InstrumentReading {
        technique: technique(runs.iter().flat_map(|s| &s.runs)),
        vendor_format: format,
        instrument: INSTRUMENTS
            .iter()
            .find(|(h, _)| *h == host)
            .map(|(_, name)| (*name).to_owned()),
        logins: logins.into_iter().collect(),
        runs,
        ..InstrumentReading::default()
    })
}

fn logins(cmd: &[u8]) -> BTreeSet<String> {
    let mut found = BTreeSet::new();
    let mut rest = cmd;
    while let Some(at) = memchr::memmem::find(rest, LOGIN) {
        let value = &rest[at + LOGIN.len()..];
        let Some(end) = value.iter().position(|&b| b == b'"') else {
            break;
        };
        found.insert(String::from_utf8_lossy(&value[..end]).into_owned());
        rest = &value[end + 1..];
    }
    found
}

#[must_use]
pub(crate) fn made_at(vault_id: &str) -> Option<String> {
    let id = vault_id.strip_suffix('\n').unwrap_or(vault_id);
    let mut parts = id.split('\\');
    let (year, month, day, file) = (parts.next()?, parts.next()?, parts.next()?, parts.next()?);
    let day = day.split_once('_').map_or(Some(day), |(d, n)| {
        is_ascii_digits(n.as_bytes()).then_some(d)
    })?;
    let (stem, extension) = file.split_once('.')?;
    let well_formed = parts.next().is_none()
        && [(year, 4), (month, 2), (day, 2), (stem, 9)]
            .iter()
            .all(|&(part, n)| part.len() == n && is_ascii_digits(part.as_bytes()))
        && !extension.is_empty()
        && extension.chars().all(|c| c.is_alphanumeric() || c == '_');
    if !well_formed {
        return None;
    }
    let number = |s: &str| s.parse::<u32>().ok();
    let (y, m, d) = (number(year)?, number(month)?, number(day)?);
    let (hour, minute, second) = (
        number(&stem[..2])?,
        number(&stem[2..4])?,
        number(&stem[4..6])?,
    );
    (y >= 1
        && civil_from_days(days_from_civil(i64::from(y), i64::from(m), i64::from(d)))
            == (i64::from(y), m, d)
        && hour < 24
        && minute < 60
        && second < 60)
        .then(|| format!("{year}-{month}-{day} {hour:02}:{minute:02}:{second:02}"))
}

fn injection(e: Node<'_, '_>) -> InstrumentReading {
    let acquired: Vec<Node<'_, '_>> = children(e)
        .filter(|c| ACQUIRED.contains(&kind(*c)))
        .collect();
    let path = url_parts(attribute(e, "Url")).1.to_owned();
    let mut id = String::with_capacity(16);
    for byte in &Sha256::digest(path.as_bytes())[..8] {
        let _ = write!(id, "{byte:02x}");
    }
    let present = |text: &str| (!text.is_empty()).then(|| text.to_owned());
    InstrumentReading {
        vendor_format: VendorFormat::ChromeleonRaw,
        acquired_at: acquired
            .iter()
            .filter_map(|c| c.attribute("RawDataFileId").and_then(made_at))
            .min(),
        sample_name: present(py_strip(attribute(e, "Name"))),
        traces: acquired
            .iter()
            .map(|c| Trace {
                label: attribute(*c, "Name").to_owned(),
                ..Trace::default()
            })
            .collect(),
        id: Some(id),
        data_file: Some(path),
        sample_type: present(attribute(e, "InjectionType")),
        files: children(e)
            .filter_map(|c| c.attribute("RawDataFilename").filter(|f| !f.is_empty()))
            .map(str::to_owned)
            .collect(),
        ..InstrumentReading::default()
    }
}

fn technique<'a>(injections: impl Iterator<Item = &'a InstrumentReading>) -> Technique {
    let mut found = Vec::new();
    for channel in injections.flat_map(|i| &i.traces).map(|t| &t.label) {
        let upper = channel.to_ascii_uppercase();
        let lone = upper.strip_suffix('\n').unwrap_or(&upper);
        let starts = |prefixes: &[&str]| prefixes.iter().any(|p| upper.starts_with(p));
        if starts(&["TIC", "MS_", "XIC"]) || lone == "TSQ" {
            found.push(Technique::GcMs);
        }
        if starts(&["UV_VIS", "PDA", "DAD"]) || lone == "3DFIELD" {
            found.push(Technique::Hplc);
        }
        if starts(&["FID", "TCD", "ECD", "NPD"]) {
            found.push(Technique::Gc);
        }
    }
    match found.split_first() {
        Some((&one, rest)) if rest.iter().all(|&t| t == one) => one,
        _ => Technique::Unknown,
    }
}

fn children<'a, 'input>(node: Node<'a, 'input>) -> impl Iterator<Item = Node<'a, 'input>> {
    node.children().filter(Node::is_element)
}

fn attribute<'a>(node: Node<'a, '_>, name: &str) -> &'a str {
    node.attribute(name).unwrap_or("")
}

fn kind<'a>(node: Node<'a, '_>) -> &'a str {
    let item = attribute(node, "ItemType");
    item.strip_prefix(DATA).unwrap_or(item)
}

fn url_parts(url: &str) -> (&str, &str) {
    let rest = url.strip_prefix("chrom://").unwrap_or(url);
    rest.split_once('/').unwrap_or((rest, ""))
}

fn unit_for_channel(label: &str) -> &'static str {
    let upper = label.to_ascii_uppercase();
    if upper.starts_with("UV") || upper.starts_with("DAD") || upper.starts_with("VWD") {
        "mAU"
    } else if upper.contains("TEMP") {
        "C"
    } else if upper.contains("PRESSURE") {
        "bar"
    } else {
        "intensity"
    }
}

fn decode_varints(body: &[u8]) -> Result<Vec<i64>> {
    let overflow = || bad(Kind::malformed("varint overflow in block"));
    let mut out = Vec::new();
    let mut i = 0usize;

    while i < body.len() {
        let mut byte = body[i];
        let negative = (byte & 0x40) != 0;
        let mut value = u64::from(byte & 0x3F);
        let mut shift = 6u32;
        i += 1;

        while (byte & 0x80) != 0 {
            byte = *body
                .get(i)
                .ok_or_else(|| bad(Kind::malformed("varint runs past the end of its block")))?;
            if shift > 62 || (shift == 62 && (byte & 0x7F) > 1) {
                return Err(overflow());
            }
            value |= u64::from(byte & 0x7F) << shift;
            shift += 7;
            i += 1;
        }

        if negative && value == 0 {
            return Ok(out);
        }

        let signed = i64::try_from(value).map_err(|_| overflow())?;
        out.push(if negative { -signed } else { signed });
    }

    Err(bad(Kind::missing("terminating negative zero")))
}

fn bad(kind: Kind) -> Error {
    Error::invalid(VendorFormat::ChromeleonRaw, kind)
}

fn truncated(at: usize, need: usize, have: usize) -> Error {
    bad(Kind::Truncated { need, have }).at(at)
}
