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
            let manifest = p.0.join("oxid.toml");
            let text = fs::read_to_string(&manifest).unwrap();
            fs::write(
                manifest,
                format!("{text}\n[execution]\npolicy = \"{policy}\"\n"),
            )
            .unwrap();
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
