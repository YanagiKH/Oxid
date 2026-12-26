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
