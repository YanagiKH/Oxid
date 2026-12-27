//! Checked Copy is explicit nominal authority, independent of source lowering.
use super::super::*;
use super::{association, budget, lower, resolve, typeck};
use crate::frontend::{
    declaration_index::{collect_originals, IndexLimits, SourceOwner, WorkMeter},
    project::{budget::Allocator, ProjectSources},
};

pub(in crate::frontend::oir::owned) const NESTED: &str = "#[derive(Copy)]struct Point{x:i32,y:i32}#[derive(Copy)]struct Holder<T:Copy>{value:T}fn score(p:Point)->i32{return p.x+p.y;}fn from(h:Holder<Point>)->i32{let Holder{value:p}=h;return score(p);}fn identity<T:Copy>(value:T)->T{return value;}fn main()->i32{let p=Point{x:20,y:1};let second=identity(p);let h=Holder::<Point>{value:p};let other=h;return score(p)+score(second)+from(h)+from(other);}";

pub(in crate::frontend::oir::owned) fn with_typed<T>(
    text: &str,
    action: impl FnOnce(&typeck::TypedOwnedProgram<'_>, &SourceMap) -> T,
) -> T {
    let project = ProjectSources::from_u8_index_test_files(&[("main.ox", text)]);
    let work = WorkMeter::default();
    let mut allocator = Allocator::default();
    let index = collect_originals(
        SourceOwner::project(&project),
        IndexLimits::default(),
        &work,
        &mut allocator,
    )
    .unwrap()
    .finish(&work, &mut allocator)
    .unwrap();
    let typed = if resolve::requires_paid_source(&index) {
        resolve::type_enum_source(&index, &work, &mut allocator).unwrap()
    } else {
        typeck::check(resolve::resolve_project(&index, &work).unwrap()).unwrap()
    };
    action(&typed, project.sources())
}

pub(in crate::frontend::oir::owned) fn checked(
    text: &str,
) -> (SourceMap, verified::VerifiedOwnedProgram, hir::DefId) {
    // Retain exactly the parsed map used to establish nominal/source identity.
    let mut sources = SourceMap::new();
    let id = sources.add("checked-copy.ox".into(), text.into());
    let file = sources.get(id);
    let (ast, _) = crate::frontend::parser::parse_typed_counted(
        file,
        crate::frontend::lexer::lex_current_with_allocator(
            file,
            crate::frontend::lexer::MAX_TOKENS,
            &mut Allocator::default(),
        )
        .unwrap(),
        crate::frontend::parser::SourceMode::ProjectCandidate,
        crate::frontend::parser::MAX_NODES,
        &mut Allocator::default(),
        &mut Default::default(),
    )
    .unwrap();
    let owner = SourceOwner::original(
        file,
        &ast,
        crate::frontend::source::SourceView::Map(&sources),
    )
    .unwrap();
    let work = WorkMeter::default();
    let mut allocator = Allocator::default();
    let index = collect_originals(owner, IndexLimits::default(), &work, &mut allocator)
        .unwrap()
        .finish(&work, &mut allocator)
        .unwrap();
    let typed = if resolve::requires_paid_source(&index) {
        resolve::type_enum_source(&index, &work, &mut allocator).unwrap()
    } else {
        typeck::check(resolve::resolve_project(&index, &work).unwrap()).unwrap()
    };
    let entry = typed.entry().unwrap();
    let witness =
        verified::verify_associated(association::lower_and_associate(&typed).unwrap()).unwrap();
    drop(typed);
    drop(index);
    (sources, witness, entry)
}

#[test]
fn checked_copy_records_preserve_sources_through_lets_calls_generics_and_patterns() {
    for (source, expected) in [
        (NESTED, 84),
        ("#[derive(Copy)]struct Empty{}fn accept(value:Empty)->i32{return 21;}fn main()->i32{let x=Empty{};let y=x;return accept(x)+accept(y);}", 42),
        ("#[derive(Copy)]struct P{x:i32}fn read(p:&P,copy:P)->i32{return p.x+copy.x;}fn main()->i32{let p=P{x:21};return read(&p,p);}", 42),
        ("#[derive(Copy)]struct P{x:i32}fn main()->i32{let mut a=P{x:20};let b=a;a.x=22;return a.x+b.x;}", 42),
    ] {
        with_typed(source, |typed, map| {
            let raw = lower::lower(typed).unwrap();
            assert!(raw.records.iter().all(|record| record.is_copy));
            assert!(raw.functions.iter().flat_map(|f| &f.blocks).flat_map(|b| &b.statements)
                .any(|s| matches!(s.kind, OwnedInstruction::CopyInitialize { .. })));
            let witness = verified::verify_associated(association::associate(raw, typed).unwrap()).unwrap();
            assert_eq!(execute::run(&witness, typed.entry()).unwrap(), Scalar::I32(expected));
            let checked = super::program::check_typed(typed).unwrap();
            assert_eq!(checked.run(typed.entry(), map).unwrap(), Scalar::I32(expected));
        });
    }
}

fn source_error(text: &str) -> Vec<Diagnostic> {
    let project = ProjectSources::from_u8_index_test_files(&[("main.ox", text)]);
    let work = WorkMeter::default();
    let mut allocator = Allocator::default();
    let index = match collect_originals(
        SourceOwner::project(&project),
        IndexLimits::default(),
        &work,
        &mut allocator,
    )
    .unwrap()
    .finish(&work, &mut allocator)
    {
        Ok(index) => index,
        Err(errors) => return errors,
    };
    let typed = if resolve::requires_paid_source(&index) {
        resolve::type_enum_source(&index, &work, &mut allocator)
    } else {
        resolve::resolve_project(&index, &work).and_then(typeck::check)
    };
    match typed {
        Err(errors) => errors,
        Ok(typed) => match super::program::check_typed(&typed) {
            Err(errors) => errors,
            Ok(_) => panic!("expected source refusal: {text}"),
        },
    }
}

#[test]
fn checked_copy_rejects_affine_fields_cycles_and_borrow_conflicts() {
    for source in [
        "struct P{x:i32}#[derive(Copy)]struct Outer{value:P}fn main()->i32{return 0;}",
        "#[derive(Copy)]struct P{value:[i32;1]}fn main()->i32{return 0;}",
        "enum E{None}#[derive(Copy)]struct P{value:E}fn main()->i32{return 0;}",
        "use alloc::bytes::ByteBuf;#[derive(Copy)]struct P{value:ByteBuf}fn main()->i32{return 0;}",
        "use std::fs::File;#[derive(Copy)]struct P{value:File}fn main()->i32{return 0;}",
        "use alloc::vec::Vec;#[derive(Copy)]struct P{value:Vec<i32>}fn main()->i32{return 0;}",
        "#[derive(Copy)]struct P{value:P}fn main()->i32{return 0;}",
        "#[derive(Copy)]struct A{value:B}#[derive(Copy)]struct B{value:A}fn main()->i32{return 0;}",
        "#[derive(Copy)]struct Holder<T>{value:T}fn main()->i32{return 0;}",
        "struct P{x:i32}fn use_value(p:P)->i32{return p.x;}fn main()->i32{let p=P{x:21};return use_value(p)+use_value(p);}",
        "#[derive(Copy)]struct P{x:i32}fn read(p:&mut P,value:P)->i32{return value.x;}fn main()->i32{let mut p=P{x:21};return read(&mut p,p);}",
    ] {
        let errors = source_error(source);
        assert!(!errors.is_empty(), "{source}");
        assert!(errors.iter().all(|e| e.code != "E0500"), "{source}: {errors:?}");
    }
}

#[test]
fn checked_copy_fields_work_in_generic_bodies_and_concrete_substitutions() {
    let known = "#[derive(Copy)]struct P{x:i32}struct H{p:P}fn hidden<T:Copy>(h:H)->P{return h.p;}";
    let generic = "#[derive(Copy)]struct Holder<T:Copy>{value:T}fn read<T:Copy>(h:Holder<T>)->T{return h.value;}";
    let scalar = "#[derive(Copy)]struct Holder<T:Copy>{value:i32}fn read<T:Copy>(h:Holder<T>)->i32{return h.value;}";
    for (definition, main) in [
        (known, "fn main()->i32{let p=hidden::<i32>(H{p:P{x:42}});return p.x;}"),
        (generic, "fn main()->i32{return read::<i32>(Holder::<i32>{value:42});}"),
        (scalar, "fn main()->i32{return read::<i32>(Holder::<i32>{value:42});}"),
        (generic, "#[derive(Copy)]struct P{x:i32}fn main()->i32{let p=read::<P>(Holder::<P>{value:P{x:42}});return p.x;}"),
    ] {
        for (entry, expected) in [("fn main()->i32{return 0;}", 0), (main, 42)] {
            let source = format!("{definition}{entry}");
            with_typed(&source, |typed, map| {
                let raw = lower::lower(typed).unwrap();
                let witness = verified::verify_associated(
                    association::associate(raw, typed).unwrap()).unwrap();
                assert_eq!(execute::run(&witness, typed.entry()).unwrap(),
                    Scalar::I32(expected), "{source}");
                let checked = super::program::check_typed(typed).unwrap();
                assert_eq!(checked.run(typed.entry(), map).unwrap(), Scalar::I32(expected));
            });
        }
    }
}

#[test]
fn checked_copy_fields_reject_unavailable_and_borrowed_sources() {
    for main in [
        "fn main()->i32{return 0;}",
        "fn main()->i32{let p=hidden::<i32>(H{p:P{x:42}});return p.x;}",
    ] {
        let source = format!(
            "struct P{{x:i32}}struct H{{p:P}}fn hidden<T:Copy>(h:H)->P{{let old=h.p;return h.p;}}{main}"
        );
        let errors = source_error(&source);
        assert_eq!(errors[0].code, "E0300", "{source}: {errors:?}");
        assert_eq!(
            errors[0].message,
            "use of a moved value in generic function"
        );
    }
    for (source, code) in [
        ("struct P{x:i32}struct H{p:P}fn read(h:&H)->P{return h.p;}fn main()->i32{return 0;}", "E0305"),
        ("use alloc::bytes::ByteBuf;struct H{b:ByteBuf}fn read(h:&H)->ByteBuf{return h.b;}fn main()->i32{return 0;}", "E0305"),
        ("use std::fs::File;struct H{f:File}fn read(h:&H)->File{return h.f;}fn main()->i32{return 0;}", "E0305"),
        ("#[derive(Copy)]struct P{x:i32}struct H{p:P}fn main()->i32{let h=H{p:P{x:1}};let moved=h;let p=h.p;return p.x;}", "E0310"),
        ("#[derive(Copy)]struct P{x:i32}struct H{p:P}fn main()->i32{let mut h=H{p:P{x:1}};let held=&mut h.p;let p=h.p;return p.x+held.x;}", "E0311"),
        ("struct P{x:i32}struct H{p:P}fn set(h:&mut H,p:P)->(){h.p=p;h.p=p;return;}fn main()->i32{return 0;}", "E0310"),
        ("#[derive(Copy)]struct P{x:i32}struct H{p:P}fn main()->i32{let h=H{p:P{x:1}};h.p=P{x:2};return h.p.x;}", "E0300"),
        ("#[derive(Copy)]struct P{x:i32}struct H{p:P}fn main()->i32{let mut h=H{p:P{x:1}};let held=&h.p;h.p=P{x:2};return held.x;}", "E0311"),
        ("#[derive(Copy)]struct P{x:i32}struct H{p:P}fn main()->i32{let mut h=H{p:P{x:1}};let moved=h;h.p=P{x:2};return moved.p.x;}", "E0310"),
    ] {
        let errors = source_error(source);
        assert_eq!(errors[0].code, code, "{source}: {errors:?}");
    }
}

const COPY_FIELD: &str = concat!(
    "#[derive(Copy)]struct P{x:i32}#[derive(Copy)]struct Q{x:i32}",
    "struct H{p:P,q:Q,n:i32}fn main()->i32{let mut h=H{p:P{x:20},q:Q{x:7},n:42};",
    "let p=h.p;h.p=P{x:22};return p.x+h.p.x;}"
);

#[test]
fn checked_copy_field_verifier_requires_exact_record_path_and_fresh_destination() {
    with_typed(COPY_FIELD, |typed, map| {
        let raw = lower::lower(typed).unwrap();
        let verified = verified::verify_owned(raw, map).unwrap();
        assert_eq!(
            execute::run(&verified, typed.entry()).unwrap(),
            Scalar::I32(42)
        );
        for mutation in 0..9 {
            let mut raw = lower::lower(typed).unwrap();
            let f = &mut raw.functions[0];
            let stmt = f
                .blocks
                .iter_mut()
                .flat_map(|b| &mut b.statements)
                .find(|s| matches!(s.kind, OwnedInstruction::CopyFieldInitialize { .. }))
                .unwrap();
            let OwnedInstruction::CopyFieldInitialize {
                base,
                destination,
                path,
            } = &mut stmt.kind
            else {
                unreachable!()
            };
            match mutation {
                0 => raw.records[0].is_copy = false,
                1 => path.clear(),
                2 => path[0].index = 1,
                3 => path[0].index = 2,
                4 => path[0].index = usize::MAX,
                5 => path[0].record = RecordId(0),
                6 => *base = AccessBase::Owner(*destination),
                7 => *base = AccessBase::Owner(OwnerPlaceId(usize::MAX)),
                8 => f.owners[destination.0].kind = OwnerKind::Local { mutable: false },
                _ => unreachable!(),
            }
            assert!(
                verified::verify_owned(raw, map).is_err(),
                "mutation={mutation}"
            );
        }
    });
}

#[test]
fn checked_copy_field_writes_require_matching_type_storage_and_permission() {
    with_typed(COPY_FIELD, |typed, map| {
        for mutation in 0..8 {
            let mut raw = lower::lower(typed).unwrap();
            let f = &mut raw.functions[0];
            let statement = f
                .blocks
                .iter_mut()
                .flat_map(|b| &mut b.statements)
                .find(|s| matches!(s.kind, OwnedInstruction::CopyFieldWrite { .. }))
                .unwrap();
            let OwnedInstruction::CopyFieldWrite { base, source, path } = &mut statement.kind
            else {
                unreachable!()
            };
            let AccessBase::Owner(root) = *base else {
                unreachable!()
            };
            match mutation {
                0 => path.clear(),
                1 => path[0].index = 1,
                2 => path[0].index = 2,
                3 => path[0].index = usize::MAX,
                4 => *base = AccessBase::Owner(*source),
                5 => *source = OwnerPlaceId(usize::MAX),
                6 => f.owners[root.0].kind = OwnerKind::Local { mutable: false },
                7 => *source = root,
                _ => unreachable!(),
            }
            assert!(
                verified::verify_owned(raw, map).is_err(),
                "mutation={mutation}"
            );
        }
    });
}

#[test]
fn checked_copy_records_are_vector_and_slice_elements_with_closed_exclusions() {
    for body in [
        "use alloc::vec::new;fn main()->i32{let v=new::<P>();return 0;}",
        "use alloc::vec::Vec;use alloc::vec::new;fn make<T:Copy>()->Vec<T>{return new::<T>();}fn main()->i32{let v=make::<P>();return 0;}",
        "fn count(values:&[P])->i32{return values.len();}fn main()->i32{return 0;}",
    ] {
        let source = format!("#[derive(Copy)]struct P{{x:i32}}{body}");
        with_typed(&source,|typed,map| {
            let raw = lower::lower(typed).unwrap();
            let witness = verified::verify_associated(association::associate(raw,typed).unwrap()).unwrap();
            assert_eq!(execute::run(&witness,typed.entry()).unwrap(),Scalar::I32(0));
            assert!(super::program::check_typed(typed).unwrap().run(typed.entry(),map).is_ok());
        });
    }
    for source in [
        "use alloc::vec::new;struct P{x:i32}fn main()->i32{let v=new::<P>();return 0;}",
        "use alloc::vec::new;use alloc::bytes::ByteBuf;struct P{x:ByteBuf}fn main()->i32{let v=new::<P>();return 0;}",
        "use alloc::vec::new;enum P{None}fn main()->i32{let v=new::<P>();return 0;}",
        "use alloc::vec::new;use alloc::vec::Vec;fn main()->i32{let v=new::<Vec<i32>>();return 0;}",
        "struct P{x:i32}fn count(values:&[P])->i32{return values.len();}fn main()->i32{return 0;}",
    ] { let errors=source_error(source); assert!(!errors.is_empty(),"{source}"); assert!(errors.iter().all(|error|error.code!="E0500"),"{source}: {errors:?}"); }
}

fn first_copy(raw: &mut RawOwnedProgram) -> &mut OwnedInstruction {
    &mut raw
        .functions
        .iter_mut()
        .flat_map(|f| &mut f.blocks)
        .flat_map(|b| &mut b.statements)
        .find(|s| matches!(s.kind, OwnedInstruction::CopyInitialize { .. }))
        .unwrap()
        .kind
}

#[test]
fn checked_copy_raw_verifier_rejects_wrong_authority_identity_lifetime_and_destination() {
    let source = "#[derive(Copy)]struct P{x:i32}#[derive(Copy)]struct Q{x:i32}fn main()->i32{let p=P{x:21};let q=Q{x:21};let second=p;return p.x+second.x;}";
    with_typed(source, |typed, map| {
        for mutation in 0..6 {
            let mut raw = lower::lower(typed).unwrap();
            match mutation {
                0 => raw.records[0].is_copy = false,
                1 => {
                    let OwnedInstruction::CopyInitialize {
                        destination,
                        source,
                    } = first_copy(&mut raw)
                    else {
                        unreachable!()
                    };
                    *destination = *source;
                }
                2 => {
                    let OwnedInstruction::CopyInitialize { source, .. } = first_copy(&mut raw)
                    else {
                        unreachable!()
                    };
                    source.0 = usize::MAX;
                }
                3 => {
                    let OwnedInstruction::CopyInitialize {
                        destination,
                        source,
                    } = first_copy(&mut raw)
                    else {
                        unreachable!()
                    };
                    std::mem::swap(destination, source);
                }
                4 => {
                    let owner = raw.functions[0]
                        .owners
                        .iter()
                        .position(|owner| {
                            owner.aggregate() == AggregateTy::Record(RecordId(1))
                                && matches!(owner.kind, OwnerKind::Local { .. })
                        })
                        .unwrap();
                    let OwnedInstruction::CopyInitialize { source, .. } = first_copy(&mut raw)
                    else {
                        unreachable!()
                    };
                    *source = OwnerPlaceId(owner);
                }
                5 => {
                    let block = &mut raw.functions[0].blocks[0];
                    let position = block
                        .statements
                        .iter()
                        .position(|statement| {
                            matches!(statement.kind, OwnedInstruction::CopyInitialize { .. })
                        })
                        .unwrap();
                    let statement = &block.statements[position];
                    let OwnedInstruction::CopyInitialize { source, .. } = statement.kind else {
                        unreachable!()
                    };
                    let consume = super::super::consumer_fixtures::instruction(
                        OwnedInstruction::Discard(source),
                        statement.span,
                    );
                    block.statements.insert(position, consume);
                }
                _ => unreachable!(),
            }
            assert!(
                verified::verify_owned(raw, map).is_err(),
                "mutation={mutation}"
            );
        }
        // Removing the source mark is rejected even if every copy is changed
        // back into a raw move that would otherwise be a legal raw program.
        let mut raw = lower::lower(typed).unwrap();
        raw.records[0].is_copy = false;
        assert!(association::associate(raw, typed).is_err());
    });
    with_typed(
        "struct P{x:i32}fn main()->i32{let p=P{x:42};return p.x;}",
        |typed, map| {
            let mut raw = lower::lower(typed).unwrap();
            raw.records[0].is_copy = true;
            // A raw checked declaration can assert its own policy, but cannot
            // acquire the distinct source declaration's authenticated authority.
            assert!(verified::verify_owned(lower::lower(typed).unwrap(), map).is_ok());
            assert!(association::associate(raw, typed).is_err());
        },
    );
}

#[test]
fn checked_copy_lowering_retains_exact_raw_budget_and_refuses_one_short() {
    for text in [NESTED, COPY_FIELD] {
        with_typed(text, |typed, map| {
            let usage = budget::preflight(typed, budget::Limits::DEFAULT).unwrap();
            let raw = lower::lower_with_limits(
                typed,
                budget::Limits {
                    raw_bytes: usage.raw_bytes,
                },
            )
            .unwrap();
            assert_eq!(
                super::super::budget::preflight(&raw, super::super::budget::Limits::DEFAULT)
                    .unwrap(),
                usage.analysis
            );
            verified::verify_owned(raw, map).unwrap();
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

#[test]
fn owned_field_replacement_checks_path_permissions_and_temporary_ownership() {
    let source = "struct P{x:i32}struct Q{x:i32}struct H{p:P,q:Q,n:i32}\
        fn main()->i32{let mut h=H{p:P{x:1},q:Q{x:2},n:3};h.p=P{x:42};return h.p.x;}";
    with_typed(source, |typed, map| {
        let valid = verified::verify_owned(lower::lower(typed).unwrap(), map).unwrap();
        assert_eq!(
            execute::run(&valid, typed.entry()).unwrap(),
            Scalar::I32(42)
        );
        for mutation in 0..11 {
            let mut raw = lower::lower(typed).unwrap();
            let f = &mut raw.functions[0];
            let statement = f
                .blocks
                .iter_mut()
                .flat_map(|b| &mut b.statements)
                .find(|s| matches!(s.kind, OwnedInstruction::ReplaceField { .. }))
                .unwrap();
            let OwnedInstruction::ReplaceField { base, source, path } = &mut statement.kind else {
                unreachable!()
            };
            let AccessBase::Owner(root) = *base else {
                unreachable!()
            };
            match mutation {
                0 => path.clear(),
                1 => path[0].index = 1,
                2 => path[0].index = 2,
                3 => path[0].index = usize::MAX,
                4 => *base = AccessBase::Owner(*source),
                5 => *source = OwnerPlaceId(usize::MAX),
                6 => f.owners[root.0].kind = OwnerKind::Local { mutable: false },
                7 => *source = root,
                8 => f.owners[source.0].kind = OwnerKind::Local { mutable: true },
                9 => {
                    statement.kind = OwnedInstruction::CopyFieldWrite {
                        base: *base,
                        source: *source,
                        path: path.clone(),
                    }
                }
                10 => *base = AccessBase::Owner(OwnerPlaceId(usize::MAX)),
                _ => unreachable!(),
            }
            assert!(
                verified::verify_owned(raw, map).is_err(),
                "mutation={mutation}"
            );
        }
    });
}

#[test]
fn partial_move_raw_proof_requires_exclusive_path_access_and_fresh_destination() {
    let text = "struct P{x:i32}struct Q{x:i32}struct H{p:P,q:P,r:Q,n:i32}\
        fn main()->i32{let h=H{p:P{x:20},q:P{x:22},r:Q{x:1},n:2};let v=h.p;return v.x+h.q.x;}";
    with_typed(text, |typed, map| {
        let witness = verified::verify_owned(lower::lower(typed).unwrap(), map).unwrap();
        assert_eq!(
            execute::run(&witness, typed.entry()).unwrap(),
            Scalar::I32(42)
        );
        for mutation in 0..11 {
            let mut raw = lower::lower(typed).unwrap();
            let f = &mut raw.functions[0];
            let statement = f
                .blocks
                .iter_mut()
                .flat_map(|b| &mut b.statements)
                .find(|s| matches!(s.kind, OwnedInstruction::MoveFieldInitialize { .. }))
                .unwrap();
            let OwnedInstruction::MoveFieldInitialize {
                destination,
                base,
                path,
            } = &mut statement.kind
            else {
                unreachable!()
            };
            let AccessBase::Owner(root) = *base else {
                unreachable!()
            };
            match mutation {
                0 => path.clear(),
                1 => path[0].index = 1, // Would invalidate the subsequent h.q.x read.
                2 => path[0].index = 2,
                3 => path[0].index = 3,
                4 => path[0].index = usize::MAX,
                5 => *base = AccessBase::Owner(*destination),
                6 => *destination = OwnerPlaceId(usize::MAX),
                7 => *destination = root,
                8 => f.owners[destination.0].kind = OwnerKind::Local { mutable: false },
                9 => {
                    statement.kind = OwnedInstruction::CopyFieldInitialize {
                        destination: *destination,
                        base: *base,
                        path: path.clone(),
                    }
                }
                10 => *base = AccessBase::Parameter(ReferenceParamId(0)),
                _ => unreachable!(),
            }
            let error = verified::verify_owned(raw, map).expect_err("malformed field transfer");
            if mutation == 1 {
                assert_eq!(
                    error.kind,
                    OwnedFailureKind::Ownership(Violation::MissingField)
                );
                assert!(error.related.get().is_some());
            }
        }
    });
}

#[test]
fn partial_move_branch_joins_match_the_set_of_unrestored_fields() {
    // A field may be used only if it is available on both incoming paths.
    // Check the verifier against a two-bit model, including whole-root loans.
    let take = ["", "let x=r.a;", "let y=r.b;", "let x=r.a;let y=r.b;"];
    let put = [
        "",
        "r.a=P{x:20};",
        "r.b=P{x:22};",
        "r.b=P{x:22};r.a=P{x:20};",
    ];
    for (left, then_arm) in take.iter().enumerate() {
        for (right, else_arm) in take.iter().enumerate() {
            for (restored, writes) in put.iter().enumerate() {
                for (needs, result) in [(1, "r.a.x+22"), (2, "20+r.b.x"), (3, "read(&r)")] {
                    let text = format!(
                        "struct P{{x:i32}}struct R{{a:P,b:P}}\
                        fn read(r:&R)->i32{{return r.a.x+r.b.x;}}\
                        fn main()->i32{{let mut r=R{{a:P{{x:20}},b:P{{x:22}}}};\
                        if true{{{then_arm}}}else{{{else_arm}}}{writes}return {result};}}"
                    );
                    with_typed(&text, |typed, map| {
                        let proof = verified::verify_owned(lower::lower(typed).unwrap(), map);
                        if (left | right) & !restored & needs == 0 {
                            let witness = proof.unwrap_or_else(|e| panic!("{text}: {e:?}"));
                            assert_eq!(
                                execute::run(&witness, typed.entry()).unwrap(),
                                Scalar::I32(42),
                                "{text}"
                            );
                        } else {
                            let error = proof.expect_err(&text);
                            assert_eq!(
                                error.kind,
                                OwnedFailureKind::Ownership(Violation::MissingField),
                                "{text}"
                            );
                            assert!(error.related.get().is_some(), "{text}");
                        }
                    });
                }
            }
        }
    }
}
