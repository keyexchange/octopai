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
pub fn encode_toon_report(value: &Value) -> ToonEncodeReport {
    let start = Instant::now();
    let json_str = serde_json::to_string_pretty(value).unwrap_or_else(|_| "null".into());
    let toon = encode_toon(value);
    let elapsed_us = start.elapsed().as_micros() as u64;
    let json_bytes = json_str.len();
    let toon_bytes = toon.len();
    let json_est_tokens = estimate_tokens(&json_str);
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
pub fn encode_toon(value: &Value) -> String {
    let mut out = String::new();
    write_root(value, &mut out);
    while out.ends_with('\n') {
        out.pop();
    }
    out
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

fn write_root(value: &Value, out: &mut String) {
    match value {
        Value::Object(map) => {
            if map.is_empty() {
                out.push_str("{}");
            } else {
                write_object(map, 0, out);
            }
        }
        Value::Array(arr) => write_array_header_and_body(None, arr, 0, out),
        _ => out.push_str(&format_primitive(value, false)),
    }
}

fn write_object(map: &Map<String, Value>, depth: usize, out: &mut String) {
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
                    write_object(inner, depth + 1, out);
                }
            }
            Value::Array(arr) => write_array_header_and_body(Some(&fk), arr, depth, out),
            _ => {
                write_indent(out, depth);
                out.push_str(&fk);
                out.push_str(": ");
                out.push_str(&format_primitive(v, false));
                out.push('\n');
            }
        }
    }
}

fn write_array_header_and_body(key: Option<&str>, arr: &[Value], depth: usize, out: &mut String) {
    write_indent(out, depth);
    if let Some(k) = key {
        out.push_str(k);
    }
    if arr.is_empty() {
        out.push_str("[0]:\n");
        return;
    }
    if arr.iter().all(is_primitive) {
        out.push_str(&format!("[{}]: ", arr.len()));
        let joined: Vec<String> = arr.iter().map(|v| format_primitive(v, true)).collect();
        out.push_str(&joined.join(","));
        out.push('\n');
        return;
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
        return;
    }
    // Mixed / nested array: YAML-style dash items
    out.push_str(&format!("[{}]:\n", arr.len()));
    for item in arr {
        match item {
            Value::Object(obj) if !obj.is_empty() => {
                write_indent(out, depth + 1);
                out.push_str("-\n");
                write_object(obj, depth + 2, out);
            }
            Value::Object(_) => {
                write_indent(out, depth + 1);
                out.push_str("- {}\n");
            }
            Value::Array(inner) => {
                write_indent(out, depth + 1);
                out.push_str("-\n");
                write_array_header_and_body(None, inner, depth + 2, out);
            }
            _ => {
                write_indent(out, depth + 1);
                out.push_str("- ");
                out.push_str(&format_primitive(item, false));
                out.push('\n');
            }
        }
    }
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

pub fn cosine_similarity(a: &[f32], b: &[f32]) -> f64 {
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
    let delta_toon = encode_toon(&delta_json);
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
    lz4_flex::decompress_size_prepended(data)
        .map_err(|e| CodecError::InvalidPacket(format!("lz4: {e}")))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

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
}
