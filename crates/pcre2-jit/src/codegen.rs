//! From a program to machine code in executable memory.

use std::panic::{self, AssertUnwindSafe};
use std::sync::OnceLock;

use cranelift_codegen::control::ControlPlane;
use cranelift_codegen::ir::types::I64;
use cranelift_codegen::ir::{
    AbiParam, Function, InstBuilder, MemFlagsData, Signature, UserFuncName,
};
use cranelift_codegen::isa::{CallConv, OwnedTargetIsa};
use cranelift_codegen::settings::{self, Configurable};
use cranelift_codegen::Context;
use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext};
use pcre2_oxide::raw::internal::{FirstUnits, NativeCode, Program, RealCode};

use crate::call::{has_long, same_char, JitCode};
use crate::emit::{self, Emitted, Newline};
use crate::exec::ExecMemory;
use crate::JitError;

/// The code generator for the host, made once. `None` when Cranelift does
/// not know the host.
pub(crate) fn isa() -> Option<&'static OwnedTargetIsa> {
    static ISA: OnceLock<Option<OwnedTargetIsa>> = OnceLock::new();
    ISA.get_or_init(|| {
        let mut flags = settings::builder();
        // The optimizer gave code of the same speed and took 30 to 40
        // percent longer to compile.
        flags.set("opt_level", "none").ok()?;
        // The verifier checks the IR of each function, which debug builds
        // pay for.
        let verify = if cfg!(debug_assertions) {
            "true"
        } else {
            "false"
        };
        flags.set("enable_verifier", verify).ok()?;
        cranelift_native::builder()
            .ok()?
            .finish(settings::Flags::new(flags))
            .ok()
    })
    .as_ref()
}

/// Compiles one function into executable memory. The code calls Rust
/// only by address, so it has no relocations. Cranelift panics on some invalid IR
/// in place of an error, and a bug of the emitter must leave the pattern
/// on the interpreter, so a panic becomes an error. A build with
/// `panic = "abort"` ends the process there.
pub(crate) fn assemble(isa: &OwnedTargetIsa, func: Function) -> Result<ExecMemory, JitError> {
    let compiled = panic::catch_unwind(AssertUnwindSafe(|| {
        let mut ctx = Context::for_function(func);
        let code = ctx
            .compile(&**isa, &mut ControlPlane::default())
            .map_err(|e| JitError::Codegen(format!("{:?}", e.inner)))?;
        if !code.buffer.relocs().is_empty() {
            return Err(JitError::Codegen("the code has relocations".into()));
        }
        Ok(code.code_buffer().to_vec())
    }));
    let bytes = compiled.map_err(|_| JitError::Codegen("Cranelift panicked".into()))??;
    ExecMemory::new(&bytes).ok_or(JitError::Memory)
}

/// The address of a `caller()` of `has_long()`.
pub(crate) fn asker() -> Option<i64> {
    static ASKER: OnceLock<Option<ExecMemory>> = OnceLock::new();
    caller(&ASKER, has_long as *const () as usize)
}

/// The address of a `caller()` of `same_char()`.
pub(crate) fn comparer() -> Option<i64> {
    static COMPARER: OnceLock<Option<ExecMemory>> = OnceLock::new();
    caller(&COMPARER, same_char as *const () as usize)
}

/// The address of a function that calls `callee` with its first three
/// arguments and writes the answer to the fourth one. It keeps every
/// register, so a loop that rarely comes to a long character pays nothing
/// for the call in it.
fn caller(place: &'static OnceLock<Option<ExecMemory>>, callee: usize) -> Option<i64> {
    let code = place.get_or_init(|| {
        let isa = isa()?;
        let mut sig = Signature::new(CallConv::PreserveAll);
        sig.params.extend([AbiParam::new(I64); 4]);
        let mut func = Function::with_name_signature(UserFuncName::default(), sig);
        let mut fctx = FunctionBuilderContext::new();
        let mut b = FunctionBuilder::new(&mut func, &mut fctx);
        let entry = b.create_block();
        b.append_block_params_for_function_params(entry);
        b.switch_to_block(entry);
        let mut sig = Signature::new(isa.default_call_conv());
        sig.params.extend([AbiParam::new(I64); 3]);
        sig.returns.push(AbiParam::new(I64));
        let sig = b.import_signature(sig);
        let callee = b.ins().iconst(I64, callee as i64);
        let args = b.block_params(entry).to_vec();
        let call = b.ins().call_indirect(sig, callee, &args[..3]);
        let len = b.inst_results(call)[0];
        b.ins().store(MemFlagsData::trusted(), len, args[3], 0);
        b.ins().return_(&[]);
        b.seal_all_blocks();
        b.finalize(isa.frontend_config());
        assemble(isa, func).ok()
    });
    code.as_ref()
        .map(|code| code.addr().expose_provenance() as i64)
}

/// The function of `program` before Cranelift compiles it. A program that
/// the emitter does not cover stays on the interpreter.
fn emitted(
    isa: &OwnedTargetIsa,
    re: RealCode<'_, u8>,
    program: &Program,
) -> Result<Emitted, JitError> {
    let convention = u32::from(re.header.newline_convention);
    let newline = Newline::of_convention(convention).ok_or(JitError::Unsupported)?;
    // The code runs only on the direct way, where it can turn back to the
    // interpreter.
    if !program.takes_direct_way(re) {
        return Err(JitError::Unsupported);
    }
    let make = || emit::function(isa, program, newline, &re.tables[..]);
    panic::catch_unwind(AssertUnwindSafe(make))
        .map_err(|_| JitError::Codegen("the emitter panicked".into()))?
        .ok_or(JitError::Unsupported)
}

/// Whether `compile()` has code for `program`, found out without the work
/// of Cranelift.
pub(crate) fn check(re: RealCode<'_, u8>, program: &Program) -> Result<(), JitError> {
    let isa = isa().ok_or(JitError::Unsupported)?;
    emitted(isa, re, program).map(drop)
}

/// The native code of `program`, made from `re`.
#[allow(unsafe_code)]
pub(crate) fn compile(re: RealCode<'_, u8>, program: &Program) -> Result<NativeCode, JitError> {
    let isa = isa().ok_or(JitError::Unsupported)?;
    let Emitted { func, map, needs } = emitted(isa, re, program)?;
    let mem = assemble(isa, func)?;
    let mut maps = program.classes().to_vec();
    if let FirstUnits::Map(map) = program.first() {
        maps.push(map);
    } else if let Some(map) = map {
        maps.push(map);
    }
    // SAFETY: the emitter made the code from `program`. Its classes and the
    // map of the first code units after them are the maps of the code, and
    // the tests are those whose addresses the code has.
    let native =
        unsafe { JitCode::new(mem, maps.into(), program.asks().cloned().collect(), needs) };
    Ok(NativeCode::new(program, Box::new(native)))
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use cranelift_codegen::ir::types;

    /// A function that adds `n` to its argument, as a test of the path to
    /// executable memory.
    pub(crate) fn add(isa: &OwnedTargetIsa, n: i64) -> ExecMemory {
        let mut sig = Signature::new(isa.default_call_conv());
        sig.params.push(AbiParam::new(types::I64));
        sig.returns.push(AbiParam::new(types::I64));
        let mut func = Function::with_name_signature(UserFuncName::default(), sig);
        let mut fctx = FunctionBuilderContext::new();
        let mut b = FunctionBuilder::new(&mut func, &mut fctx);
        let entry = b.create_block();
        b.append_block_params_for_function_params(entry);
        b.switch_to_block(entry);
        let x = b.block_params(entry)[0];
        let sum = b.ins().iadd_imm_s(x, n);
        b.ins().return_(&[sum]);
        b.seal_all_blocks();
        b.finalize(isa.frontend_config());
        assemble(isa, func).unwrap()
    }

    #[test]
    fn the_host_has_a_code_generator() {
        assert!(isa().is_some());
    }

    #[test]
    fn invalid_ir_is_an_error_of_the_code_generator() {
        let isa = isa().unwrap();
        // Cranelift panics on a function with no blocks.
        let mut sig = Signature::new(isa.default_call_conv());
        sig.returns.push(AbiParam::new(types::I64));
        let func = Function::with_name_signature(UserFuncName::default(), sig);
        assert!(matches!(assemble(isa, func), Err(JitError::Codegen(_))));
    }
}
