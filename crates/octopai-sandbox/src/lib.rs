//! Fuel-metered, memory-capped, zero-import WebAssembly actor sandbox for OctopAI.
//!
//! Uses pure-Rust `wasmi` with:
//! - Strict magic-byte (`\0asm\x01\0\0\0`) and size validation (`<= 256 KiB`)
//! - **Zero ambient host imports**: any module requesting filesystem, network,
//!   clock, or unknown host imports is rejected before instantiation
//! - Deterministic **fuel metering** so runaway/infinite-loop actors trap cleanly
//! - Strict **linear-memory page cap** (1..=64 pages, i.e. 64 KiB..=4 MiB) via `ResourceLimiter`
//! - Four real built-in `.wasm` cognitive micro-kernels compiled from auditable WAT.

#![forbid(unsafe_code)]

use chrono::Utc;
use octopai_crypto::blake3_hex;
use serde::{Deserialize, Serialize};
use std::time::Instant;
use thiserror::Error;
use uuid::Uuid;
use wasmi::core::ValType;
use wasmi::{
    Config, EnforcedLimits, Engine, ExternType, Linker, Module, ResourceLimiter, Store,
    StoreLimits, StoreLimitsBuilder, Val,
};

/// Standard WebAssembly binary magic + version 1 header (`\0asm\x01\0\0\0`).
pub const WASM_MAGIC: &[u8; 8] = b"\0asm\x01\0\0\0";
/// Maximum uploaded `.wasm` binary size (`256 KiB`).
pub const MAX_WASM_BYTES: usize = 256 * 1024;
/// Minimum fuel budget accepted (or clamped to) by [`execute_wasm`].
pub const MIN_FUEL_LIMIT: u64 = 100;
/// Maximum fuel budget accepted (or clamped to) by [`execute_wasm`].
pub const MAX_FUEL_LIMIT: u64 = 5_000_000;
/// Minimum linear memory limit in 64 KiB WebAssembly pages (`1` = `64 KiB`).
pub const MIN_MEMORY_PAGES: u32 = 1;
/// Maximum linear memory limit in 64 KiB WebAssembly pages (`64` = `4 MiB`).
pub const MAX_MEMORY_PAGES: u32 = 64; // 4 MiB
const PAGE_BYTES: usize = 65_536;

/// Validate execution limits explicitly without silently clamping out-of-range values.
///
/// Callers that prefer fail-closed rejection can invoke this before [`execute_wasm`].
pub fn validate_wasm_limits(fuel_limit: u64, max_memory_pages: u32) -> Result<(), SandboxError> {
    if !(MIN_FUEL_LIMIT..=MAX_FUEL_LIMIT).contains(&fuel_limit) {
        return Err(SandboxError::InvalidRequest(format!(
            "fuel_limit ({fuel_limit}) must be between {MIN_FUEL_LIMIT} and {MAX_FUEL_LIMIT}"
        )));
    }
    if !(MIN_MEMORY_PAGES..=MAX_MEMORY_PAGES).contains(&max_memory_pages) {
        return Err(SandboxError::InvalidRequest(format!(
            "max_memory_pages ({max_memory_pages}) must be between {MIN_MEMORY_PAGES} and {MAX_MEMORY_PAGES}"
        )));
    }
    Ok(())
}

#[derive(Debug, Error)]
pub enum SandboxError {
    #[error("invalid WebAssembly module: {0}")]
    InvalidModule(String),
    #[error("module exceeds maximum size of {MAX_WASM_BYTES} bytes")]
    TooLarge,
    #[error("host imports are forbidden in the isolated sandbox (found '{0}')")]
    ForbiddenImport(String),
    #[error("invalid execution request: {0}")]
    InvalidRequest(String),
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
pub struct WasmExportSig {
    pub name: String,
    pub params: Vec<String>,
    pub results: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WasmModuleInfo {
    pub id: String,
    pub name: String,
    pub description: String,
    pub builtin: bool,
    pub size_bytes: usize,
    pub blake3: String,
    pub exports: Vec<WasmExportSig>,
    pub created_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct WasmRunRecord {
    pub id: String,
    pub module_id: String,
    pub function: String,
    pub args: Vec<i64>,
    pub status: String, // "ok" | "out_of_fuel" | "trapped" | "rejected"
    pub result: Option<Vec<i64>>,
    pub error_message: Option<String>,
    pub fuel_limit: u64,
    pub fuel_consumed: u64,
    pub memory_pages_limit: u32,
    pub elapsed_us: u64,
    pub created_at: String,
}

struct SandboxHost {
    limits: StoreLimits,
}

impl SandboxHost {
    fn new(max_pages: u32) -> Self {
        let max_bytes = (max_pages as usize).saturating_mul(PAGE_BYTES);
        Self {
            limits: StoreLimitsBuilder::new()
                .memory_size(max_bytes)
                .memories(1)
                .tables(2)
                .table_elements(256)
                .instances(1)
                .build(),
        }
    }
}

struct WasmInspection {
    exports: Vec<WasmExportSig>,
}

fn new_engine() -> Engine {
    let mut cfg = Config::default();
    cfg.consume_fuel(true);
    cfg.enforced_limits(EnforcedLimits::strict());
    Engine::new(&cfg)
}

fn val_type_name(vt: ValType) -> &'static str {
    match vt {
        ValType::I32 => "i32",
        ValType::I64 => "i64",
        ValType::F32 => "f32",
        ValType::F64 => "f64",
        ValType::FuncRef => "funcref",
        ValType::ExternRef => "externref",
    }
}

fn compile_and_inspect(bytes: &[u8]) -> Result<(Engine, Module, WasmInspection), SandboxError> {
    if bytes.len() > MAX_WASM_BYTES {
        return Err(SandboxError::TooLarge);
    }
    if bytes.len() < 8 || &bytes[..8] != WASM_MAGIC {
        return Err(SandboxError::InvalidModule(
            "missing WebAssembly v1 magic header (\\0asm\\x01\\0\\0\\0)".into(),
        ));
    }
    let engine = new_engine();
    let module =
        Module::new(&engine, bytes).map_err(|e| SandboxError::InvalidModule(e.to_string()))?;

    if let Some(imp) = module.imports().next() {
        return Err(SandboxError::ForbiddenImport(format!(
            "{}::{}",
            imp.module(),
            imp.name()
        )));
    }

    let mut exports = Vec::new();
    for exp in module.exports() {
        if let ExternType::Func(ft) = exp.ty() {
            exports.push(WasmExportSig {
                name: exp.name().to_string(),
                params: ft
                    .params()
                    .iter()
                    .copied()
                    .map(|t| val_type_name(t).into())
                    .collect(),
                results: ft
                    .results()
                    .iter()
                    .copied()
                    .map(|t| val_type_name(t).into())
                    .collect(),
            });
        }
    }
    if exports.is_empty() {
        return Err(SandboxError::InvalidModule(
            "module must export at least one function".into(),
        ));
    }
    Ok((engine, module, WasmInspection { exports }))
}

/// Validate raw `.wasm` bytes and extract exported function signatures.
pub fn inspect_wasm(bytes: &[u8]) -> Result<Vec<WasmExportSig>, SandboxError> {
    let (_, _, inspection) = compile_and_inspect(bytes)?;
    Ok(inspection.exports)
}

/// Execute an exported integer/numeric function inside a fresh, isolated, fuel-metered store.
///
/// Out-of-range limits are clamped to `MIN_FUEL_LIMIT..=MAX_FUEL_LIMIT` (`100..=5_000_000`) and
/// `MIN_MEMORY_PAGES..=MAX_MEMORY_PAGES` (`1..=64`), and the effective clamped limits are recorded
/// on the returned [`WasmRunRecord`]. Call [`validate_wasm_limits`] first if out-of-range inputs
/// should be rejected instead of clamped.
pub fn execute_wasm(
    module_id: &str,
    wasm_bytes: &[u8],
    function: &str,
    args: &[i64],
    fuel_limit: u64,
    max_memory_pages: u32,
) -> WasmRunRecord {
    let start = Instant::now();
    let id = format!("wasm_{}", Uuid::new_v4().simple());
    let created_at = Utc::now().to_rfc3339();
    let fuel = fuel_limit.clamp(MIN_FUEL_LIMIT, MAX_FUEL_LIMIT);
    let pages = max_memory_pages.clamp(MIN_MEMORY_PAGES, MAX_MEMORY_PAGES);

    let reject = |msg: String| WasmRunRecord {
        id: id.clone(),
        module_id: module_id.to_string(),
        function: function.to_string(),
        args: args.to_vec(),
        status: "rejected".into(),
        result: None,
        error_message: Some(msg),
        fuel_limit: fuel,
        fuel_consumed: 0,
        memory_pages_limit: pages,
        elapsed_us: start.elapsed().as_micros() as u64,
        created_at: created_at.clone(),
    };

    let (engine, module, _inspection) = match compile_and_inspect(wasm_bytes) {
        Ok(compiled) => compiled,
        Err(e) => return reject(e.to_string()),
    };
    let mut store = Store::new(&engine, SandboxHost::new(pages));
    store.limiter(|host| &mut host.limits as &mut dyn ResourceLimiter);
    if let Err(e) = store.set_fuel(fuel) {
        return reject(format!("fuel setup failed: {e}"));
    }
    let linker = Linker::<SandboxHost>::new(&engine);
    let instance = match linker
        .instantiate(&mut store, &module)
        .and_then(|pre| pre.start(&mut store))
    {
        Ok(inst) => inst,
        Err(e) => {
            let rem = store.get_fuel().unwrap_or(0);
            let msg = e.to_string();
            let status = if msg.to_lowercase().contains("fuel") || rem == 0 {
                "out_of_fuel"
            } else {
                "trapped"
            };
            return WasmRunRecord {
                id,
                module_id: module_id.to_string(),
                function: function.to_string(),
                args: args.to_vec(),
                status: status.into(),
                result: None,
                error_message: Some(msg),
                fuel_limit: fuel,
                fuel_consumed: fuel.saturating_sub(rem),
                memory_pages_limit: pages,
                elapsed_us: start.elapsed().as_micros() as u64,
                created_at,
            };
        }
    };

    let Some(func) = instance.get_func(&store, function) else {
        return reject(format!("exported function '{function}' not found"));
    };
    let ty = func.ty(&store);
    if ty.params().len() != args.len() {
        return reject(format!(
            "function '{function}' expects {} argument(s), got {}",
            ty.params().len(),
            args.len()
        ));
    }
    let mut wasm_args = Vec::with_capacity(args.len());
    for (pt, &arg) in ty.params().iter().zip(args.iter()) {
        match pt {
            ValType::I32 => match i32::try_from(arg) {
                Ok(v) => wasm_args.push(Val::I32(v)),
                Err(_) => return reject(format!("argument {arg} overflows i32")),
            },
            ValType::I64 => wasm_args.push(Val::I64(arg)),
            other => {
                return reject(format!(
                    "unsupported parameter type '{}' (expected i32 or i64)",
                    val_type_name(*other)
                ))
            }
        }
    }
    let mut results = Vec::with_capacity(ty.results().len());
    for rt in ty.results() {
        match rt {
            ValType::I32 => results.push(Val::I32(0)),
            ValType::I64 => results.push(Val::I64(0)),
            other => {
                return reject(format!(
                    "unsupported result type '{}' (expected i32 or i64)",
                    val_type_name(*other)
                ))
            }
        }
    }

    let call_res = func.call(&mut store, &wasm_args, &mut results);
    let remaining = store.get_fuel().unwrap_or(0);
    let fuel_consumed = fuel.saturating_sub(remaining);
    let elapsed_us = start.elapsed().as_micros() as u64;

    match call_res {
        Ok(()) => {
            let mut out = Vec::with_capacity(results.len());
            for v in results {
                match v {
                    Val::I32(x) => out.push(x as i64),
                    Val::I64(x) => out.push(x),
                    other => {
                        return reject(format!(
                            "unsupported result value '{other:?}' (expected i32 or i64)"
                        ))
                    }
                }
            }
            WasmRunRecord {
                id,
                module_id: module_id.to_string(),
                function: function.to_string(),
                args: args.to_vec(),
                status: "ok".into(),
                result: Some(out),
                error_message: None,
                fuel_limit: fuel,
                fuel_consumed,
                memory_pages_limit: pages,
                elapsed_us,
                created_at,
            }
        }
        Err(e) => {
            let msg = e.to_string();
            let is_fuel = msg.to_lowercase().contains("fuel") || remaining == 0;
            WasmRunRecord {
                id,
                module_id: module_id.to_string(),
                function: function.to_string(),
                args: args.to_vec(),
                status: if is_fuel { "out_of_fuel" } else { "trapped" }.into(),
                result: None,
                error_message: Some(if is_fuel {
                    format!("Execution halted: fuel budget ({fuel}) exhausted.")
                } else {
                    format!("Actor trapped safely: {msg}")
                }),
                fuel_limit: fuel,
                fuel_consumed,
                memory_pages_limit: pages,
                elapsed_us,
                created_at,
            }
        }
    }
}

/// Return the 4 real built-in WebAssembly modules compiled from WAT.
pub fn builtin_modules() -> Vec<(WasmModuleInfo, Vec<u8>)> {
    let specs = [
        (
            "octo-math",
            "Octo Math Kernel",
            "Iterative Fibonacci, Euclidean GCD, and 2D integer dot product with zero host imports.",
            r#"(module
              (memory 1 2)
              (func (export "fibonacci") (param $n i32) (result i64)
                (local $a i64) (local $b i64) (local $tmp i64) (local $i i32)
                (if (i32.le_s (local.get $n) (i32.const 0)) (then (return (i64.const 0))))
                (if (i32.gt_s (local.get $n) (i32.const 92)) (then (unreachable)))
                (local.set $a (i64.const 0))
                (local.set $b (i64.const 1))
                (local.set $i (i32.const 1))
                (block $done
                  (loop $lp
                    (br_if $done (i32.ge_s (local.get $i) (local.get $n)))
                    (local.set $tmp (i64.add (local.get $a) (local.get $b)))
                    (local.set $a (local.get $b))
                    (local.set $b (local.get $tmp))
                    (local.set $i (i32.add (local.get $i) (i32.const 1)))
                    (br $lp)))
                (local.get $b))
              (func (export "gcd") (param $a i32) (param $b i32) (result i32)
                (local $t i32)
                (if (i32.lt_s (local.get $a) (i32.const 0))
                  (then (local.set $a (i32.sub (i32.const 0) (local.get $a)))))
                (if (i32.lt_s (local.get $b) (i32.const 0))
                  (then (local.set $b (i32.sub (i32.const 0) (local.get $b)))))
                (block $done
                  (loop $lp
                    (br_if $done (i32.eqz (local.get $b)))
                    (local.set $t (i32.rem_u (local.get $a) (local.get $b)))
                    (local.set $a (local.get $b))
                    (local.set $b (local.get $t))
                    (br $lp)))
                ;; A result of 2^31 (both inputs 0 or i32::MIN, at least one i32::MIN) does not
                ;; fit in i32: trap instead of returning a negative number.
                (if (i32.lt_s (local.get $a) (i32.const 0)) (then (unreachable)))
                (local.get $a))
              (func (export "dot_i32") (param $a i32) (param $b i32) (param $c i32) (param $d i32) (result i32)
                (i32.add (i32.mul (local.get $a) (local.get $c))
                         (i32.mul (local.get $b) (local.get $d))))
            )"#,
        ),
        (
            "octo-score",
            "Route Score Kernel",
            "Deterministic basis-point arm scorer: 45% trust + 35% speed + 20% cost efficiency (0..10000).",
            r#"(module
              (func (export "route_score") (param $trust i32) (param $speed i32) (param $cost i32) (result i32)
                (if (i32.lt_s (local.get $trust) (i32.const 0))
                  (then (local.set $trust (i32.const 0))))
                (if (i32.gt_s (local.get $trust) (i32.const 10000))
                  (then (local.set $trust (i32.const 10000))))
                (if (i32.lt_s (local.get $speed) (i32.const 0))
                  (then (local.set $speed (i32.const 0))))
                (if (i32.gt_s (local.get $speed) (i32.const 10000))
                  (then (local.set $speed (i32.const 10000))))
                (if (i32.lt_s (local.get $cost) (i32.const 0))
                  (then (local.set $cost (i32.const 0))))
                (if (i32.gt_s (local.get $cost) (i32.const 10000))
                  (then (local.set $cost (i32.const 10000))))
                (i32.div_s
                  (i32.add
                    (i32.add
                      (i32.mul (local.get $trust) (i32.const 45))
                      (i32.mul (local.get $speed) (i32.const 35)))
                    (i32.mul (local.get $cost) (i32.const 20)))
                  (i32.const 100)))
            )"#,
        ),
        (
            "octo-hash",
            "FNV-1a & Mix32 Kernel",
            "Lightweight integer mixing and FNV-1a streaming byte step for edge sensor framing.",
            r#"(module
              (func (export "fnv1a_step") (param $state i32) (param $byte i32) (result i32)
                (i32.mul
                  (i32.xor (local.get $state) (i32.and (local.get $byte) (i32.const 255)))
                  (i32.const 16777619)))
              (func (export "mix32") (param $x i32) (result i32)
                (local.set $x (i32.xor (local.get $x) (i32.shr_u (local.get $x) (i32.const 16))))
                (local.set $x (i32.mul (local.get $x) (i32.const 0x7feb352d)))
                (local.set $x (i32.xor (local.get $x) (i32.shr_u (local.get $x) (i32.const 15))))
                (local.get $x))
            )"#,
        ),
        (
            "octo-spin-guard",
            "Fuel-Guard Containment Test",
            "Intentional infinite loop used to prove fuel metering stops runaway actors without blocking the host.",
            r#"(module
              (func (export "infinite_loop") (param $n i32) (result i32)
                (loop $forever
                  (local.set $n (i32.add (local.get $n) (i32.const 1)))
                  (br $forever))
                (local.get $n))
            )"#,
        ),
    ];

    let ts = "2026-12-15T00:00:00Z".to_string();
    specs
        .into_iter()
        .map(|(id, name, desc, wat_src)| {
            let bytes = wat::parse_str(wat_src).expect("valid built-in WAT");
            let exports = inspect_wasm(&bytes).expect("valid built-in Wasm");
            let info = WasmModuleInfo {
                id: id.into(),
                name: name.into(),
                description: desc.into(),
                builtin: true,
                size_bytes: bytes.len(),
                blake3: blake3_hex(&bytes),
                exports,
                created_at: ts.clone(),
            };
            (info, bytes)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builtins_execute_and_spin_guard_traps_on_fuel() {
        let mods = builtin_modules();
        assert_eq!(mods.len(), 4);

        let math = &mods[0].1;
        let r = execute_wasm("octo-math", math, "fibonacci", &[20], 50_000, 4);
        assert_eq!(r.status, "ok");
        assert_eq!(r.result, Some(vec![6765]));
        assert!(r.fuel_consumed > 0 && r.fuel_consumed < 50_000);

        let g = execute_wasm("octo-math", math, "gcd", &[48, 18], 10_000, 2);
        assert_eq!(g.result, Some(vec![6]));

        let d = execute_wasm("octo-math", math, "dot_i32", &[3, 4, 5, 6], 10_000, 2);
        assert_eq!(d.result, Some(vec![39]));

        let score = execute_wasm(
            "octo-score",
            &mods[1].1,
            "route_score",
            &[9000, 8000, 7000],
            10_000,
            1,
        );
        assert_eq!(score.result, Some(vec![8250]));

        let h = execute_wasm("octo-hash", &mods[2].1, "mix32", &[42], 10_000, 1);
        assert_eq!(h.status, "ok");

        let spin = execute_wasm(
            "octo-spin-guard",
            &mods[3].1,
            "infinite_loop",
            &[0],
            5_000,
            1,
        );
        assert_eq!(spin.status, "out_of_fuel");
        assert!(spin.result.is_none());
    }

    #[test]
    fn rejects_imports_bad_magic_oversized_and_excess_memory() {
        assert!(inspect_wasm(b"not wasm").is_err());
        assert!(inspect_wasm(&vec![0u8; MAX_WASM_BYTES + 1]).is_err());

        let with_import =
            wat::parse_str(r#"(module (import "env" "read_file" (func)) (func (export "run")))"#)
                .unwrap();
        assert!(matches!(
            inspect_wasm(&with_import),
            Err(SandboxError::ForbiddenImport(_))
        ));

        let big_mem = wat::parse_str(
            r#"(module (memory 100) (func (export "run") (result i32) (i32.const 1)))"#,
        )
        .unwrap();
        let r = execute_wasm("big", &big_mem, "run", &[], 10_000, 2);
        assert_eq!(r.status, "trapped");

        let math = &builtin_modules()[0].1;
        assert_eq!(
            execute_wasm("octo-math", math, "missing", &[], 1000, 1).status,
            "rejected"
        );
        assert_eq!(
            execute_wasm("octo-math", math, "gcd", &[1], 1000, 1).status,
            "rejected"
        );
        assert_eq!(
            execute_wasm("octo-math", math, "gcd", &[i64::MAX, 1], 1000, 1).status,
            "rejected"
        );
    }

    #[test]
    fn rejects_unsupported_results_and_guards_builtin_edge_cases() {
        let mods = builtin_modules();
        let math = &mods[0].1;

        // gcd handles i32::MIN safely without signed-rem trap or negative result.
        let g_min = execute_wasm("octo-math", math, "gcd", &[i32::MIN as i64, 12], 10_000, 2);
        assert_eq!(g_min.status, "ok");
        assert_eq!(g_min.result, Some(vec![4]));

        let g_min_neg = execute_wasm("octo-math", math, "gcd", &[i32::MIN as i64, -1], 10_000, 2);
        assert_eq!(g_min_neg.status, "ok");
        assert_eq!(g_min_neg.result, Some(vec![1]));

        // fibonacci accepts n=92 and traps on n > 92 instead of wrapping i64.
        let fib92 = execute_wasm("octo-math", math, "fibonacci", &[92], 50_000, 2);
        assert_eq!(fib92.status, "ok");
        assert_eq!(fib92.result, Some(vec![7_540_113_804_746_346_429]));

        let fib93 = execute_wasm("octo-math", math, "fibonacci", &[93], 50_000, 2);
        assert_eq!(fib93.status, "trapped");
        assert!(fib93.result.is_none());

        // route_score clamps out-of-range inputs to 0..=10000.
        let score_hi = execute_wasm(
            "octo-score",
            &mods[1].1,
            "route_score",
            &[99_999, 99_999, 99_999],
            10_000,
            1,
        );
        assert_eq!(score_hi.status, "ok");
        assert_eq!(score_hi.result, Some(vec![10_000]));

        let score_lo = execute_wasm(
            "octo-score",
            &mods[1].1,
            "route_score",
            &[-500, -100, -1],
            10_000,
            1,
        );
        assert_eq!(score_lo.status, "ok");
        assert_eq!(score_lo.result, Some(vec![0]));

        // Unsupported result types (f32, f64, funcref, externref) are rejected rather than truncated.
        let f64_mod =
            wat::parse_str(r#"(module (func (export "pi") (result f64) (f64.const 3.14159)))"#)
                .unwrap();
        let r_f64 = execute_wasm("f64", &f64_mod, "pi", &[], 10_000, 1);
        assert_eq!(r_f64.status, "rejected");
        assert!(r_f64.result.is_none());

        let f32_mod =
            wat::parse_str(r#"(module (func (export "half") (result f32) (f32.const 0.5)))"#)
                .unwrap();
        let r_f32 = execute_wasm("f32", &f32_mod, "half", &[], 10_000, 1);
        assert_eq!(r_f32.status, "rejected");

        let ref_mod =
            wat::parse_str(r#"(module (func (export "nil") (result funcref) (ref.null func)))"#)
                .unwrap();
        let r_ref = execute_wasm("ref", &ref_mod, "nil", &[], 10_000, 1);
        assert_eq!(r_ref.status, "rejected");

        // EnforcedLimits::strict rejects modules exceeding max_globals (1000).
        let mut globals_wat = String::from("(module ");
        for _ in 0..1005 {
            globals_wat.push_str("(global i32 (i32.const 0)) ");
        }
        globals_wat.push_str("(func (export \"ok\") (result i32) (i32.const 1)))");
        let too_many_globals = wat::parse_str(&globals_wat).unwrap();
        assert!(inspect_wasm(&too_many_globals).is_err());

        // Start-function fuel exhaustion classifies as out_of_fuel.
        let spin_start = wat::parse_str(
            r#"(module
              (func $boot (loop $l (br $l)))
              (start $boot)
              (func (export "ok") (result i32) (i32.const 1)))"#,
        )
        .unwrap();
        let r_start = execute_wasm("spin-start", &spin_start, "ok", &[], 200, 1);
        assert_eq!(r_start.status, "out_of_fuel");
    }

    #[test]
    fn gcd_traps_when_the_result_does_not_fit_in_i32() {
        let mods = builtin_modules();
        let math = &mods[0].1;
        let min = i32::MIN as i64;

        // gcd(i32::MIN, 0) is 2^31, one more than i32::MAX. It must not come back negative.
        for (a, b) in [(min, 0), (0, min), (min, min)] {
            let r = execute_wasm("octo-math", math, "gcd", &[a, b], 10_000, 2);
            assert_eq!(r.status, "trapped", "gcd({a}, {b}) returned {:?}", r.result);
            assert!(r.result.is_none());
        }

        // Every representable result is unchanged and never negative.
        for (a, b, want) in [
            (min, 12, 4),
            (12, min, 4),
            (min, -1, 1),
            (min, 1 << 30, 1 << 30),
            (-48, 18, 6),
            (48, -18, 6),
            (0, 0, 0),
            (0, 7, 7),
            (i32::MAX as i64, i32::MAX as i64, i32::MAX as i64),
        ] {
            let r = execute_wasm("octo-math", math, "gcd", &[a, b], 10_000, 2);
            assert_eq!(r.status, "ok", "gcd({a}, {b})");
            assert_eq!(r.result, Some(vec![want]), "gcd({a}, {b})");
        }
    }

    #[test]
    fn validate_wasm_limits_and_clamping_behavior() {
        assert!(validate_wasm_limits(MIN_FUEL_LIMIT, MIN_MEMORY_PAGES).is_ok());
        assert!(validate_wasm_limits(MAX_FUEL_LIMIT, MAX_MEMORY_PAGES).is_ok());
        assert!(validate_wasm_limits(MIN_FUEL_LIMIT - 1, 1).is_err());
        assert!(validate_wasm_limits(MAX_FUEL_LIMIT + 1, 1).is_err());
        assert!(validate_wasm_limits(1_000, 0).is_err());
        assert!(validate_wasm_limits(1_000, MAX_MEMORY_PAGES + 1).is_err());

        // execute_wasm records the clamped limits when given out-of-range values.
        let mods = builtin_modules();
        let math = &mods[0].1;
        let low = execute_wasm("octo-math", math, "gcd", &[12, 8], 1, 0);
        assert_eq!(low.fuel_limit, MIN_FUEL_LIMIT);
        assert_eq!(low.memory_pages_limit, MIN_MEMORY_PAGES);
        let high = execute_wasm("octo-math", math, "gcd", &[12, 8], u64::MAX, 999);
        assert_eq!(high.fuel_limit, MAX_FUEL_LIMIT);
        assert_eq!(high.memory_pages_limit, MAX_MEMORY_PAGES);
    }
}
