//! IEEE operations use ordinary LLVM floating-point instructions, without fast math.
use super::*;
fn canonical(out: &mut Emission, name: &str, target: hir::Ty, value: &str) -> String {
    let (integer, bits) = if target == hir::Ty::F32 {
        ("i32", "2143289344")
    } else {
        ("i64", "9221120237041090560")
    };
    // The finite and infinite cases can keep the hardware result. This is
    // only a branch prediction hint. The NaN comparison and replacement
    // remain required even in optimized code.
    let float = ty(target);
    writeln!(out, "  %{name}_nan = fcmp uno {float} {value}, {value}").unwrap();
    writeln!(
        out,
        "  %{name}_canonical = bitcast {integer} {bits} to {float}"
    )
    .unwrap();
    writeln!(out, "  %{name}_value = select i1 %{name}_nan, {float} %{name}_canonical, {float} {value}, !prof !{{!\"branch_weights\", i32 1, i32 2000}}").unwrap();
    format!("%{name}_value")
}
// Arithmetic propagates any NaN and normalizes its result. Forward the
// preceding operation's raw SSA value to this arithmetic use alone. Every
// other consumer (including negation and to_bits) still loads the canonical
// slot. LLVM can remove that slot when it has no observers. Keep both
// operations separately rounded and never add contraction or fast-math flags.
pub(super) fn arithmetic_operand(
    out: &mut Emission,
    function: &RawOwnedFunction,
    (block, index): (usize, usize),
    name: &str,
    operand: Operand,
) -> String {
    if out.policy.hosted() && !out.debug && index != 0 {
        let previous = index - 1;
        if let OwnedInstruction::Scalar(Statement::Assign(Assign {
            destination,
            value: Rvalue::FloatArithmetic { .. },
            ..
        })) = &function.blocks[block].statements[previous].kind
        {
            if *destination == operand.local {
                return format!("%f{}_b{block}_i{previous}_raw", function.id.0);
            }
        }
    }
    load_operand(out, function, name, operand)
}

pub(super) fn arithmetic(
    out: &mut Emission,
    name: &str,
    target: hir::Ty,
    operation: hir::ArithmeticOp,
    a: &str,
    b: &str,
) -> String {
    let op = match operation {
        hir::ArithmeticOp::Add => "fadd",
        hir::ArithmeticOp::Subtract => "fsub",
        hir::ArithmeticOp::Multiply => "fmul",
        hir::ArithmeticOp::Divide => "fdiv",
        hir::ArithmeticOp::Remainder => "frem",
    };
    writeln!(out, "  %{name}_raw = {op} {} {a}, {b}", ty(target)).unwrap();
    canonical(out, name, target, &format!("%{name}_raw"))
}
pub(super) fn convert(
    out: &mut Emission,
    name: &str,
    input: hir::Ty,
    target: hir::Ty,
    operation: hir::ConversionOp,
    value: &str,
) -> String {
    if operation == hir::ConversionOp::FloatSqrt {
        let suffix = if input == hir::Ty::F32 { "f32" } else { "f64" };
        writeln!(
            out,
            "  %{name}_raw = call {} @llvm.sqrt.{suffix}({} {value})",
            ty(input),
            ty(input)
        )
        .unwrap();
        return canonical(out, name, target, &format!("%{name}_raw"));
    }
    if input == target {
        return value.to_string();
    }
    let op = match operation {
        hir::ConversionOp::FloatFromBits(_) | hir::ConversionOp::FloatToBits => "bitcast",
        hir::ConversionOp::ToFloat(_) if input.floating() => {
            if target == hir::Ty::F32 {
                "fptrunc"
            } else {
                "fpext"
            }
        }
        hir::ConversionOp::ToFloat(_) => {
            if input.signed_integer() {
                "sitofp"
            } else {
                "uitofp"
            }
        }
        _ => unreachable!("verified float conversion"),
    };
    writeln!(
        out,
        "  %{name}_raw = {op} {} {value} to {}",
        ty(input),
        ty(target)
    )
    .unwrap();
    if input.floating() && target.floating() {
        canonical(out, name, target, &format!("%{name}_raw"))
    } else {
        format!("%{name}_raw")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::frontend::build_config::ExecutionPolicy::{Bounded, Hosted};
    use crate::frontend::oir::owned::source::resource_fixtures::checked_enum_project;

    #[test]
    fn only_adjacent_hosted_arithmetic_can_use_an_unobserved_nan_payload() {
        let checked = checked_enum_project(
            "enum Tag{One}fn combine(x:f64,y:f64,z:f64)->u64{
                let result=x+y*z;return result.to_bits();
             }
             fn main()->u64{return combine(1f64,2f64,3f64);}",
        );
        let module = |policy, debug| {
            native_optimized_module_with_execution(
                &checked.witness,
                Some(checked.entry),
                checked.project.sources(),
                false,
                policy,
                None,
                debug,
            )
            .unwrap()
        };
        for (policy, debug, forwards) in [
            (Hosted, false, true),
            (Hosted, true, false),
            (Bounded, false, false),
        ] {
            let text = module(policy, debug);
            let product = text
                .lines()
                .find(|line| line.contains(" = fmul double "))
                .unwrap()
                .split_whitespace()
                .next()
                .unwrap();
            let sum = text
                .lines()
                .find(|line| line.contains(" = fadd double "))
                .unwrap();
            assert_eq!(sum.ends_with(product), forwards);
            assert_eq!(text.matches(" = fcmp uno double ").count(), 2);
            assert!(!text.contains("fadd fast") && !text.contains("fmul contract"));
        }
    }
}
