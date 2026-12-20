//! From a program to machine code in executable memory.

use std::panic::{self, AssertUnwindSafe};
use std::sync::OnceLock;

use cranelift_codegen::control::ControlPlane;
use cranelift_codegen::ir::Function;
use cranelift_codegen::isa::OwnedTargetIsa;
use cranelift_codegen::settings::{self, Configurable};
use cranelift_codegen::Context;
use pcre2_oxide::raw::internal::{FirstUnits, NativeCode, Program};
use pcre2_oxide::raw::memory::Memory;
use pcre2_oxide::raw::Code;

use crate::call::JitCode;
use crate::emit::{self, Newline};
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

/// Compiles one function into executable memory. The code calls nothing
/// by name, so it has no relocations. Cranelift panics on some invalid IR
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

/// Gives `code` the native code of `program`. A program with an
/// instruction that the emitter does not cover stays on the interpreter.
#[allow(unsafe_code)]
pub(crate) fn compile<M: Memory>(code: &Code<u8, M>, program: &Program) -> Result<(), JitError> {
    let isa = isa().ok_or(JitError::Unsupported)?;
    let convention = u32::from(code.real_code().header.newline_convention);
    let newline = Newline::of_convention(convention).ok_or(JitError::Unsupported)?;
    let tables = &code.real_code().tables[..];
    let (func, second) = match emit::second(isa, program, newline, tables) {
        Some(two) => (two.func, Some(two.needs)),
        None => {
            let func = emit::function(isa, program, newline).ok_or(JitError::Unsupported)?;
            (func, None)
        }
    };
    let mem = assemble(isa, func)?;
    let mut maps = program.classes().to_vec();
    if let FirstUnits::Map(map) = program.first() {
        maps.push(map);
    }
    maps.extend_from_slice(program.runs().0);
    // SAFETY: the emitter made the code from `program`. Its classes, the
    // map of the first code units and those of the runs after them are the
    // maps of the code.
    let native = unsafe { JitCode::new(mem, maps.into(), second) };
    // Another thread may have given the pattern its code first, which is
    // as good as this one.
    code.set_native(NativeCode::new(program, Box::new(native)));
    Ok(())
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use cranelift_codegen::ir::{types, AbiParam, InstBuilder, Signature, UserFuncName};
    use cranelift_frontend::{FunctionBuilder, FunctionBuilderContext};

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
