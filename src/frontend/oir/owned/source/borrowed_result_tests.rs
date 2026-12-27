//! Source correspondence and admission for returned references.
use super::super::*;
use super::{association, budget, copy_record_tests::with_typed, lower};

const SHARED: &str = "struct P{x:i32}struct Pair{left:P,right:P}\
    fn first(p:&Pair)->&P{return &p.left;}\
    fn main()->i32{let pair=Pair{left:P{x:42},right:P{x:7}};let a=first(&pair);return a.x;}";
const EXCLUSIVE: &str = "struct P{x:i32}struct Pair{left:P,right:P}\
    fn last_mut(p:&mut Pair)->&mut P{return &mut p.right;}\
    fn main()->i32{let mut pair=Pair{left:P{x:22},right:P{x:0}};\
    let a=last_mut(&mut pair);a.x=20;return a.x+pair.left.x;}";

#[test]
fn borrowed_result_binds_the_original_declaration_path_even_for_identical_field_types() {
    with_typed(SHARED, |typed, map| {
        let changed = || {
            let mut raw = lower::lower(typed).unwrap();
            let f = &mut raw.functions[typed.entry().unwrap().0];
            let [loan] = f.loans.as_mut_slice() else {
                panic!("expected one returned loan")
            };
            assert_eq!(loan.region, LoanRegion::Local);
            assert_eq!(loan.kind, BorrowKind::Shared);
            assert_eq!(loan.projection.len(), 1);
            assert_eq!(loan.projection[0].index, 0);
            loan.projection[0].index = 1;
            raw
        };
        // The other field alone passes raw typing and ownership verification.
        // Its identity does not match the field selected in the function body.
        let witness = verified::verify_owned(changed(), map).unwrap();
        assert_eq!(
            execute::run(&witness, typed.entry()).unwrap(),
            Scalar::I32(7)
        );
        assert!(association::associate(changed(), typed).is_err());
        for mutation in 0..4 {
            let mut raw = lower::lower(typed).unwrap();
            let f = &mut raw.functions[typed.entry().unwrap().0];
            let span = f.span;
            let loan = &mut f.loans[0];
            match mutation {
                0 => loan.kind = BorrowKind::Exclusive,
                1 => loan.span = span,
                2 => loan.projection.clear(),
                3 => loan.authority = AccessBase::Owner(OwnerPlaceId(usize::MAX)),
                _ => unreachable!(),
            }
            assert!(
                association::associate(raw, typed).is_err(),
                "mutation={mutation}"
            );
        }
    });
}

#[test]
fn borrowed_result_acquires_in_the_caller_and_preserves_exact_admission() {
    for text in [SHARED, EXCLUSIVE] {
        with_typed(text, |typed, _| {
            let usage = budget::preflight(typed, budget::Limits::DEFAULT).unwrap();
            let raw = lower::lower_with_limits(
                typed,
                budget::Limits {
                    raw_bytes: usage.raw_bytes,
                },
            )
            .unwrap();
            assert!(raw.functions[typed.entry().unwrap().0].calls.is_empty());
            assert_eq!(
                super::super::budget::preflight(&raw, super::super::budget::Limits::DEFAULT)
                    .unwrap(),
                usage.analysis
            );
            let witness =
                verified::verify_associated(association::associate(raw, typed).unwrap()).unwrap();
            assert_eq!(
                execute::run(&witness, typed.entry()).unwrap(),
                Scalar::I32(42)
            );
            assert!(lower::lower_with_limits(
                typed,
                budget::Limits {
                    raw_bytes: usage.raw_bytes - 1
                }
            )
            .is_err());
        });
    }
}
