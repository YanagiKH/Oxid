//! Evaluation, ownership and diagnostics for consuming match inputs.
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
    sync::atomic::{AtomicUsize, Ordering},
};
static NEXT: AtomicUsize = AtomicUsize::new(0);
struct Package(PathBuf);
impl Package {
    fn new(source: &str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "oxid-match-input-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir_all(root.join("src")).unwrap();
        fs::write(root.join("oxid.toml"), "[project]\nname = \"enum-app\"\nversion = \"0.1.0\"\nedition = \"typed-preview\"\nentry = \"src/main.ox\"\n\n[build]\nentry-mode = \"result\"\n").unwrap();
        let fixture = Self(root);
        fs::write(fixture.0.join("src/main.ox"), source).unwrap();
        fixture
    }
    fn policy(&self, policy: &str) {
        let manifest = self.0.join("oxid.toml");
        let text = fs::read_to_string(&manifest).unwrap();
        fs::write(
            manifest,
            format!("{text}\n[execution]\npolicy = \"{policy}\"\n"),
        )
        .unwrap();
    }
    fn command(&self, action: &str, extra: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_oxid"))
            .arg(action)
            .current_dir(&self.0)
            .args(extra)
            .output()
            .unwrap()
    }
    fn run(&self, engine: &str, expected: i32) {
        let output = if engine == "interpreter" {
            self.command("run", &["--entry-mode=result"])
        } else {
            let built = self.command("build", &["--profile", engine, "--entry-mode=result"]);
            assert!(built.status.success(), "{built:?}");
            Command::new(self.0.join(".oxid/bin/enum-app"))
                .current_dir(std::env::temp_dir())
                .env_clear()
                .output()
                .unwrap()
        };
        assert!(output.status.success(), "{output:?}");
        assert_eq!(output.stdout, format!("{expected}\n").as_bytes());
        assert!(output.stderr.is_empty(), "{output:?}");
    }
    fn reject(&self, code: &str) {
        let output = self.command("check", &["--message-format=json"]);
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        let text = String::from_utf8(output.stdout).unwrap();
        assert!(text.contains(code), "expected {code}: {text}");
        assert!(!text.contains("E0500"), "{text}");
    }
}
impl Drop for Package {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const NEXT_MATCH: &str = r#"
struct Counter { value: i32 }
enum Reading { Empty, Hit(i32) }
fn next(counter: &mut Counter) -> Reading {
    counter.value = counter.value + 1;
    return Reading::Hit(41);
}
fn main() -> i32 {
    let mut counter = Counter { value: 0 };
    match next(&mut counter) {
        Reading::Empty => { return -1; },
        Reading::Hit(value) => { return value + counter.value; },
    }
}
"#;

const NESTED_MATCH: &str = r#"
enum Item<T> { Value(T), Missing }
struct Sample { value: i32 }
fn identity<T>(value: T) -> T { return value; }
fn fallback<T>(item: Item<T>, other: T) -> T {
    match identity(item) {
        Item::Missing => { return other; },
        Item::Value(value) => { return value; },
    }
}
fn main() -> i32 {
    match Item::<Sample>::Value(Sample { value: 42 }) {
        Item::Value(sample) => {
            return fallback(Item::<i32>::Value(sample.value), -2);
        },
        Item::Missing => { return -1; },
    }
}
"#;

const MATCH_VECTOR: &str = r#"
use alloc::vec::GrowStatus;
use alloc::vec::new;
use alloc::vec::try_reserve;
use alloc::vec::push_reserved;
use alloc::vec::pop_last;
use alloc::vec::len;
use alloc::bytes::ByteBuf;
use alloc::bytes::new as bytes;
use alloc::bytes::try_push as append_byte;
use alloc::bytes::len as byte_count;
enum Item { Buffer(ByteBuf), Missing }
fn main() -> i32 {
    let mut items = new::<Item>();
    let mut total = 0;
    while total < 42 {
        match try_reserve(&mut items, 1) {
            GrowStatus::Ok => {},
            GrowStatus::CapacityOverflow => { return -1; },
            GrowStatus::AllocationFailed => { return -2; },
            GrowStatus::MemoryLimit => { return -3; },
        }
        let mut payload = bytes();
        append_byte(&mut payload, 42u8);
        push_reserved(&mut items, Item::Buffer(payload));
        match pop_last(&mut items) {
            Item::Missing => { break; },
            Item::Buffer(buffer) => {
                if len(&items) != 0 || byte_count(&buffer) != 1 { return -4; }
                total = total + 1;
                continue;
            },
        }
    }
    return total;
}
"#;

#[test]
fn enum_match_evaluates_calls_once_and_releases_their_borrows_before_each_arm() {
    for source in [NEXT_MATCH, NESTED_MATCH, MATCH_VECTOR] {
        let p = Package::new(source);
        p.run("interpreter", 42);
        let formatted = p.command("fmt", &["src/main.ox"]);
        assert!(formatted.status.success(), "{formatted:?}");
        fs::write(p.0.join("src/main.ox"), formatted.stdout).unwrap();
        assert!(p
            .command("fmt", &["--check", "src/main.ox"])
            .status
            .success());
        p.run("interpreter", 42);
    }
}

#[test]
fn enum_match_call_checks_moves_aliases_coverage_and_result_type() {
    for (source, code) in [
        ("struct P{n:i32} enum E{V(P)} fn main()->i32{let p=P{n:42};match E::V(p){E::V(q)=>{return p.n;}}}", "E0310"),
        ("enum E{V} fn main()->i32{let e=E::V;match (e){E::V=>{}}match e{E::V=>{return 42;}}}", "E0310"),
        ("struct P{n:i32} enum E{V} fn set(a:&mut P,b:&P)->E{a.n=b.n;return E::V;}fn main()->i32{let mut p=P{n:0};match set(&mut p,&p){E::V=>{return 42;}}}", "E0311"),
        ("enum E{V,N} fn make()->E{return E::V;}fn main()->i32{match make(){E::V=>{return 42;}}}", "E0300"),
        ("enum E{V} enum Other{V} fn make()->Other{return Other::V;}fn main()->i32{match make(){E::V=>{return 42;}}}", "E0300"),
        ("enum E{V} fn read()->i32{return 42;}fn main()->i32{match read(){E::V=>{return 0;}}}", "E0300"),
    ] {
        Package::new(source).reject(code);
    }
}

#[test]
#[ignore = "requires LLVM 19.1.7"]
fn enum_match_call_native_profiles() {
    for source in [NEXT_MATCH, NESTED_MATCH, MATCH_VECTOR] {
        for policy in ["bounded", "hosted"] {
            let p = Package::new(source);
            p.policy(policy);
            for profile in ["dev", "release"] {
                p.run(profile, 42);
            }
        }
    }
}

#[test]
fn enum_match_accepts_a_qualified_call_from_another_module() {
    let p = Package::new("mod data;fn main()->i32{match crate::data::read(){crate::data::Item::Value(n)=>{return n;},}}");
    fs::write(
        p.0.join("src/data.ox"),
        "pub enum Item{Value(i32)} pub fn read()->Item{return Item::Value(42);}",
    )
    .unwrap();
    p.run("interpreter", 42);
}

const PROPAGATE_RESULT: &str = r#"
enum Result<T, E> { Err(E), Ok(T) }
struct Counter { value: i32 }
fn read(counter: &mut Counter, fail: bool) -> Result<i32, i32> {
    counter.value = counter.value + 1;
    if fail { return Result::<i32, i32>::Err(38); }
    return Result::<i32, i32>::Ok(19);
}
fn pair(counter: &mut Counter, fail: bool) -> Result<i32, i32> {
    let first = read(&mut *counter, false)?;
    let second = read(&mut *counter, fail)?;
    counter.value = counter.value + 10;
    return Result::<i32, i32>::Ok(first + second);
}
fn main() -> i32 {
    let mut state = Counter { value: 0 };
    match pair(&mut state, false) {
        Result::Ok(value) => { if value != 38 || state.value != 12 { return -1; } },
        Result::Err(error) => { return -2; },
    }
    state.value = 0;
    match pair(&mut state, true) {
        Result::Ok(value) => { return -3; },
        Result::Err(error) => { return error + state.value + 2; },
    }
}
"#;

const PROPAGATE_OPTION: &str = r#"
enum Option<T> { None, Some(T) }
struct Item { n: i32 }
fn take(input: Option<Item>) -> Option<i32> {
    let value = input?;
    return Option::<i32>::Some(value.n);
}
fn main() -> i32 {
    match take(Option::<Item>::None) {
        Option::None => {},
        Option::Some(a) => { return -1; },
    }
    match take(Option::<Item>::Some(Item {n: 42})) {
        Option::None => { return -2; },
        Option::Some(b) => { return b; },
    }
}
"#;

const PROPAGATE_GENERIC: &str = r#"
enum Result<T, E> { Ok(T), Err(E) }
fn replace<T, U, E>(input: Result<T, E>, other: U) -> Result<U, E> {
    let previous = input?;
    return Result::<U, E>::Ok(other);
}
fn main() -> i32 {
    match replace(Result::<bool, i32>::Err(42), true) {
        Result::Ok(value) => { return -1; },
        Result::Err(error) => { return error; },
    }
}
"#;

const PROPAGATE_OWNED: &str = r#"
use alloc::bytes::ByteBuf;
use alloc::bytes::new;
use alloc::bytes::try_push;
use alloc::bytes::len;
enum Result<T, E> { Ok(T), Err(E) }
fn load(fail: bool) -> Result<ByteBuf, ByteBuf> {
    let mut bytes = new();
    try_push(&mut bytes, 5u8);
    if fail { return Result::<ByteBuf, ByteBuf>::Err(bytes); }
    return Result::<ByteBuf, ByteBuf>::Ok(bytes);
}
fn visit(fail: bool) -> Result<i32, ByteBuf> {
    let mut sum = 0;
    for i in 0..41 {
        let mut temporary = new();
        try_push(&mut temporary, 3u8);
        let a = load(false)?;
        let b = load(fail && i == 23)?;
        if len(&b) != 1 { return Result::<i32, ByteBuf>::Err(a); }
        sum = sum + len(&a);
        if i < 40 { continue; }
        break;
    }
    return Result::<i32, ByteBuf>::Ok(sum);
}
fn main() -> i32 {
    match visit(true) {
        Result::Ok(n) => { return -1; },
        Result::Err(failure) => { if len(&failure) != 1 { return -2; } },
    }
    match visit(false) {
        Result::Ok(value) => { return value + 1; },
        Result::Err(failure) => { return -3; },
    }
}
"#;

const PROPAGATE_STATEMENTS: &str = r#"
enum Result<T, E> { Ok(T), Err(E) }
struct Sample { value: i32 }
fn read(value: i32) -> Result<i32, i32> {
    if value < 0 { return Result::<i32, i32>::Err(17); }
    return Result::<i32, i32>::Ok(value);
}
fn check(value: i32) -> Result<(), i32> {
    if value < 0 { return Result::<(), i32>::Err(19); }
    return Result::<(), i32>::Ok(());
}
fn sum(n: i32) -> Result<i32, i32> {
    let mut total: i32 = read(20)?;
    let next: i32 = read(n)?;
    total = read(total + next)?;
    check(total)?;
    check(n)?;
    let Sample { value } = Result::<Sample, i32>::Ok(Sample { value: total })?;
    return Result::<Result<i32, i32>, i32>::Ok(read(value))?;
}
fn main() -> i32 {
    match sum(-1) {
        Result::Ok(value) => { return -1; },
        Result::Err(code) => { if code != 17 { return -2; } },
    }
    match sum(22) {
        Result::Ok(value) => { return value; },
        Result::Err(code) => { return -3; },
    }
}
"#;

const PROPAGATION: [&str; 5] = [
    PROPAGATE_STATEMENTS,
    PROPAGATE_RESULT,
    PROPAGATE_OPTION,
    PROPAGATE_GENERIC,
    PROPAGATE_OWNED,
];

#[test]
fn propagation_consumes_once_forwards_failures_and_preserves_loop_cleanup() {
    for source in PROPAGATION {
        for policy in ["bounded", "hosted"] {
            let p = Package::new(source);
            p.policy(policy);
            p.run("interpreter", 42);
            let output = p.command("fmt", &["src/main.ox"]);
            assert!(output.status.success(), "{output:?}");
            let formatted = String::from_utf8(output.stdout).unwrap();
            assert!(formatted.contains("?;"));
            assert!(!formatted.contains(" ?;") && !formatted.contains(">:: "));
            assert!(!formatted.contains(">{"));
            fs::write(p.0.join("src/main.ox"), formatted).unwrap();
            let checked = p.command("fmt", &["--check", "src/main.ox"]);
            assert!(checked.status.success(), "{checked:?}");
            p.run("interpreter", 42);
        }
    }
}

#[test]
#[ignore = "requires LLVM 19.1.7"]
fn propagation_native_profiles_consume_success_and_error_payloads() {
    for source in PROPAGATION {
        for policy in ["bounded", "hosted"] {
            let p = Package::new(source);
            p.policy(policy);
            for profile in ["dev", "release"] {
                p.run(profile, 42);
            }
        }
    }
}

#[test]
fn propagation_uses_the_imported_definition_even_through_an_alias() {
    let p = Package::new(
        r#"
mod types;
use crate::types::Result as Outcome;
fn number(x: Outcome<bool, i32>) -> Outcome<i32, i32> {
    let flag = x?;
    if flag { return Outcome::<i32, i32>::Ok(42); }
    return Outcome::<i32, i32>::Ok(0);
}
fn main() -> i32 {
    match number(Outcome::<bool, i32>::Err(42)) {
        Outcome::Ok(n) => { return -1; },
        Outcome::Err(e) => { return e; },
    }
}
"#,
    );
    fs::write(
        p.0.join("src/types.ox"),
        "pub enum Result<A,B>{Err(B),Ok(A)}",
    )
    .unwrap();
    p.run("interpreter", 42);
    fs::write(
        p.0.join("src/main.ox"),
        r#"
mod types;
use crate::types::Result as Outcome;
enum Result<A,B> { Err(B), Ok(A) }
fn number(x: Outcome<bool, i32>) -> Result<i32, i32> {
    let flag = x?;
    return Result::<i32, i32>::Ok(42);
}
fn main() -> i32 { return 0; }
"#,
    )
    .unwrap();
    p.reject("E0300");
}

#[test]
fn propagation_rejects_unrelated_types_shadowing_and_partial_returns() {
    let header = "enum Option<T>{None,Some(T)} enum Result<T,E>{Ok(T),Err(E)}";
    for (source, code) in [
        (
            "fn f(x:Option<i32>)->Result<i32,bool>{let v=x?;return Result::<i32,bool>::Ok(v);}",
            "E0300",
        ),
        (
            "fn f(x:Result<i32,bool>)->Result<i32,i32>{let v=x?;return Result::<i32,i32>::Ok(v);}",
            "E0300",
        ),
        (
            "fn f<T,E,U>(x:Result<T,E>)->Result<T,U>{let v=x?;return Result::<T,U>::Ok(v);}",
            "E0300",
        ),
        (
            "fn f(x:i32)->Result<i32,bool>{let v=x?;return Result::<i32,bool>::Ok(v);}",
            "E0300",
        ),
        ("fn f(x:Option<i32>)->i32{let v=x?;return v;}", "E0300"),
        ("fn f(x:Option<i32>)->Option<i32>{let v=x?;}", "E0300"),
        (
            "fn f(x:Option<i32>)->Option<i32>{let v=x?;return x;}",
            "E0310",
        ),
        (
            "fn f(x:Option<i32>)->Option<i32>{let v=x?;let v=0;return Option::<i32>::Some(v);}",
            "E0201",
        ),
        (
            "fn f(x:Option<i32>)->Option<i32>{let v=x??;return Option::<i32>::Some(v);}",
            "E0100",
        ),
        ("fn f(x:Option<i32>)->Option<i32>{return x?;}", "E0300"),
        (
            "fn f(x:Option<i32>)->Option<i32>{let bad:bool=x?;return Option::<i32>::None;}",
            "E0300",
        ),
    ] {
        Package::new(&format!("{header}\n{source}\nfn main()->i32{{return 42;}}")).reject(code);
    }
    for shape in [
        "enum Result<A,B>{Ok(B),Err(A)}",
        "enum Result<A,B>{Ok(A),Err(i32)}",
        "enum Result<A,B>{Ok(A),Err(B),More}",
        "enum Result<A,B>{Value(A),Err(B)}",
    ] {
        Package::new(&format!("{shape} fn f(x:Result<i32,i32>)->Result<i32,i32>{{let v=x?;return Result::<i32,i32>::Ok(42);}} fn main()->i32{{return 0;}}")).reject("E0300");
    }
}

#[test]
fn propagation_charges_the_ordinary_match_depth_limit() {
    for count in [63, 64, 256] {
        let mut source = "enum Option<T>{Some(T),None}fn get()->Option<i32>{".to_string();
        for i in 0..count {
            source.push_str(&format!("let x{i}=Option::<i32>::Some(42)?;"));
        }
        source.push_str("return Option::<i32>::Some(x0);} fn main()->i32{match get(){Option::Some(v)=>{return v;},Option::None=>{return 0;},}}");
        let p = Package::new(&source);
        if count == 63 {
            p.run("interpreter", 42);
        } else {
            p.reject("E0400");
        }
    }
}
