//! TOON (Token-Oriented Object Notation) and Graphlink v2 compression codecs.
//!
//! - **TOON**: Lossless, indentation-based JSON representation that folds uniform
//!   arrays of flat objects into compact `key[N]{col1,col2}:` tabular rows,
//!   cutting redundant quotes/braces/keys for LLM context and A2A messages.
//! - **Graphlink v2**: Semantic-delta vector & context-segment codec combining
//!   residual delta encoding (`current - baseline`), epsilon / top-k pruning,
//!   selectable quantization (`f32`, symmetric `i8`, and 1-bit sign-scaled `bit1`),
//!   varint/packed indexing, `lz4_flex` framing, and `BLAKE3` integrity tags.

#![forbid(unsafe_code)]

use base64::engine::general_purpose::STANDARD as B64;
use base64::Engine;
use octopai_crypto::{blake3_bytes, blake3_hex};
use serde::{Deserialize, Serialize};
use serde_json::{Map, Number, Value};
use std::collections::BTreeSet;
use std::time::Instant;
use thiserror::Error;

pub const GRAPHLINK_MAGIC: &[u8; 4] = b"GLK2";
pub const MAX_VECTOR_DIMS: usize = 65_536;
pub const EMBED_DIMS: usize = 256;
pub const MAX_TOON_DEPTH: usize = 128;

#[derive(Debug, Error, PartialEq, Eq)]
pub enum CodecError {
    #[error("TOON parse error at line {line}: {message}")]
    ToonParse { line: usize, message: String },
    #[error("vector dimension mismatch: baseline={0}, current={1}")]
    DimensionMismatch(usize, usize),
    #[error("invalid vector: {0}")]
    InvalidVector(String),
    #[error("invalid Graphlink packet: {0}")]
    InvalidPacket(String),
    #[error("Graphlink integrity check failed")]
    ChecksumMismatch,
}

/// Reason a JSON value cannot be written as TOON.
#[derive(Debug, Error, Clone, Copy, PartialEq, Eq)]
#[non_exhaustive]
pub enum ToonEncodeError {
    /// The value nests arrays or non-empty objects more than `MAX_TOON_DEPTH` levels below
    /// the root, which `decode_toon` would refuse to read back.
    #[error("value is nested more than {MAX_TOON_DEPTH} levels below the root")]
    TooDeep,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ToonEncodeReport {
    pub toon: String,
    pub json_bytes: usize,
    pub toon_bytes: usize,
    pub bytes_saved_pct: f64,
    pub json_est_tokens: usize,
    pub toon_est_tokens: usize,
    pub tokens_saved_pct: f64,
    pub roundtrip_lossless: bool,
    pub elapsed_us: u64,
}

/// Fast deterministic BPE-like token count estimator (splits words, numbers, and punctuation).
pub fn estimate_tokens(text: &str) -> usize {
    if text.is_empty() {
        return 0;
    }
    let mut tokens = 0usize;
    let mut run = 0usize;
    for ch in text.chars() {
        if ch.is_alphanumeric() || ch == '_' {
            run += 1;
        } else {
            if run > 0 {
                tokens += run.div_ceil(4);
                run = 0;
            }
            if !ch.is_whitespace() {
                tokens += 1;
            }
        }
    }
    if run > 0 {
        tokens += run.div_ceil(4);
    }
    tokens.max(1)
}

/// Encode any JSON value to TOON and return size/token/roundtrip metrics.
///
/// A value that is nested too deeply to encode (see `try_encode_toon`) yields an empty `toon`
/// with `toon_bytes` and `toon_est_tokens` of 0, both savings at 0.0, and
/// `roundtrip_lossless` false.
pub fn encode_toon_report(value: &Value) -> ToonEncodeReport {
    let start = Instant::now();
    let json_str = serde_json::to_string_pretty(value).unwrap_or_else(|_| "null".into());
    let encoded = try_encode_toon(value);
    let elapsed_us = start.elapsed().as_micros() as u64;
    let json_bytes = json_str.len();
    let json_est_tokens = estimate_tokens(&json_str);
    let Ok(toon) = encoded else {
        // Nothing was encoded, so nothing was saved.
        return ToonEncodeReport {
            toon: String::new(),
            json_bytes,
            toon_bytes: 0,
            bytes_saved_pct: 0.0,
            json_est_tokens,
            toon_est_tokens: 0,
            tokens_saved_pct: 0.0,
            roundtrip_lossless: false,
            elapsed_us,
        };
    };
    let toon_bytes = toon.len();
    let toon_est_tokens = estimate_tokens(&toon);
    let bytes_saved_pct = pct_saved(json_bytes, toon_bytes);
    let tokens_saved_pct = pct_saved(json_est_tokens, toon_est_tokens);
    let roundtrip_lossless = decode_toon(&toon).map(|v| &v == value).unwrap_or(false);
    ToonEncodeReport {
        toon,
        json_bytes,
        toon_bytes,
        bytes_saved_pct,
        json_est_tokens,
        toon_est_tokens,
        tokens_saved_pct,
        roundtrip_lossless,
        elapsed_us,
    }
}

fn pct_saved(before: usize, after: usize) -> f64 {
    if before == 0 {
        return 0.0;
    }
    let raw = ((before as f64 - after as f64) / before as f64) * 100.0;
    (raw * 100.0).round() / 100.0
}

/// Encode a `serde_json::Value` into canonical TOON text.
///
/// A value nested deeper than `decode_toon` accepts (`MAX_TOON_DEPTH` levels below the root)
/// has no TOON form. For such a value this function returns an empty string, which
/// `decode_toon` rejects. Use `try_encode_toon` to get the error instead. Values parsed by
/// `serde_json` with its default recursion limit are always within the limit.
pub fn encode_toon(value: &Value) -> String {
    try_encode_toon(value).unwrap_or_default()
}

/// Encode a `serde_json::Value` into canonical TOON text, or return an error when the value is
/// nested deeper than `decode_toon` accepts. The depth rule is the same on both sides: the root
/// is level 0, every array and every non-empty object inside another container is one level
/// deeper, and levels above `MAX_TOON_DEPTH` are refused. Rows of a tabular array and empty
/// objects do not add a level.
pub fn try_encode_toon(value: &Value) -> Result<String, ToonEncodeError> {
    let mut out = String::new();
    write_root(value, &mut out)?;
    while out.ends_with('\n') {
        out.pop();
    }
    Ok(out)
}

fn is_primitive(v: &Value) -> bool {
    matches!(
        v,
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_)
    )
}

fn is_safe_key(k: &str) -> bool {
    !k.is_empty()
        && k.chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-' || c == '.')
        && !k.starts_with('-')
}

fn format_key(k: &str) -> String {
    if is_safe_key(k) {
        k.to_string()
    } else {
        serde_json::to_string(k).unwrap_or_else(|_| "\"\"".into())
    }
}

fn needs_quote(s: &str, in_csv: bool) -> bool {
    if s.is_empty()
        || s != s.trim()
        || matches!(s, "true" | "false" | "null")
        || s.parse::<f64>().is_ok()
        || s.starts_with("- ")
        || s == "-"
        || s.starts_with('[')
        || s.starts_with('{')
    {
        return true;
    }
    s.chars().any(|c| {
        c == '"'
            || c == '\\'
            || c == '\n'
            || c == '\r'
            || c == '\t'
            || c == ':'
            || (in_csv && c == ',')
            || c.is_control()
    })
}

fn format_primitive(v: &Value, in_csv: bool) -> String {
    match v {
        Value::Null => "null".into(),
        Value::Bool(b) => b.to_string(),
        Value::Number(n) => n.to_string(),
        Value::String(s) => {
            if needs_quote(s, in_csv) {
                serde_json::to_string(s).unwrap_or_else(|_| "\"\"".into())
            } else {
                s.clone()
            }
        }
        _ => serde_json::to_string(v).unwrap_or_else(|_| "null".into()),
    }
}

fn tabular_columns(arr: &[Value]) -> Option<Vec<String>> {
    if arr.is_empty() {
        return None;
    }
    let first = arr[0].as_object()?;
    if first.is_empty() {
        return None;
    }
    let cols: Vec<String> = first.keys().cloned().collect();
    if !cols.iter().all(|c| is_safe_key(c)) {
        return None;
    }
    for item in arr {
        let obj = item.as_object()?;
        if obj.len() != cols.len() {
            return None;
        }
        for c in &cols {
            let val = obj.get(c)?;
            if !is_primitive(val) {
                return None;
            }
        }
    }
    Some(cols)
}

fn write_indent(out: &mut String, depth: usize) {
    for _ in 0..depth {
        out.push_str("  ");
    }
}

fn write_root(value: &Value, out: &mut String) -> Result<(), ToonEncodeError> {
    match value {
        Value::Object(map) => {
            if map.is_empty() {
                out.push_str("{}");
            } else {
                write_object(map, 0, 0, out)?;
            }
        }
        Value::Array(arr) => write_array_header_and_body(None, arr, 0, 0, out)?,
        _ => out.push_str(&format_primitive(value, false)),
    }
    Ok(())
}

/// `depth` is the indentation level of the lines written; `nesting` is the container level
/// that `decode_toon` will count when it reads them back.
fn write_object(
    map: &Map<String, Value>,
    depth: usize,
    nesting: usize,
    out: &mut String,
) -> Result<(), ToonEncodeError> {
    if nesting > MAX_TOON_DEPTH {
        return Err(ToonEncodeError::TooDeep);
    }
    for (k, v) in map {
        let fk = format_key(k);
        match v {
            Value::Object(inner) => {
                write_indent(out, depth);
                if inner.is_empty() {
                    out.push_str(&fk);
                    out.push_str(": {}\n");
                } else {
                    out.push_str(&fk);
                    out.push_str(":\n");
                    write_object(inner, depth + 1, nesting + 1, out)?;
                }
            }
            Value::Array(arr) => {
                write_array_header_and_body(Some(&fk), arr, depth, nesting + 1, out)?;
            }
            _ => {
                write_indent(out, depth);
                out.push_str(&fk);
                out.push_str(": ");
                out.push_str(&format_primitive(v, false));
                out.push('\n');
            }
        }
    }
    Ok(())
}

fn write_array_header_and_body(
    key: Option<&str>,
    arr: &[Value],
    depth: usize,
    nesting: usize,
    out: &mut String,
) -> Result<(), ToonEncodeError> {
    if nesting > MAX_TOON_DEPTH {
        return Err(ToonEncodeError::TooDeep);
    }
    write_indent(out, depth);
    if let Some(k) = key {
        out.push_str(k);
    }
    if arr.is_empty() {
        out.push_str("[0]:\n");
        return Ok(());
    }
    if arr.iter().all(is_primitive) {
        out.push_str(&format!("[{}]: ", arr.len()));
        let joined: Vec<String> = arr.iter().map(|v| format_primitive(v, true)).collect();
        out.push_str(&joined.join(","));
        out.push('\n');
        return Ok(());
    }
    if let Some(cols) = tabular_columns(arr) {
        out.push_str(&format!("[{}]{{{}}}:\n", arr.len(), cols.join(",")));
        for item in arr {
            let obj = item.as_object().expect("verified object");
            write_indent(out, depth + 1);
            let row: Vec<String> = cols
                .iter()
                .map(|c| format_primitive(&obj[c], true))
                .collect();
            out.push_str(&row.join(","));
            out.push('\n');
        }
        return Ok(());
    }
    // Mixed / nested array: YAML-style dash items
    out.push_str(&format!("[{}]:\n", arr.len()));
    for item in arr {
        match item {
            Value::Object(obj) if !obj.is_empty() => {
                write_indent(out, depth + 1);
                out.push_str("-\n");
                write_object(obj, depth + 2, nesting + 1, out)?;
            }
            Value::Object(_) => {
                write_indent(out, depth + 1);
                out.push_str("- {}\n");
            }
            Value::Array(inner) => {
                write_indent(out, depth + 1);
                out.push_str("-\n");
                write_array_header_and_body(None, inner, depth + 2, nesting + 1, out)?;
            }
            _ => {
                write_indent(out, depth + 1);
                out.push_str("- ");
                out.push_str(&format_primitive(item, false));
                out.push('\n');
            }
        }
    }
    Ok(())
}

struct Line<'a> {
    num: usize,
    indent: usize,
    text: &'a str,
}

/// Decode TOON text back into a `serde_json::Value`.
pub fn decode_toon(input: &str) -> Result<Value, CodecError> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err(CodecError::ToonParse {
            line: 1,
            message: "empty input".into(),
        });
    }
    if trimmed == "{}" {
        return Ok(Value::Object(Map::new()));
    }
    let mut lines = Vec::new();
    for (idx, raw) in input.lines().enumerate() {
        if raw.trim().is_empty() {
            continue;
        }
        if raw
            .bytes()
            .take_while(|&b| b == b' ' || b == b'\t')
            .any(|b| b == b'\t')
        {
            return Err(CodecError::ToonParse {
                line: idx + 1,
                message: "tabs are not allowed for indentation".into(),
            });
        }
        let spaces = raw.bytes().take_while(|&b| b == b' ').count();
        lines.push(Line {
            num: idx + 1,
            indent: spaces,
            text: raw[spaces..].trim_end(),
        });
    }
    if lines.is_empty() {
        return Err(CodecError::ToonParse {
            line: 1,
            message: "empty input".into(),
        });
    }
    let mut pos = 0;
    if lines[0].text.starts_with('[') {
        if let Some((None, len, cols, rest)) = parse_array_header(lines[0].text) {
            pos += 1;
            let val = parse_array_body(
                &lines,
                &mut pos,
                lines[0].indent,
                lines[0].num,
                len,
                cols,
                rest,
                0,
            )?;
            if pos != lines.len() {
                return Err(CodecError::ToonParse {
                    line: lines[pos].num,
                    message: "unexpected trailing content".into(),
                });
            }
            return Ok(val);
        }
    }
    if lines.len() == 1 && !has_unquoted_colon(lines[0].text) {
        return parse_primitive(lines[0].text, lines[0].num);
    }
    let obj = parse_object(&lines, &mut pos, lines[0].indent, 0)?;
    if pos != lines.len() {
        return Err(CodecError::ToonParse {
            line: lines[pos].num,
            message: "unexpected indentation".into(),
        });
    }
    Ok(Value::Object(obj))
}

fn has_unquoted_colon(s: &str) -> bool {
    find_unquoted_colon(s).is_some()
}

fn find_unquoted_colon(s: &str) -> Option<usize> {
    let mut in_q = false;
    let mut esc = false;
    for (i, ch) in s.char_indices() {
        if esc {
            esc = false;
            continue;
        }
        if ch == '\\' && in_q {
            esc = true;
            continue;
        }
        if ch == '"' {
            in_q = !in_q;
            continue;
        }
        if !in_q && ch == ':' {
            return Some(i);
        }
    }
    None
}

type ArrayHeader<'a> = (Option<String>, usize, Option<Vec<String>>, &'a str);

fn parse_array_header(line: &str) -> Option<ArrayHeader<'_>> {
    let colon = find_unquoted_colon(line)?;
    let head = &line[..colon];
    let rest = line[colon + 1..].trim_start();
    // Locate last '[' outside quotes
    let mut in_q = false;
    let mut esc = false;
    let mut bracket_start = None;
    for (i, ch) in head.char_indices() {
        if esc {
            esc = false;
            continue;
        }
        if ch == '\\' && in_q {
            esc = true;
            continue;
        }
        if ch == '"' {
            in_q = !in_q;
            continue;
        }
        if !in_q && ch == '[' {
            bracket_start = Some(i);
        }
    }
    let bs = bracket_start?;
    let key_part = &head[..bs];
    let key = if key_part.is_empty() {
        None
    } else if key_part.starts_with('"') {
        Some(serde_json::from_str::<String>(key_part).ok()?)
    } else {
        Some(key_part.to_string())
    };
    let after_b = &head[bs + 1..];
    let be = after_b.find(']')?;
    let len: usize = after_b[..be].parse().ok()?;
    let tail = &after_b[be + 1..];
    let cols = if tail.is_empty() {
        None
    } else if tail.starts_with('{') && tail.ends_with('}') {
        let inner = &tail[1..tail.len() - 1];
        if inner.is_empty() {
            return None;
        }
        Some(inner.split(',').map(|s| s.trim().to_string()).collect())
    } else {
        return None;
    };
    Some((key, len, cols, rest))
}

fn split_csv_row(row: &str, line_num: usize) -> Result<Vec<String>, CodecError> {
    let mut fields = Vec::new();
    let mut cur = String::new();
    let mut in_q = false;
    let mut esc = false;
    for ch in row.chars() {
        if esc {
            cur.push(ch);
            esc = false;
            continue;
        }
        if ch == '\\' && in_q {
            cur.push(ch);
            esc = true;
            continue;
        }
        if ch == '"' {
            in_q = !in_q;
            cur.push(ch);
            continue;
        }
        if ch == ',' && !in_q {
            fields.push(cur.trim().to_string());
            cur.clear();
        } else {
            cur.push(ch);
        }
    }
    if in_q {
        return Err(CodecError::ToonParse {
            line: line_num,
            message: "unterminated quoted string".into(),
        });
    }
    fields.push(cur.trim().to_string());
    Ok(fields)
}

fn parse_primitive(s: &str, line_num: usize) -> Result<Value, CodecError> {
    let t = s.trim();
    if t == "null" {
        return Ok(Value::Null);
    }
    if t == "true" {
        return Ok(Value::Bool(true));
    }
    if t == "false" {
        return Ok(Value::Bool(false));
    }
    if t.starts_with('"') {
        let decoded: String = serde_json::from_str(t).map_err(|e| CodecError::ToonParse {
            line: line_num,
            message: format!("invalid quoted string: {e}"),
        })?;
        return Ok(Value::String(decoded));
    }
    if let Ok(i) = t.parse::<i64>() {
        return Ok(Value::Number(Number::from(i)));
    }
    if let Ok(u) = t.parse::<u64>() {
        return Ok(Value::Number(Number::from(u)));
    }
    if let Ok(f) = t.parse::<f64>() {
        if let Some(n) = Number::from_f64(f) {
            return Ok(Value::Number(n));
        }
    }
    Ok(Value::String(t.to_string()))
}

fn parse_object(
    lines: &[Line<'_>],
    pos: &mut usize,
    indent: usize,
    depth: usize,
) -> Result<Map<String, Value>, CodecError> {
    if depth > MAX_TOON_DEPTH {
        let line_num = lines.get(*pos).map_or(1, |l| l.num);
        return Err(CodecError::ToonParse {
            line: line_num,
            message: format!("maximum nesting depth ({MAX_TOON_DEPTH}) exceeded"),
        });
    }
    let mut map = Map::new();
    while *pos < lines.len() {
        let line = &lines[*pos];
        if line.indent < indent {
            break;
        }
        if line.indent > indent {
            return Err(CodecError::ToonParse {
                line: line.num,
                message: "unexpected extra indentation".into(),
            });
        }
        if let Some((Some(key), len, cols, rest)) = parse_array_header(line.text) {
            let line_num = line.num;
            let line_indent = line.indent;
            *pos += 1;
            let arr = parse_array_body(
                lines,
                pos,
                line_indent,
                line_num,
                len,
                cols,
                rest,
                depth + 1,
            )?;
            map.insert(key, arr);
            continue;
        }
        let colon = find_unquoted_colon(line.text).ok_or_else(|| CodecError::ToonParse {
            line: line.num,
            message: "expected 'key: value'".into(),
        })?;
        let raw_key = line.text[..colon].trim();
        let key = if raw_key.starts_with('"') {
            serde_json::from_str::<String>(raw_key).map_err(|e| CodecError::ToonParse {
                line: line.num,
                message: format!("invalid quoted key: {e}"),
            })?
        } else {
            raw_key.to_string()
        };
        let rest = line.text[colon + 1..].trim_start();
        let line_num = line.num;
        *pos += 1;
        if rest == "{}" {
            map.insert(key, Value::Object(Map::new()));
        } else if !rest.is_empty() {
            map.insert(key, parse_primitive(rest, line_num)?);
        } else if *pos < lines.len() && lines[*pos].indent > indent {
            let child_indent = lines[*pos].indent;
            let inner = parse_object(lines, pos, child_indent, depth + 1)?;
            map.insert(key, Value::Object(inner));
        } else {
            map.insert(key, Value::Object(Map::new()));
        }
    }
    Ok(map)
}

#[allow(clippy::too_many_arguments)]
fn parse_array_body(
    lines: &[Line<'_>],
    pos: &mut usize,
    header_indent: usize,
    header_line: usize,
    expected_len: usize,
    cols: Option<Vec<String>>,
    inline_rest: &str,
    depth: usize,
) -> Result<Value, CodecError> {
    if depth > MAX_TOON_DEPTH {
        return Err(CodecError::ToonParse {
            line: header_line,
            message: format!("maximum nesting depth ({MAX_TOON_DEPTH}) exceeded"),
        });
    }
    if cols.is_some() && !inline_rest.is_empty() {
        return Err(CodecError::ToonParse {
            line: header_line,
            message: "tabular array header cannot include inline values".into(),
        });
    }
    if expected_len == 0 && inline_rest.is_empty() {
        return Ok(Value::Array(Vec::new()));
    }
    if !inline_rest.is_empty() {
        let fields = split_csv_row(inline_rest, header_line)?;
        if fields.len() != expected_len {
            return Err(CodecError::ToonParse {
                line: header_line,
                message: format!("expected {expected_len} inline items, got {}", fields.len()),
            });
        }
        let mut out = Vec::with_capacity(fields.len());
        for f in fields {
            out.push(parse_primitive(&f, header_line)?);
        }
        return Ok(Value::Array(out));
    }
    if let Some(cols) = cols {
        let remaining = lines.len().saturating_sub(*pos);
        if expected_len > remaining {
            return Err(CodecError::ToonParse {
                line: header_line,
                message: format!(
                    "expected {expected_len} tabular rows, but only {remaining} lines remain"
                ),
            });
        }
        let mut out = Vec::with_capacity(expected_len.min(1024));
        for _ in 0..expected_len {
            if *pos >= lines.len() || lines[*pos].indent <= header_indent {
                return Err(CodecError::ToonParse {
                    line: header_line,
                    message: format!("expected {expected_len} tabular rows, got {}", out.len()),
                });
            }
            let row_line = &lines[*pos];
            let fields = split_csv_row(row_line.text, row_line.num)?;
            if fields.len() != cols.len() {
                return Err(CodecError::ToonParse {
                    line: row_line.num,
                    message: format!("expected {} columns, got {}", cols.len(), fields.len()),
                });
            }
            let mut obj = Map::new();
            for (c, f) in cols.iter().zip(fields.iter()) {
                obj.insert(c.clone(), parse_primitive(f, row_line.num)?);
            }
            out.push(Value::Object(obj));
            *pos += 1;
        }
        return Ok(Value::Array(out));
    }
    // Dash list
    let remaining = lines.len().saturating_sub(*pos);
    if expected_len > remaining {
        return Err(CodecError::ToonParse {
            line: header_line,
            message: format!(
                "expected {expected_len} list items, but only {remaining} lines remain"
            ),
        });
    }
    let mut out = Vec::with_capacity(expected_len.min(1024));
    for _ in 0..expected_len {
        if *pos >= lines.len() || lines[*pos].indent <= header_indent {
            return Err(CodecError::ToonParse {
                line: header_line,
                message: format!("expected {expected_len} list items, got {}", out.len()),
            });
        }
        let item_line = &lines[*pos];
        let item_indent = item_line.indent;
        let item_num = item_line.num;
        if item_line.text == "-" {
            *pos += 1;
            if *pos >= lines.len() || lines[*pos].indent <= item_indent {
                out.push(Value::Null);
            } else if lines[*pos].text.starts_with('[') {
                if let Some((None, ilen, icols, irest)) = parse_array_header(lines[*pos].text) {
                    let hi = lines[*pos].indent;
                    let hn = lines[*pos].num;
                    *pos += 1;
                    out.push(parse_array_body(
                        lines,
                        pos,
                        hi,
                        hn,
                        ilen,
                        icols,
                        irest,
                        depth + 1,
                    )?);
                } else {
                    let ci = lines[*pos].indent;
                    out.push(Value::Object(parse_object(lines, pos, ci, depth + 1)?));
                }
            } else {
                let ci = lines[*pos].indent;
                out.push(Value::Object(parse_object(lines, pos, ci, depth + 1)?));
            }
        } else if let Some(rest) = item_line.text.strip_prefix("- ") {
            *pos += 1;
            if rest.trim() == "{}" {
                out.push(Value::Object(Map::new()));
            } else {
                out.push(parse_primitive(rest, item_num)?);
            }
        } else {
            return Err(CodecError::ToonParse {
                line: item_num,
                message: "expected '- ' list item".into(),
            });
        }
    }
    Ok(Value::Array(out))
}

// ---------------------------------------------------------------------------
// Graphlink v2 — Semantic-Delta Vector & Context Compression
// ---------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum QuantMode {
    F32,
    I8,
    Bit1,
}

impl QuantMode {
    fn tag(self) -> u8 {
        match self {
            Self::F32 => 0,
            Self::I8 => 1,
            Self::Bit1 => 2,
        }
    }

    fn from_tag(tag: u8) -> Result<Self, CodecError> {
        match tag {
            0 => Ok(Self::F32),
            1 => Ok(Self::I8),
            2 => Ok(Self::Bit1),
            _ => Err(CodecError::InvalidPacket(format!("unknown mode tag {tag}"))),
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::F32 => "f32",
            Self::I8 => "i8",
            Self::Bit1 => "bit1",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct GraphlinkReport {
    pub packet_b64: String,
    pub raw_bytes: usize,
    pub compressed_bytes: usize,
    pub saved_pct: f64,
    pub compression_ratio: f64,
    pub dimensions: usize,
    pub kept_dims: usize,
    pub pruned_dims: usize,
    pub sparsity_pct: f64,
    pub cosine_similarity: f64,
    pub rmse: f64,
    pub max_abs_error: f64,
    pub blake3: String,
    pub mode: String,
    pub encode_us: u64,
    pub decode_us: u64,
}

/// Binary wire layout (before base64):
/// `[0..4]` magic `GLK2`
/// `[4]`    mode (0=f32, 1=i8, 2=bit1)
/// `[5]`    flags (bit 0 = payload is LZ4-compressed)
/// `[6..10]` dims (`u32` LE)
/// `[10..14]` kept_count (`u32` LE)
/// `[14..18]` scale (`f32` LE; used by `i8` and `bit1`)
/// `[18..26]` first 8 bytes of BLAKE3(header[0..18] || payload)
/// `[26..]`  payload (gap-encoded LEB128 indices followed by quantized deltas)
pub fn graphlink_compress(
    baseline: &[f32],
    current: &[f32],
    epsilon: f32,
    mode: QuantMode,
    max_keep_ratio: Option<f32>,
) -> Result<(Vec<u8>, GraphlinkReport), CodecError> {
    if baseline.len() != current.len() {
        return Err(CodecError::DimensionMismatch(baseline.len(), current.len()));
    }
    if baseline.is_empty() || baseline.len() > MAX_VECTOR_DIMS {
        return Err(CodecError::InvalidVector(format!(
            "dimension count must be 1..={MAX_VECTOR_DIMS}"
        )));
    }
    if baseline
        .iter()
        .chain(current.iter())
        .any(|v| !v.is_finite())
    {
        return Err(CodecError::InvalidVector(
            "vectors must contain only finite numbers".into(),
        ));
    }
    let eps = if epsilon.is_finite() && epsilon >= 0.0 {
        epsilon
    } else {
        return Err(CodecError::InvalidVector("epsilon must be >= 0".into()));
    };

    let t_enc = Instant::now();
    let dims = baseline.len();
    let mut deltas: Vec<(usize, f32)> = Vec::new();
    for (i, (&b, &c)) in baseline.iter().zip(current.iter()).enumerate() {
        let d_f64 = (c as f64) - (b as f64);
        let d = d_f64 as f32;
        if !d.is_finite() {
            return Err(CodecError::InvalidVector(
                "delta overflows finite f32 range".into(),
            ));
        }
        if d_f64.abs() > eps as f64 {
            deltas.push((i, d));
        }
    }
    if let Some(ratio) = max_keep_ratio {
        if !ratio.is_finite() || !(0.0..=1.0).contains(&ratio) {
            return Err(CodecError::InvalidVector(
                "max_keep_ratio must be in 0.0..=1.0".into(),
            ));
        }
        let cap = ((dims as f32) * ratio).floor() as usize;
        if deltas.len() > cap {
            deltas.sort_by(|a, b| b.1.abs().total_cmp(&a.1.abs()));
            deltas.truncate(cap);
            deltas.sort_by_key(|a| a.0);
        }
    }

    let kept = deltas.len();
    let mut raw_payload = Vec::new();
    let mut prev_idx = 0usize;
    for &(idx, _) in &deltas {
        write_varint(&mut raw_payload, (idx - prev_idx) as u32);
        prev_idx = idx;
    }

    let scale = match mode {
        QuantMode::F32 => {
            for &(_, d) in &deltas {
                raw_payload.extend_from_slice(&d.to_le_bytes());
            }
            1.0f32
        }
        QuantMode::I8 => {
            let max_abs = deltas.iter().map(|&(_, d)| d.abs()).fold(0.0f32, f32::max);
            let s = if max_abs > 0.0 { max_abs / 127.0 } else { 0.0 };
            for &(_, d) in &deltas {
                let q = if s > 0.0 {
                    (d / s).round().clamp(-127.0, 127.0) as i8
                } else {
                    0i8
                };
                raw_payload.push(q as u8);
            }
            s
        }
        QuantMode::Bit1 => {
            // Mean absolute residual magnitude (optimal L2 1-bit sign scale), accumulated in f64.
            let s = if kept > 0 {
                let mean =
                    deltas.iter().map(|&(_, d)| (d as f64).abs()).sum::<f64>() / (kept as f64);
                let mean_f32 = mean as f32;
                if !mean_f32.is_finite() {
                    return Err(CodecError::InvalidVector(
                        "bit1 scale overflows finite f32 range".into(),
                    ));
                }
                mean_f32
            } else {
                0.0
            };
            let mut bits = vec![0u8; kept.div_ceil(8)];
            for (k, &(_, d)) in deltas.iter().enumerate() {
                if d >= 0.0 {
                    bits[k / 8] |= 1 << (k % 8);
                }
            }
            raw_payload.extend_from_slice(&bits);
            s
        }
    };

    let lz4 = lz4_flex::compress_prepend_size(&raw_payload);
    let (flags, payload) = if lz4.len() < raw_payload.len() {
        (1u8, lz4)
    } else {
        (0u8, raw_payload)
    };

    let mut header = Vec::with_capacity(18);
    header.extend_from_slice(GRAPHLINK_MAGIC);
    header.push(mode.tag());
    header.push(flags);
    header.extend_from_slice(&(dims as u32).to_le_bytes());
    header.extend_from_slice(&(kept as u32).to_le_bytes());
    header.extend_from_slice(&scale.to_le_bytes());

    let mut hasher = blake3::Hasher::new();
    hasher.update(&header);
    hasher.update(&payload);
    let digest = *hasher.finalize().as_bytes();

    let mut packet = Vec::with_capacity(26 + payload.len());
    packet.extend_from_slice(&header);
    packet.extend_from_slice(&digest[..8]);
    packet.extend_from_slice(&payload);
    let encode_us = t_enc.elapsed().as_micros() as u64;

    let t_dec = Instant::now();
    let reconstructed = graphlink_decompress(baseline, &packet)?;
    let decode_us = t_dec.elapsed().as_micros() as u64;

    let raw_bytes = dims * 4;
    let compressed_bytes = packet.len();
    let saved_pct = pct_saved(raw_bytes, compressed_bytes);
    let compression_ratio = if compressed_bytes > 0 {
        ((raw_bytes as f64 / compressed_bytes as f64) * 100.0).round() / 100.0
    } else {
        1.0
    };
    let pruned_dims = dims - kept;
    let sparsity_pct = ((pruned_dims as f64 / dims as f64) * 10_000.0).round() / 100.0;
    let cos = cosine_similarity(current, &reconstructed);
    let mut sq_err = 0.0f64;
    let mut max_err = 0.0f64;
    for (&a, &b) in current.iter().zip(reconstructed.iter()) {
        let e = (a as f64 - b as f64).abs();
        sq_err += e * e;
        if e > max_err {
            max_err = e;
        }
    }
    let rmse = (sq_err / dims as f64).sqrt();

    let report = GraphlinkReport {
        packet_b64: B64.encode(&packet),
        raw_bytes,
        compressed_bytes,
        saved_pct,
        compression_ratio,
        dimensions: dims,
        kept_dims: kept,
        pruned_dims,
        sparsity_pct,
        cosine_similarity: (cos * 1_000_000.0).round() / 1_000_000.0,
        rmse: (rmse * 1_000_000.0).round() / 1_000_000.0,
        max_abs_error: (max_err * 1_000_000.0).round() / 1_000_000.0,
        blake3: blake3_hex(&packet),
        mode: mode.as_str().to_string(),
        encode_us,
        decode_us,
    };
    Ok((packet, report))
}

/// Reconstruct `current` from `baseline` and a `GLK2` packet, verifying the BLAKE3 tag.
pub fn graphlink_decompress(baseline: &[f32], packet: &[u8]) -> Result<Vec<f32>, CodecError> {
    if packet.len() < 26 {
        return Err(CodecError::InvalidPacket(
            "packet shorter than header".into(),
        ));
    }
    if &packet[..4] != GRAPHLINK_MAGIC {
        return Err(CodecError::InvalidPacket("bad magic header".into()));
    }
    let mode = QuantMode::from_tag(packet[4])?;
    let flags = packet[5];
    if flags & !1 != 0 {
        return Err(CodecError::InvalidPacket(format!(
            "unsupported flags: 0x{flags:02x}"
        )));
    }
    let dims = u32::from_le_bytes(packet[6..10].try_into().unwrap()) as usize;
    let kept = u32::from_le_bytes(packet[10..14].try_into().unwrap()) as usize;
    let scale = f32::from_le_bytes(packet[14..18].try_into().unwrap());
    if !scale.is_finite() {
        return Err(CodecError::InvalidPacket("non-finite scale".into()));
    }
    if dims != baseline.len() {
        return Err(CodecError::DimensionMismatch(baseline.len(), dims));
    }
    if baseline.iter().any(|v| !v.is_finite()) {
        return Err(CodecError::InvalidVector(
            "baseline must contain only finite numbers".into(),
        ));
    }
    if kept > dims {
        return Err(CodecError::InvalidPacket("kept_dims exceeds dims".into()));
    }
    let tag = &packet[18..26];
    let body = &packet[26..];
    let mut hasher = blake3::Hasher::new();
    hasher.update(&packet[..18]);
    hasher.update(body);
    let expected = *hasher.finalize().as_bytes();
    if !octopai_crypto::ct_eq(tag, &expected[..8]) {
        return Err(CodecError::ChecksumMismatch);
    }

    let delta_bytes = match mode {
        QuantMode::F32 => kept.saturating_mul(4),
        QuantMode::I8 => kept,
        QuantMode::Bit1 => kept.div_ceil(8),
    };
    let max_payload = kept
        .saturating_mul(5)
        .saturating_add(delta_bytes)
        .min(MAX_VECTOR_DIMS * 12);

    let raw = if flags & 1 == 1 {
        // Guard against decompression bombs
        if body.len() < 4 {
            return Err(CodecError::InvalidPacket("truncated LZ4 payload".into()));
        }
        let declared = u32::from_le_bytes(body[..4].try_into().unwrap()) as usize;
        if declared > max_payload {
            return Err(CodecError::InvalidPacket(
                "decompressed size exceeds limit".into(),
            ));
        }
        let decompressed = lz4_flex::decompress_size_prepended(body)
            .map_err(|e| CodecError::InvalidPacket(format!("lz4: {e}")))?;
        if decompressed.len() > max_payload {
            return Err(CodecError::InvalidPacket(
                "decompressed payload exceeds limit".into(),
            ));
        }
        decompressed
    } else {
        if body.len() > max_payload {
            return Err(CodecError::InvalidPacket(
                "uncompressed payload exceeds limit".into(),
            ));
        }
        body.to_vec()
    };

    let mut cursor = 0usize;
    let mut indices = Vec::with_capacity(kept);
    let mut prev = 0usize;
    for k in 0..kept {
        let gap = read_varint(&raw, &mut cursor)? as usize;
        if k > 0 && gap == 0 {
            return Err(CodecError::InvalidPacket(
                "non-monotonic duplicate index".into(),
            ));
        }
        let idx = prev
            .checked_add(gap)
            .ok_or_else(|| CodecError::InvalidPacket("index overflow".into()))?;
        if idx >= dims {
            return Err(CodecError::InvalidPacket("index out of range".into()));
        }
        indices.push(idx);
        prev = idx;
    }

    let mut out = baseline.to_vec();
    match mode {
        QuantMode::F32 => {
            if raw.len() - cursor < kept * 4 {
                return Err(CodecError::InvalidPacket("truncated f32 deltas".into()));
            }
            for &idx in &indices {
                let d = f32::from_le_bytes(raw[cursor..cursor + 4].try_into().unwrap());
                if !d.is_finite() {
                    return Err(CodecError::InvalidPacket("non-finite f32 delta".into()));
                }
                cursor += 4;
                out[idx] += d;
                if !out[idx].is_finite() {
                    return Err(CodecError::InvalidPacket(
                        "reconstructed f32 value is not finite".into(),
                    ));
                }
            }
        }
        QuantMode::I8 => {
            if raw.len() - cursor < kept {
                return Err(CodecError::InvalidPacket("truncated i8 deltas".into()));
            }
            for &idx in &indices {
                let q = raw[cursor] as i8;
                cursor += 1;
                out[idx] += (q as f32) * scale;
                if !out[idx].is_finite() {
                    return Err(CodecError::InvalidPacket(
                        "reconstructed i8 value is not finite".into(),
                    ));
                }
            }
        }
        QuantMode::Bit1 => {
            let need = kept.div_ceil(8);
            if raw.len() - cursor < need {
                return Err(CodecError::InvalidPacket("truncated bit1 deltas".into()));
            }
            for (k, &idx) in indices.iter().enumerate() {
                let bit = (raw[cursor + k / 8] >> (k % 8)) & 1;
                out[idx] += if bit == 1 { scale } else { -scale };
                if !out[idx].is_finite() {
                    return Err(CodecError::InvalidPacket(
                        "reconstructed bit1 value is not finite".into(),
                    ));
                }
            }
            cursor += need;
        }
    }
    if cursor != raw.len() {
        return Err(CodecError::InvalidPacket(
            "trailing bytes in graphlink payload".into(),
        ));
    }
    Ok(out)
}

fn write_varint(out: &mut Vec<u8>, mut v: u32) {
    while v >= 0x80 {
        out.push((v as u8) | 0x80);
        v >>= 7;
    }
    out.push(v as u8);
}

fn read_varint(buf: &[u8], cursor: &mut usize) -> Result<u32, CodecError> {
    let mut result = 0u32;
    let mut shift = 0u32;
    loop {
        if *cursor >= buf.len() || shift > 28 {
            return Err(CodecError::InvalidPacket("invalid varint".into()));
        }
        let b = buf[*cursor];
        *cursor += 1;
        if shift == 28 && b > 0x0f {
            return Err(CodecError::InvalidPacket("varint overflows u32".into()));
        }
        result |= ((b & 0x7f) as u32) << shift;
        if b & 0x80 == 0 {
            return Ok(result);
        }
        shift += 7;
    }
}

/// Cosine similarity, or `0.0` when the vectors cannot be compared: different lengths (for example
/// from two embedding models), non-finite values, or a zero vector.
pub fn cosine_similarity(a: &[f32], b: &[f32]) -> f64 {
    if a.len() != b.len() {
        return 0.0;
    }
    let mut dot = 0.0f64;
    let mut na = 0.0f64;
    let mut nb = 0.0f64;
    for (&x, &y) in a.iter().zip(b.iter()) {
        if !x.is_finite() || !y.is_finite() {
            return 0.0;
        }
        let xf = x as f64;
        let yf = y as f64;
        dot += xf * yf;
        na += xf * xf;
        nb += yf * yf;
    }
    if na == 0.0 || nb == 0.0 || !na.is_finite() || !nb.is_finite() || !dot.is_finite() {
        return 0.0;
    }
    let denom = na.sqrt() * nb.sqrt();
    if denom == 0.0 || !denom.is_finite() {
        return 0.0;
    }
    (dot / denom).clamp(-1.0, 1.0)
}

/// Deterministic local 256-d signed feature-hashed embedding (unigrams + word bigrams + char 3-grams,
/// L2-normalized). Zero external model weights required; produces meaningful lexical-semantic vectors.
pub fn embed_text_local(text: &str) -> Vec<f32> {
    let mut vec = vec![0.0f32; EMBED_DIMS];
    let tokens: Vec<String> = text
        .to_lowercase()
        .split(|c: char| !c.is_alphanumeric())
        .filter(|s| s.len() >= 2)
        .map(str::to_string)
        .collect();
    if tokens.is_empty() {
        return vec;
    }
    let mut add_feat = |feat: &str, weight: f32| {
        let h = blake3_bytes(feat.as_bytes());
        let idx = u16::from_le_bytes([h[0], h[1]]) as usize % EMBED_DIMS;
        let sign = if h[2] & 1 == 0 { 1.0 } else { -1.0 };
        vec[idx] += sign * weight;
    };
    for (i, tok) in tokens.iter().enumerate() {
        add_feat(&format!("w:{tok}"), 1.5);
        if i + 1 < tokens.len() {
            add_feat(&format!("b:{tok}_{}", tokens[i + 1]), 1.0);
        }
        let chars: Vec<char> = tok.chars().collect();
        if chars.len() >= 3 {
            for win in chars.windows(3) {
                let g: String = win.iter().collect();
                add_feat(&format!("c:{g}"), 0.35);
            }
        }
    }
    let norm = vec
        .iter()
        .map(|&x| (x as f64) * (x as f64))
        .sum::<f64>()
        .sqrt();
    if norm > 0.0 {
        for x in &mut vec {
            *x = (*x as f64 / norm) as f32;
        }
    }
    vec
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ContextDeltaReport {
    pub vector_stats: GraphlinkReport,
    pub text_raw_bytes: usize,
    pub text_delta_bytes: usize,
    pub text_saved_pct: f64,
    pub added_segments: Vec<String>,
    pub removed_count: usize,
    pub unchanged_count: usize,
    pub semantic_drift: f64,
}

fn split_segments(text: &str) -> Vec<String> {
    text.split(['\n', '.', ';', '!', '?'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect()
}

/// Compute both a segment-level context delta and a Graphlink v2 vector delta.
pub fn context_delta(
    previous_text: &str,
    current_text: &str,
    epsilon: f32,
    mode: QuantMode,
) -> Result<ContextDeltaReport, CodecError> {
    let prev_vec = embed_text_local(previous_text);
    let curr_vec = embed_text_local(current_text);
    let (_, vector_stats) = graphlink_compress(&prev_vec, &curr_vec, epsilon, mode, None)?;

    let prev_set: BTreeSet<String> = split_segments(previous_text).into_iter().collect();
    let curr_segs = split_segments(current_text);
    let curr_set: BTreeSet<String> = curr_segs.iter().cloned().collect();

    let mut added_segments = Vec::new();
    let mut unchanged_count = 0usize;
    let mut seen_added = BTreeSet::new();
    for seg in curr_segs {
        if prev_set.contains(&seg) {
            unchanged_count += 1;
        } else if seen_added.insert(seg.clone()) {
            added_segments.push(seg);
        }
    }
    let removed_count = prev_set.difference(&curr_set).count();
    let delta_json = serde_json::json!({
        "base": &blake3_hex(previous_text.as_bytes())[..12],
        "add": &added_segments,
        "rm": removed_count,
    });
    let delta_toon = try_encode_toon(&delta_json).unwrap_or_else(|_| delta_json.to_string());
    let delta_lz4 = lz4_flex::compress_prepend_size(delta_toon.as_bytes());
    let text_raw_bytes = current_text.len();
    let text_delta_bytes = delta_toon.len().min(delta_lz4.len());
    let drift = (1.0 - cosine_similarity(&prev_vec, &curr_vec)).clamp(0.0, 2.0);
    Ok(ContextDeltaReport {
        vector_stats,
        text_raw_bytes,
        text_delta_bytes,
        text_saved_pct: pct_saved(text_raw_bytes, text_delta_bytes),
        added_segments,
        removed_count,
        unchanged_count,
        semantic_drift: (drift * 10_000.0).round() / 10_000.0,
    })
}

/// Compress arbitrary UTF-8/bytes with LZ4 (used by archival memory paging).
pub fn lz4_compress(data: &[u8]) -> Vec<u8> {
    lz4_flex::compress_prepend_size(data)
}

/// Decompress LZ4 payload with an explicit upper bound against bombs.
pub fn lz4_decompress(data: &[u8], max_bytes: usize) -> Result<Vec<u8>, CodecError> {
    if data.len() < 4 {
        return Err(CodecError::InvalidPacket("truncated lz4 data".into()));
    }
    let declared = u32::from_le_bytes(data[..4].try_into().unwrap()) as usize;
    if declared > max_bytes {
        return Err(CodecError::InvalidPacket("lz4 size exceeds limit".into()));
    }
    let out = lz4_flex::decompress_size_prepended(data)
        .map_err(|e| CodecError::InvalidPacket(format!("lz4: {e}")))?;
    if out.len() > max_bytes {
        return Err(CodecError::InvalidPacket(
            "lz4 decompressed size exceeds limit".into(),
        ));
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn vectors_of_different_length_are_not_similar() {
        assert_eq!(cosine_similarity(&[1.0, 0.0], &[1.0, 0.0, 0.5]), 0.0);
        assert!(cosine_similarity(&[1.0, 0.0], &[1.0, 0.0]) > 0.99);
    }

    #[test]
    fn lz4_decompress_enforces_max_bytes_bounds() {
        let payload = b"octopai-lz4-bounded-decompression-payload";
        let compressed = lz4_compress(payload);
        assert_eq!(lz4_decompress(&compressed, payload.len()).unwrap(), payload);
        assert!(lz4_decompress(&compressed, payload.len() - 1).is_err());

        // Forge a smaller declared 4-byte length prefix than the actual compressed payload so
        // pre-check passes and decompression either errors or triggers the post-decompression cap.
        let mut forged = compressed.clone();
        forged[..4].copy_from_slice(&4u32.to_le_bytes());
        assert!(lz4_decompress(&forged, 8).is_err());
    }

    #[test]
    fn toon_tabular_roundtrip_and_savings() {
        let doc = json!({
            "fabric": "keyexchange-local",
            "active": true,
            "empty_obj": {},
            "empty_arr": [],
            "tags": ["bft", "mcp", "a2a", "with,comma", "true", "42"],
            "arms": [
                {"id": "arm-coral", "role": "reason", "trust": 0.99, "cost": 1200},
                {"id": "arm-nori", "role": "memory", "trust": 0.98, "cost": 600},
                {"id": "arm-vega", "role": "route", "trust": 0.97, "cost": 400},
                {"id": "arm-kuro", "role": "guard", "trust": 1.0, "cost": 900},
                {"id": "arm-saffron", "role": "ledger", "trust": 0.99, "cost": 500}
            ],
            "nested": {
                "quote key": "hello: world\nline2",
                "mixed": [1, {"a": "x"}, {}, [10, 20], null]
            }
        });
        let rep = encode_toon_report(&doc);
        assert!(rep.roundtrip_lossless, "TOON was:\n{}", rep.toon);
        assert!(rep.toon.contains("arms[5]{"));
        assert!(rep.bytes_saved_pct > 25.0, "saved={}", rep.bytes_saved_pct);
        assert!(
            rep.tokens_saved_pct > 15.0,
            "tok_saved={}",
            rep.tokens_saved_pct
        );
    }

    #[test]
    fn toon_root_variants_and_errors() {
        for v in [
            json!(null),
            json!(42),
            json!("plain"),
            json!({}),
            json!([1, 2, 3]),
            json!([]),
        ] {
            let t = encode_toon(&v);
            assert_eq!(decode_toon(&t).unwrap(), v);
        }
        assert!(decode_toon("").is_err());
        assert!(decode_toon("\ta: 1").is_err());
        assert!(decode_toon("items[3]: a,b").is_err());
        assert!(decode_toon("items[1]{a,b}:\n  1").is_err());
        assert!(decode_toon("a: \"unterminated").is_err());
    }

    #[test]
    fn graphlink_all_modes_and_tamper_detection() {
        let base: Vec<f32> = (0..512).map(|i| ((i % 17) as f32 - 8.0) * 0.05).collect();
        let mut curr = base.clone();
        // Mutate only 5% of dimensions (realistic semantic delta)
        for i in (0..512).step_by(20) {
            curr[i] += if i % 40 == 0 { 0.35 } else { -0.25 };
        }
        for mode in [QuantMode::F32, QuantMode::I8, QuantMode::Bit1] {
            let (pkt, rep) = graphlink_compress(&base, &curr, 0.001, mode, None).unwrap();
            assert_eq!(rep.kept_dims, 26);
            assert!(
                rep.saved_pct > 85.0,
                "mode={mode:?} saved={}",
                rep.saved_pct
            );
            assert!(
                rep.cosine_similarity > 0.98,
                "mode={mode:?} cos={}",
                rep.cosine_similarity
            );
            if mode == QuantMode::F32 {
                assert!(rep.max_abs_error < 1e-6);
            }
            let mut tampered = pkt.clone();
            let last = tampered.len() - 1;
            tampered[last] ^= 0xff;
            assert_eq!(
                graphlink_decompress(&base, &tampered),
                Err(CodecError::ChecksumMismatch)
            );
        }
        // Top-k ratio pruning
        let (_, rep_cap) =
            graphlink_compress(&base, &curr, 0.0, QuantMode::I8, Some(0.02)).unwrap();
        assert_eq!(rep_cap.kept_dims, 10);
        // Error paths
        assert!(graphlink_compress(&[1.0], &[1.0, 2.0], 0.0, QuantMode::F32, None).is_err());
        assert!(graphlink_compress(&[], &[], 0.0, QuantMode::F32, None).is_err());
        assert!(graphlink_compress(&[f32::NAN], &[1.0], 0.0, QuantMode::F32, None).is_err());
        assert!(graphlink_compress(&[1.0], &[1.0], -1.0, QuantMode::F32, None).is_err());
        assert!(graphlink_compress(&[1.0], &[1.0], 0.0, QuantMode::F32, Some(1.5)).is_err());
        assert!(graphlink_decompress(&[1.0], b"short").is_err());
    }

    #[test]
    fn context_delta_and_lz4_work() {
        let prev = "OctopAI routes tasks across eight arms. Consensus requires two thirds quorum. Memory uses three tiers. Ledger entries are double entry.";
        let curr = "OctopAI routes tasks across eight arms. Consensus requires two thirds quorum. Memory uses three tiers. Ledger entries are double entry. Added post-quantum ML-DSA-65 checkpoints.";
        let rep = context_delta(prev, curr, 0.02, QuantMode::I8).unwrap();
        assert_eq!(rep.unchanged_count, 4);
        assert_eq!(rep.added_segments.len(), 1);
        assert_eq!(rep.removed_count, 0);
        assert!(rep.text_saved_pct > 20.0);
        assert!(rep.semantic_drift < 0.5);

        let c = lz4_compress(b"hello octopai hello octopai hello octopai");
        assert_eq!(
            lz4_decompress(&c, 1024).unwrap(),
            b"hello octopai hello octopai hello octopai"
        );
        assert!(lz4_decompress(&c, 4).is_err());
    }

    #[test]
    fn regression_graphlink_rejects_duplicate_indices_varint_overflow_and_nonfinite_f32() {
        let build_raw_pkt =
            |mode: u8, dims: u32, kept: u32, scale: f32, payload: &[u8]| -> Vec<u8> {
                let mut header = Vec::with_capacity(18);
                header.extend_from_slice(GRAPHLINK_MAGIC);
                header.push(mode);
                header.push(0u8); // uncompressed
                header.extend_from_slice(&dims.to_le_bytes());
                header.extend_from_slice(&kept.to_le_bytes());
                header.extend_from_slice(&scale.to_le_bytes());
                let mut check = header.clone();
                check.extend_from_slice(payload);
                let digest = blake3_bytes(&check);
                let mut pkt = header;
                pkt.extend_from_slice(&digest[..8]);
                pkt.extend_from_slice(payload);
                pkt
            };

        // 1. Duplicate index (gap == 0 for second entry) must be rejected
        let dup_payload = [0u8, 0u8, 1u8, 2u8]; // idx=0, gap=0 (dup idx=0), i8 deltas 1, 2
        let dup_pkt = build_raw_pkt(1, 4, 2, 1.0, &dup_payload);
        assert!(matches!(
            graphlink_decompress(&[0.0; 4], &dup_pkt),
            Err(CodecError::InvalidPacket(_))
        ));

        // 2. LEB128 u32 overflow at shift=28 (5th byte 0x10 > 0x0f) must be rejected
        let mut cursor = 0usize;
        assert!(read_varint(&[0x80, 0x80, 0x80, 0x80, 0x10], &mut cursor).is_err());

        // 3. Non-finite f32 delta (NaN) must be rejected
        let mut nan_payload = vec![0u8];
        nan_payload.extend_from_slice(&f32::NAN.to_le_bytes());
        let nan_pkt = build_raw_pkt(0, 4, 1, 1.0, &nan_payload);
        assert!(matches!(
            graphlink_decompress(&[0.0; 4], &nan_pkt),
            Err(CodecError::InvalidPacket(_))
        ));

        // 4. TOON conformance edge cases: spaces, numeric strings, keywords, unicode, non-uniform arrays
        let edge = json!({
            "spaces": " leading and trailing ",
            "empty": "",
            "num_str": "-0.5",
            "sci_str": "1e5",
            "nan_str": "NaN",
            "kw_true": "true",
            "kw_null": "null",
            "braces": "{}",
            "dash": "- item",
            "unicode": "OctopAI 🐙 日本語 — café",
            "key[0]": "bracket-key",
            "non_uniform": [{"a": 1}, {"a": 2, "b": 3}],
            "nested_empty": [[], {}, []]
        });
        let encoded = encode_toon(&edge);
        assert_eq!(decode_toon(&encoded).unwrap(), edge);
        // Non-uniform array must NOT fold to tabular syntax
        assert!(!encoded.contains("non_uniform[2]{"));
    }

    #[test]
    fn regression_toon_oom_depth_tabs_inline_tabular_and_graphlink_hardening() {
        // [C-1] Huge declared array length must fail cleanly without OOM
        assert!(decode_toon("items[999999999]{a}:\n  1").is_err());
        assert!(decode_toon("items[999999999]:\n  - 1").is_err());

        // [C-1] Excessive nesting depth must be rejected
        let mut deep = String::new();
        for i in 0..=(MAX_TOON_DEPTH + 4) {
            deep.push_str(&"  ".repeat(i));
            deep.push_str(&format!("k{i}:\n"));
        }
        deep.push_str(&"  ".repeat(MAX_TOON_DEPTH + 5));
        deep.push_str("leaf: 1\n");
        assert!(decode_toon(&deep).is_err());

        // [L-5] Tabs anywhere in leading indentation and inline tabular syntax rejected
        assert!(decode_toon("  \ta: 1").is_err());
        assert!(decode_toon("a[1]{x}: 1").is_err());

        // [H-6] cosine_similarity returns 0.0 for zero vectors and non-finite inputs
        assert_eq!(cosine_similarity(&[0.0, 0.0], &[0.0, 0.0]), 0.0);
        assert_eq!(cosine_similarity(&[f32::NAN, 1.0], &[1.0, 1.0]), 0.0);
        assert_eq!(cosine_similarity(&[f32::INFINITY, 1.0], &[1.0, 1.0]), 0.0);

        // [M-3] Delta overflow in f32 rejected cleanly via f64 arithmetic
        assert!(graphlink_compress(&[-f32::MAX], &[f32::MAX], 0.0, QuantMode::F32, None).is_err());

        // [M-3] Graphlink decompress rejects reserved flags, non-finite baseline, trailing bytes,
        //       and oversized uncompressed payloads
        let build_raw_pkt =
            |mode: u8, flags: u8, dims: u32, kept: u32, scale: f32, payload: &[u8]| -> Vec<u8> {
                let mut header = Vec::with_capacity(18);
                header.extend_from_slice(GRAPHLINK_MAGIC);
                header.push(mode);
                header.push(flags);
                header.extend_from_slice(&dims.to_le_bytes());
                header.extend_from_slice(&kept.to_le_bytes());
                header.extend_from_slice(&scale.to_le_bytes());
                let mut hasher = blake3::Hasher::new();
                hasher.update(&header);
                hasher.update(payload);
                let digest = *hasher.finalize().as_bytes();
                let mut pkt = header;
                pkt.extend_from_slice(&digest[..8]);
                pkt.extend_from_slice(payload);
                pkt
            };

        let reserved_flags_pkt = build_raw_pkt(1, 0x02, 2, 1, 1.0, &[0u8, 1u8]);
        assert!(matches!(
            graphlink_decompress(&[0.0, 0.0], &reserved_flags_pkt),
            Err(CodecError::InvalidPacket(_))
        ));

        let trailing_pkt = build_raw_pkt(1, 0, 2, 1, 1.0, &[0u8, 1u8, 0xde, 0xad]);
        assert!(matches!(
            graphlink_decompress(&[0.0, 0.0], &trailing_pkt),
            Err(CodecError::InvalidPacket(_))
        ));

        let valid_pkt = build_raw_pkt(1, 0, 2, 1, 1.0, &[0u8, 1u8]);
        assert!(matches!(
            graphlink_decompress(&[f32::NAN, 0.0], &valid_pkt),
            Err(CodecError::InvalidVector(_))
        ));

        let overflow_reconstruct = build_raw_pkt(
            0,
            0,
            1,
            1,
            1.0,
            &[0u8]
                .into_iter()
                .chain(f32::MAX.to_le_bytes())
                .collect::<Vec<u8>>(),
        );
        assert!(matches!(
            graphlink_decompress(&[f32::MAX], &overflow_reconstruct),
            Err(CodecError::InvalidPacket(_))
        ));
    }

    /// Build `levels` nested containers (level 0 is the root) ending in `leaf`, which is the
    /// innermost container itself. `is_object(i)` picks the kind of container `i`.
    fn nested(levels: usize, is_object: impl Fn(usize) -> bool, leaf: Value) -> Value {
        let mut v = leaf;
        for i in (0..levels - 1).rev() {
            v = if is_object(i) {
                json!({ "k": v })
            } else {
                Value::Array(vec![v])
            };
        }
        v
    }

    fn default_leaf(is_object: bool) -> Value {
        if is_object {
            json!({ "k": {} })
        } else {
            json!([1])
        }
    }

    fn indent_lines(text: &str, spaces: usize) -> String {
        let pad = " ".repeat(spaces);
        text.lines()
            .map(|l| format!("{pad}{l}"))
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// TOON text of `inner_text`'s value wrapped in one more container, written by hand so that
    /// documents deeper than the encoder allows can be fed to the decoder.
    fn wrap_toon(inner_text: &str, outer_is_object: bool, inner_is_object: bool) -> String {
        match (outer_is_object, inner_is_object) {
            (true, true) => format!("k:\n{}", indent_lines(inner_text, 2)),
            (true, false) => format!("k{inner_text}"),
            (false, _) => format!("[1]:\n  -\n{}", indent_lines(inner_text, 4)),
        }
    }

    type Shape = (&'static str, fn(usize) -> bool);

    const NESTING_SHAPES: [Shape; 4] = [
        ("objects", |_| true),
        ("arrays", |_| false),
        ("object, array, object, ...", |i| i % 2 == 0),
        ("array, object, array, ...", |i| i % 2 == 1),
    ];

    fn check_depth_limit_for_every_shape() {
        // Level 0 is the root, so MAX_TOON_DEPTH + 1 containers reach the deepest allowed level.
        let at_limit = MAX_TOON_DEPTH + 1;
        for (name, is_object) in NESTING_SHAPES {
            // The hand-written wrapper produces exactly what the encoder writes.
            let small_tail = nested(4, |i| is_object(i + 1), default_leaf(is_object(4)));
            assert_eq!(
                wrap_toon(
                    &try_encode_toon(&small_tail).unwrap(),
                    is_object(0),
                    is_object(1)
                ),
                try_encode_toon(&nested(5, is_object, default_leaf(is_object(4)))).unwrap(),
                "{name}"
            );

            // At the limit: encodes, decodes, and round-trips.
            let deepest = nested(at_limit, is_object, default_leaf(is_object(at_limit - 1)));
            let text = try_encode_toon(&deepest).unwrap_or_else(|e| panic!("{name}: {e}"));
            assert_eq!(encode_toon(&deepest), text, "{name}");
            assert_eq!(
                decode_toon(&text).unwrap_or_else(|e| panic!("{name}: {e}")),
                deepest,
                "{name}"
            );

            // One level deeper: the encoder refuses, and so does the decoder.
            let too_deep = nested(at_limit + 1, is_object, default_leaf(is_object(at_limit)));
            assert_eq!(
                try_encode_toon(&too_deep),
                Err(ToonEncodeError::TooDeep),
                "{name}"
            );
            assert_eq!(encode_toon(&too_deep), "", "{name}");
            let tail = nested(
                at_limit,
                |i| is_object(i + 1),
                default_leaf(is_object(at_limit)),
            );
            let too_deep_text =
                wrap_toon(&try_encode_toon(&tail).unwrap(), is_object(0), is_object(1));
            match decode_toon(&too_deep_text) {
                Err(CodecError::ToonParse { message, .. }) => {
                    assert!(
                        message.contains("maximum nesting depth"),
                        "{name}: {message}"
                    );
                }
                other => panic!("{name}: decoder accepted a too-deep document: {other:?}"),
            }

            // A table at the deepest level is allowed (its rows do not add a level); one level
            // deeper it is refused on both sides.
            let table = json!([{"a": 1, "b": "x"}, {"a": 2, "b": "y"}]);
            let table_at_limit = nested(at_limit, is_object, table.clone());
            let table_text = try_encode_toon(&table_at_limit).unwrap();
            assert!(table_text.contains("[2]{a,b}:"), "{name}");
            assert_eq!(decode_toon(&table_text).unwrap(), table_at_limit, "{name}");
            let table_tail = nested(at_limit, |i| is_object(i + 1), table.clone());
            let table_too_deep_text = wrap_toon(
                &try_encode_toon(&table_tail).unwrap(),
                is_object(0),
                is_object(1),
            );
            assert!(decode_toon(&table_too_deep_text).is_err(), "{name}");
            assert_eq!(
                try_encode_toon(&nested(at_limit + 1, is_object, table)),
                Err(ToonEncodeError::TooDeep),
                "{name}"
            );
        }

        // Far past the limit the encoder still returns an error and the decoder still rejects.
        let mut very_deep = json!([1]);
        for _ in 0..600 {
            very_deep = Value::Array(vec![very_deep]);
        }
        assert_eq!(try_encode_toon(&very_deep), Err(ToonEncodeError::TooDeep));
        let mut very_deep_text = String::new();
        for i in 0..600 {
            very_deep_text.push_str(&" ".repeat(4 * i));
            very_deep_text.push_str("[1]:\n");
            very_deep_text.push_str(&" ".repeat(4 * i + 2));
            very_deep_text.push_str("-\n");
        }
        very_deep_text.push_str(&" ".repeat(2_400));
        very_deep_text.push_str("[1]: 1");
        assert!(decode_toon(&very_deep_text).is_err());
    }

    #[test]
    fn encode_report_shows_no_savings_for_a_value_that_is_too_deep_to_encode() {
        let at_limit = nested(MAX_TOON_DEPTH + 1, |_| false, json!([1]));
        let ok = encode_toon_report(&at_limit);
        assert!(ok.roundtrip_lossless);
        assert!(!ok.toon.is_empty());
        assert_eq!(ok.toon_bytes, ok.toon.len());

        let too_deep = nested(MAX_TOON_DEPTH + 2, |_| false, json!([1]));
        let rep = encode_toon_report(&too_deep);
        assert_eq!(rep.toon, "");
        assert_eq!((rep.toon_bytes, rep.toon_est_tokens), (0, 0));
        assert_eq!((rep.bytes_saved_pct, rep.tokens_saved_pct), (0.0, 0.0));
        assert!(!rep.roundtrip_lossless);
        assert!(rep.json_bytes > 0 && rep.json_est_tokens > 0);
    }

    #[test]
    fn toon_depth_limit_is_the_same_for_encoding_and_decoding_on_every_nesting_path() {
        check_depth_limit_for_every_shape();
    }

    #[test]
    fn toon_depth_limit_fits_on_a_two_megabyte_stack() {
        std::thread::Builder::new()
            .stack_size(2 * 1024 * 1024)
            .spawn(check_depth_limit_for_every_shape)
            .unwrap()
            .join()
            .expect("encoding and decoding at the depth limit must not overflow a 2 MiB stack");
    }

    /// xorshift64* generator with a fixed seed, so every run checks the same cases.
    struct TestRng(u64);

    impl TestRng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
        }

        fn below(&mut self, n: usize) -> usize {
            (self.next() % n as u64) as usize
        }

        fn pick<'a, T>(&mut self, items: &'a [T]) -> &'a T {
            &items[self.below(items.len())]
        }
    }

    /// Strings chosen to collide with TOON syntax: keywords, numbers, delimiters, quotes,
    /// whitespace, control characters, and non-ASCII text.
    const TRICKY: &[&str] = &[
        "",
        " ",
        "a",
        "-",
        "- x",
        "true",
        "false",
        "null",
        "1",
        "1.0",
        "1e5",
        "NaN",
        "inf",
        ":",
        "a:b",
        "a,b",
        "[1]",
        "{}",
        "{a}",
        "\"",
        "\\",
        "\n",
        "\t",
        "\r",
        "é",
        "🐙",
        "#",
        "a b",
        " a",
        "a ",
        "[",
        "]",
        "-1",
        "+1",
        "0x10",
        ".5",
        "5.",
        "k[2]",
        "k[2]{a}:",
        "a\u{2028}b",
        "\u{85}",
        "\u{a0}x",
        "x\u{a0}",
        "-\n",
        "- ",
        "-a",
        "key",
        "0",
        "00",
        "a.b",
        "\u{0}",
        "\u{feff}",
        "a\u{b}b",
        "\u{1f}",
        ",",
        "a, b",
        "\"q\"",
        "{",
        "}",
        "[0]:",
        "- -",
        "--",
    ];

    fn random_string(rng: &mut TestRng) -> String {
        let parts = 1 + rng.below(3);
        (0..parts).map(|_| *rng.pick(TRICKY)).collect()
    }

    fn random_number(rng: &mut TestRng) -> Value {
        match rng.below(8) {
            0 => json!(i64::MIN),
            1 => json!(u64::MAX),
            2 => json!(rng.next() as i64),
            3 => json!(-0.0),
            4 => json!(1e300),
            5 => json!(1.0),
            6 => {
                let f = f64::from_bits(rng.next());
                if f.is_finite() {
                    json!(f)
                } else {
                    Value::Null
                }
            }
            _ => json!(rng.below(100)),
        }
    }

    fn random_value(rng: &mut TestRng, depth: usize) -> Value {
        let kind = if depth == 0 {
            rng.below(4)
        } else {
            rng.below(7)
        };
        match kind {
            0 => Value::Null,
            1 => Value::Bool(rng.below(2) == 0),
            2 => random_number(rng),
            3 => Value::String(random_string(rng)),
            4 => {
                let n = rng.below(4);
                Value::Array((0..n).map(|_| random_value(rng, depth - 1)).collect())
            }
            5 => {
                let n = rng.below(4);
                let mut m = Map::new();
                for _ in 0..n {
                    m.insert(random_string(rng), random_value(rng, depth - 1));
                }
                Value::Object(m)
            }
            _ => {
                // Uniform array of flat objects, which the encoder writes as a table.
                let cols: Vec<String> = (0..1 + rng.below(3))
                    .map(|i| {
                        if rng.below(3) == 0 {
                            random_string(rng)
                        } else {
                            format!("c{i}")
                        }
                    })
                    .collect();
                let rows = 1 + rng.below(3);
                Value::Array(
                    (0..rows)
                        .map(|_| {
                            let mut m = Map::new();
                            for c in &cols {
                                let v = match rng.below(4) {
                                    0 => Value::Null,
                                    1 => random_number(rng),
                                    2 => Value::Bool(true),
                                    _ => Value::String(random_string(rng)),
                                };
                                m.insert(c.clone(), v);
                            }
                            Value::Object(m)
                        })
                        .collect(),
                )
            }
        }
    }

    #[test]
    fn toon_roundtrips_random_values() {
        let mut rng = TestRng(0x9E37_79B9_7F4A_7C15);
        for case in 0..5_000 {
            let value = random_value(&mut rng, 4);
            let text = encode_toon(&value);
            let back = decode_toon(&text);
            assert_eq!(
                back.as_ref().ok(),
                Some(&value),
                "case {case}: json={} toon={text:?} decoded={back:?}",
                serde_json::to_string(&value).unwrap()
            );
        }
    }

    #[test]
    fn toon_decoder_never_panics_and_its_output_roundtrips() {
        const ALPHABET: &[char] = &[
            ' ', ' ', '\n', '\n', '-', ':', '[', ']', '{', '}', ',', '"', '\\', 'a', 'k', '1', '0',
            '\t', 'é', '+', '.', 'e',
        ];
        let mut rng = TestRng(0xD1B5_4A32_D192_ED03);
        let mut accepted = 0usize;
        let mut check = |text: &str| {
            if let Ok(value) = decode_toon(text) {
                accepted += 1;
                let again = encode_toon(&value);
                assert_eq!(
                    decode_toon(&again).as_ref().ok(),
                    Some(&value),
                    "input={text:?} re-encoded={again:?}"
                );
            }
        };
        // Arbitrary text.
        for _ in 0..4_000 {
            let len = rng.below(48);
            let text: String = (0..len).map(|_| *rng.pick(ALPHABET)).collect();
            check(&text);
        }
        // Valid documents with one to three characters replaced, removed, or inserted.
        for _ in 0..4_000 {
            let mut chars: Vec<char> = encode_toon(&random_value(&mut rng, 3)).chars().collect();
            for _ in 0..1 + rng.below(3) {
                if chars.is_empty() {
                    break;
                }
                let pos = rng.below(chars.len());
                match rng.below(3) {
                    0 => chars[pos] = *rng.pick(ALPHABET),
                    1 => {
                        chars.remove(pos);
                    }
                    _ => chars.insert(pos, *rng.pick(ALPHABET)),
                }
            }
            check(&chars.into_iter().collect::<String>());
        }
        assert!(accepted > 100, "only {accepted} inputs decoded");
    }

    fn graphlink_packet(
        mode: u8,
        flags: u8,
        dims: u32,
        kept: u32,
        scale: f32,
        payload: &[u8],
    ) -> Vec<u8> {
        let mut pkt = Vec::with_capacity(26 + payload.len());
        pkt.extend_from_slice(GRAPHLINK_MAGIC);
        pkt.push(mode);
        pkt.push(flags);
        pkt.extend_from_slice(&dims.to_le_bytes());
        pkt.extend_from_slice(&kept.to_le_bytes());
        pkt.extend_from_slice(&scale.to_le_bytes());
        let mut hasher = blake3::Hasher::new();
        hasher.update(&pkt);
        hasher.update(payload);
        let digest = *hasher.finalize().as_bytes();
        pkt.extend_from_slice(&digest[..8]);
        pkt.extend_from_slice(payload);
        pkt
    }

    #[test]
    fn graphlink_decompress_never_panics_on_arbitrary_packets() {
        let mut rng = TestRng(0xA076_1D64_78BD_642F);
        let baseline: Vec<f32> = (0..16).map(|i| i as f32 * 0.25 - 2.0).collect();
        let mut accepted = 0usize;
        for _ in 0..6_000 {
            // Start from a well-formed body: `kept` ascending indices as gaps, then the deltas.
            let mut mode = rng.below(3) as u8;
            let mut kept = rng.below(17) as u32;
            let mut dims = 16u32;
            let mut flags = 0u8;
            let mut scale = 0.5f32;
            let mut body = Vec::new();
            let mut chosen = 0u32;
            let mut prev = 0usize;
            for idx in 0..16usize {
                if chosen < kept && rng.below(16 - idx) < (kept - chosen) as usize {
                    body.push((idx - prev) as u8);
                    prev = idx;
                    chosen += 1;
                }
            }
            match mode {
                0 => {
                    for _ in 0..kept {
                        let delta = (rng.below(200) as f32 - 100.0) / 8.0;
                        body.extend_from_slice(&delta.to_le_bytes());
                    }
                }
                1 => body.extend((0..kept).map(|_| rng.below(256) as u8)),
                _ => body.extend((0..kept.div_ceil(8)).map(|_| rng.below(256) as u8)),
            }
            // Half of the packets are then damaged in one or two places.
            if rng.below(2) == 0 {
                for _ in 0..1 + rng.below(2) {
                    match rng.below(8) {
                        0 if !body.is_empty() => {
                            let pos = rng.below(body.len());
                            body[pos] = rng.below(256) as u8;
                        }
                        1 => {
                            body.pop();
                        }
                        2 => body.push(rng.below(256) as u8),
                        3 => kept = rng.below(40) as u32,
                        4 => mode = rng.below(5) as u8,
                        5 => scale = f32::from_bits(rng.next() as u32),
                        6 => dims = rng.next() as u32 >> rng.below(32),
                        _ => flags = rng.below(4) as u8,
                    }
                }
            }
            if rng.below(3) == 0 {
                flags |= 1;
                body = lz4_compress(&body);
            }
            let pkt = graphlink_packet(mode, flags, dims, kept, scale, &body);
            if let Ok(out) = graphlink_decompress(&baseline, &pkt) {
                accepted += 1;
                assert_eq!(out.len(), baseline.len());
                assert!(out.iter().all(|v| v.is_finite()));
            }
            // Every prefix of a packet, and fully random bytes, must be handled too.
            let cut = rng.below(pkt.len() + 1);
            assert!(cut == pkt.len() || graphlink_decompress(&baseline, &pkt[..cut]).is_err());
            let noise: Vec<u8> = (0..rng.below(64)).map(|_| rng.below(256) as u8).collect();
            assert!(graphlink_decompress(&baseline, &noise).is_err());
        }
        assert!(accepted > 100, "only {accepted} packets decoded");
    }

    #[test]
    fn graphlink_roundtrips_random_vectors() {
        let mut rng = TestRng(0x2545_F491_4F6C_DD1D);
        // Multiples of 1/64 below 128 in magnitude: differences and sums are exact in f32.
        let sample = |rng: &mut TestRng| (rng.below(16_384) as f32 - 8_192.0) / 64.0;
        for case in 0..2_000 {
            let dims = 1 + rng.below(48);
            let baseline: Vec<f32> = (0..dims).map(|_| sample(&mut rng)).collect();
            let current: Vec<f32> = baseline
                .iter()
                .map(|&b| {
                    if rng.below(3) == 0 {
                        b
                    } else {
                        sample(&mut rng)
                    }
                })
                .collect();
            let changed = baseline
                .iter()
                .zip(&current)
                .filter(|(b, c)| b != c)
                .count();
            let max_delta = baseline
                .iter()
                .zip(&current)
                .map(|(b, c)| (c - b).abs())
                .fold(0.0f32, f32::max);

            for mode in [QuantMode::F32, QuantMode::I8, QuantMode::Bit1] {
                let (pkt, report) = graphlink_compress(&baseline, &current, 0.0, mode, None)
                    .unwrap_or_else(|e| panic!("case {case} {mode:?}: {e}"));
                assert_eq!(report.kept_dims, changed, "case {case} {mode:?}");
                let out = graphlink_decompress(&baseline, &pkt)
                    .unwrap_or_else(|e| panic!("case {case} {mode:?}: {e}"));
                assert_eq!(out.len(), dims);
                for i in 0..dims {
                    let (b, c, o) = (baseline[i], current[i], out[i]);
                    if b == c {
                        assert_eq!(o, b, "case {case} {mode:?} dim {i}: unchanged value moved");
                        continue;
                    }
                    match mode {
                        // Lossless.
                        QuantMode::F32 => assert_eq!(o, c, "case {case} dim {i}"),
                        // Within half a quantization step (max_delta / 127).
                        QuantMode::I8 => assert!(
                            (o - c).abs() <= max_delta / 127.0 * 0.5 + 1e-3,
                            "case {case} dim {i}: {o} vs {c} (max delta {max_delta})"
                        ),
                        // Moves every changed dimension in the right direction.
                        QuantMode::Bit1 => assert!(
                            (o - b) * (c - b) > 0.0,
                            "case {case} dim {i}: {b} -> {o}, wanted towards {c}"
                        ),
                    }
                }

                // Any single flipped bit is rejected.
                let mut damaged = pkt.clone();
                let pos = rng.below(damaged.len());
                damaged[pos] ^= 1 << rng.below(8);
                assert!(
                    graphlink_decompress(&baseline, &damaged).is_err(),
                    "case {case} {mode:?}: flipped bit at byte {pos} accepted"
                );
            }

            // Pruning options never make the packet unreadable.
            let epsilon = rng.below(8) as f32 * 0.5;
            let keep = [None, Some(0.0), Some(0.25), Some(1.0)][rng.below(4)];
            let mode = *rng.pick(&[QuantMode::F32, QuantMode::I8, QuantMode::Bit1]);
            let (pkt, report) = graphlink_compress(&baseline, &current, epsilon, mode, keep)
                .unwrap_or_else(|e| panic!("case {case}: {e}"));
            assert!(report.kept_dims <= changed);
            assert_eq!(graphlink_decompress(&baseline, &pkt).unwrap().len(), dims);
        }
    }
}
