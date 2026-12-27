//! Bounded record composition through the public source, project and formatter paths.
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
    sync::atomic::{AtomicU64, Ordering},
};
static NEXT: AtomicU64 = AtomicU64::new(0);
struct Project(PathBuf);
impl Project {
    fn new(source: &str) -> Self {
        let dir = std::env::temp_dir().join(format!(
            "oxid-record-composition-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&dir).unwrap();
        fs::write(dir.join("main.ox"), source).unwrap();
        Self(dir)
    }
    fn command(&self, operation: &str) -> Command {
        let mut command = Command::new(env!("CARGO_BIN_EXE_oxid"));
        command.current_dir(&self.0).env_remove("OXID_PATH").args([
            operation,
            "main.ox",
            "--edition=typed-preview",
        ]);
        command
    }
    fn run(&self, expected: &str) {
        let check = self.command("check").output().unwrap();
        assert!(check.status.success(), "{check:?}");
        let output = self.command("run").output().unwrap();
        assert!(output.status.success(), "{output:?}");
        assert_eq!(output.stdout, expected.as_bytes());
        assert!(output.stderr.is_empty(), "{output:?}");
    }
    fn reject(&self, code: &str, stage: &str) -> String {
        let output = self
            .command("check")
            .arg("--message-format=json")
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(1), "{output:?}");
        let message = String::from_utf8(output.stdout).unwrap();
        assert!(
            message.contains(&format!("\"code\":\"{code}\"")),
            "{message}"
        );
        assert!(
            message.contains(&format!("\"stage\":\"{stage}\"")),
            "{message}"
        );
        message
    }
}
impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

const PILOT: &str = "struct Batch{meta:Meta,samples:[i32;3]} struct Meta{completed:i32} \
fn relay(b:Batch)->Batch{return b;} \
fn update(b:&mut Batch)->(){let mut i=0;while i<b.samples.len(){b.samples[i]=b.samples[i]+1;b.meta.completed=b.meta.completed+1;i=i+1;}return;} \
fn inspect(b:&Batch)->i32{return b.meta.completed*100+b.samples[0]*10+b.samples[2];} \
fn read(b:&Batch)->i32{return inspect(&*b);} \
fn forward(b:&mut Batch)->(){update(&mut *b);return;} \
fn main()->i32{let m=Meta{completed:0};let samples=[1,2,3];let mut b=relay(Batch{samples:samples,meta:m});forward(&mut b);return read(&b);}";

#[test]
fn record_composition_pilot_moves_whole_roots_and_reborrows() {
    Project::new(PILOT).run("324\n");
}

#[test]
fn record_composition_constructor_order_is_written_order_and_once() {
    Project::new("struct Meta{n:i32} struct Wrap{first:Meta,second:[i32;1],last:i32} \
fn tick(p:&mut Meta)->i32{p.n=p.n+1;return p.n;} \
fn main()->i32{let mut state=Meta{n:0};let w=Wrap{last:tick(&mut state),second:[tick(&mut state)],first:Meta{n:tick(&mut state)}};return w.first.n*100+w.second[0]*10+w.last;}").run("321\n");
}

#[test]
fn record_composition_index_store_evaluates_rhs_before_index() {
    Project::new(
        "struct R{a:[i32;1]} fn index(p:&mut R)->i32{p.a[0]=99;return 0;} \
fn main()->i32{let mut r=R{a:[7]};r.a[index(&mut r)]=r.a[0];return r.a[0];}",
    )
    .run("7\n");
}

#[test]
fn record_composition_zero_arrays_empty_records_scalars_and_replacement() {
    Project::new("struct Empty{} struct Child{flag:bool,unit:()} struct R{e:Empty,child:Child,a:[bool;0],b:[();1]} \
fn main()->i32{let a:[bool;0]=[];let mut r=R{e:Empty{},child:Child{flag:false,unit:()},a:a,b:[()]};r.child.flag=true;r.b[0]=r.child.unit;let a2:[bool;0]=[];r=R{e:Empty{},child:Child{flag:r.child.flag,unit:()},a:a2,b:[()]};if r.child.flag{return r.a.len()+r.b.len();}return 0;}").run("1\n");
}

#[test]
fn record_composition_moves_are_observable_before_later_fields() {
    for source in [
        "struct C{n:i32} struct R{child:C,n:i32} fn main()->(){let c=C{n:7};let r=R{child:c,n:c.n};return;}",
        "struct R{a:[i32;1],n:i32} fn main()->(){let a=[7];let r=R{a:a,n:a[0]};return;}",
        "struct C{} struct R{a:C,b:C} fn main()->(){let c=C{};let r=R{a:c,b:c};return;}",
    ] { Project::new(source).reject("E0310", "ownership"); }
}

#[test]
fn record_composition_whole_root_availability_and_permissions() {
    for (source, code, stage) in [
        ("struct R{a:[i32;1]} fn f(p:&R)->(){p.a[0]=1;return;}", "E0313", "ownership"),
        ("struct C{n:i32} struct R{c:C} fn f(p:&R)->(){p.c.n=1;return;}", "E0313", "ownership"),
        ("struct R{a:[i32;1]} fn f()->(){let r=R{a:[1]};r.a[0]=2;return;}", "E0304", "type"),
        ("struct R{a:[i32;1]} fn f()->i32{let r=R{a:[1]};let b=r;return r.a.len();}", "E0310", "ownership"),
        ("struct R{a:[i32;1]} fn use_(p:&mut R,n:i32)->(){return;} fn f()->(){let mut r=R{a:[1]};use_(&mut r,r.a[0]);return;}", "E0311", "ownership"),
    ] { Project::new(source).reject(code, stage); }
}

#[test]
fn record_composition_exclusions_remain_explicit() {
    for (source, code, stage) in [
        (
            "struct C{} struct R{c:C} fn f(r:&R)->C{return r.c;}",
            "E0305",
            "type",
        ),
        (
            "struct R{a:[i32;1]} fn f(r:&R)->[i32;1]{return r.a;}",
            "E0305",
            "type",
        ),
        (
            "struct C{} struct D{} struct R{c:C} fn f()->(){let mut r=R{c:C{}};r.c=D{};return;}",
            "E0300",
            "type",
        ),
        (
            "struct R{a:[i32;1]} fn f()->(){let mut r=R{a:[1]};r.a=[2,3];return;}",
            "E0300",
            "type",
        ),
        (
            "struct R{a:[i32;0]} fn f()->R{return R{a:[]};}",
            "E0300",
            "type",
        ),
        ("struct C{} struct R{a:[C;1]}", "E0101", "parse"),
        ("struct R{a:[[i32;1];1]}", "E0101", "parse"),
        ("struct C{} struct R{c:&C}", "E0101", "parse"),
        (
            "struct R{a:[i32;1]} fn g(a:&[i32;1])->(){return;} fn f(r:R)->(){g(&r.a);return;}",
            "E0300",
            "type",
        ),
        (
            "struct C{n:i32} struct R{c:C} fn f(r:R)->i32{return (r).c.n;}",
            "E0101",
            "parse",
        ),
        (
            "struct C{n:i32} struct R{c:C} fn f()->i32{return R{c:C{n:1}}.c.n;}",
            "E0101",
            "parse",
        ),
        (
            "struct C{n:i32} struct D{n:i32} struct R{c:C} fn f()->R{return R{c:D{n:1}};}",
            "E0300",
            "type",
        ),
    ] {
        Project::new(source).reject(code, stage);
    }
}

#[test]
fn record_composition_cycles_are_rejected_even_when_unused() {
    for source in ["struct R{r:R}", "struct A{b:B} struct B{a:A}"] {
        Project::new(source).reject("E0202", "resolve");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn record_composition_project_paths_and_private_intermediate_fields() {
    let project = Project::new(
        "mod state; fn main()->i32{let b=crate::state::make();return b.meta.n+b.samples[0];}",
    );
    fs::write(project.0.join("state.ox"), "pub struct Meta{pub n:i32} pub struct Batch{pub meta:crate::state::Meta,pub samples:[i32;1]} pub fn make()->Batch{return Batch{meta:Meta{n:4},samples:[5]};}").unwrap();
    project.run("9\n");
    fs::write(project.0.join("state.ox"), "pub struct Meta{pub n:i32} pub struct Batch{meta:Meta,pub samples:[i32;1]} pub fn make()->Batch{return Batch{meta:Meta{n:4},samples:[5]};}").unwrap();
    let denied = project.reject("E0206", "type");
    assert!(denied.contains("private"));
}

#[test]
fn record_composition_formatter_round_trip_preserves_comments_and_tokens() {
    let source = PILOT
        .replace("b.samples[i]", "b /* root */ . samples /* array */ [ i ]")
        .replace("b.meta.completed", "b . meta /* hop */ . completed");
    let project = Project::new(&source);
    project.run("324\n");
    let formatted: Output = project.command("fmt").output().unwrap();
    assert!(formatted.status.success(), "{formatted:?}");
    let formatted = String::from_utf8(formatted.stdout).unwrap();
    assert!(formatted.contains("/* hop */"));
    assert!(formatted.contains("samples["));
    fs::write(project.0.join("main.ox"), &formatted).unwrap();
    project.run("324\n");
    let again = project.command("fmt").output().unwrap();
    assert!(again.status.success(), "{again:?}");
    assert_eq!(again.stdout, formatted.as_bytes());
}

#[cfg(all(
    target_os = "linux",
    target_pointer_width = "64",
    target_endian = "little",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#[test]
#[ignore = "requires the pinned LLVM 19.1.7 native toolchain"]
fn record_composition_source_free_native_pilot() {
    let project = Project::new(PILOT);
    project.run("324\n");
    let compile = project
        .command("compile")
        .args(["--backend=llvm", "--output=program"])
        .output()
        .unwrap();
    assert!(compile.status.success(), "{compile:?}");
    fs::remove_file(project.0.join("main.ox")).unwrap();
    let output = Command::new(project.0.join("program"))
        .current_dir(&project.0)
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    assert_eq!(output.stdout, b"324\n");
}

#[test]
fn record_composition_bounds_paths_and_containment_before_execution() {
    fn chain(depth: usize, leaf: &str) -> String {
        let mut source = String::new();
        for index in 0..depth - 1 {
            source.push_str(&format!("struct R{index}{{next:R{}}}", index + 1));
        }
        source.push_str(&format!("struct R{}{{leaf:{leaf}}}", depth - 1));
        source
    }
    for (leaf, suffix) in [("i32", ""), ("[i32;1]", "[0]"), ("[i32;1]", ".len()")] {
        let mut source = chain(64, leaf);
        source.push_str(&format!(
            "fn read(p:&R0)->i32{{return p.{}leaf{suffix};}}",
            "next.".repeat(63)
        ));
        let project = Project::new(&source);
        let check = project.command("check").output().unwrap();
        assert!(check.status.success(), "{check:?}");
    }
    Project::new(&chain(65, "i32")).reject("E0400", "resolve");
    for ending in [";", "=0;", "[0];", ".len();"] {
        let source = format!("fn f()->(){{p.{}leaf{ending}return;}}", "next.".repeat(64));
        Project::new(&source).reject("E0400", "parse");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn record_composition_intermediate_privacy_covers_index_length_and_write() {
    for body in [
        "return b.meta.a[0];",
        "return b.meta.a.len();",
        "b.meta.a[0]=3;return 0;",
    ] {
        let source = format!("mod state; fn main()->i32{{let mut b=crate::state::make();{body}}}");
        let project = Project::new(&source);
        fs::write(project.0.join("state.ox"), "pub struct Meta{pub a:[i32;1]} pub struct Batch{meta:Meta} pub fn make()->Batch{return Batch{meta:Meta{a:[4]}};}").unwrap();
        let denied = project.reject("E0206", "type");
        let start = source.find("b.meta").unwrap() + 2;
        assert!(
            denied.contains(&format!("\"start\":{start},\"end\":{}", start + 4)),
            "{denied}"
        );
    }
}

#[test]
fn record_composition_moves_stay_unavailable_at_control_flow_joins() {
    let declarations = "struct C{n:i32} struct R{c:C,a:[i32;1]} ";
    for body in [
        "fn f(r:R,flag:bool)->i32{if flag{let moved=r;}return r.c.n;}",
        "fn f(r:R,flag:bool)->i32{while flag{let moved=r;break;}return r.a[0];}",
        "fn f(r:R,flag:bool)->i32{while flag{let moved=r;continue;}return r.c.n;}",
        "fn f(flag:bool)->(){let mut r=R{c:C{n:0},a:[1]};if flag{let moved=r;}r.a[0]=2;return;}",
    ] {
        Project::new(&format!("{declarations}{body}")).reject("E0310", "ownership");
    }
}

#[test]
fn record_composition_reborrows_preserve_whole_root_borrow_modes() {
    for read in ["p.c.n", "p.a[0]", "p.a.len()"] {
        let source = format!("struct C{{n:i32}} struct R{{c:C,a:[i32;1]}} fn use_(r:&mut R,n:i32)->(){{return;}} fn f(p:&mut R)->(){{use_(&mut *p,{read});return;}}");
        Project::new(&source).reject("E0311", "ownership");
    }
    Project::new("struct R{a:[i32;1]} fn use_(p:&R,n:i32)->(){return;} fn mutate(p:&mut R)->i32{p.a[0]=9;return 0;} fn f(p:&mut R)->(){use_(&*p,mutate(&mut *p));return;}").reject("E0311", "ownership");
    for parameter in ["&R", "&mut R"] {
        let borrow = if parameter == "&R" { "&r" } else { "&mut r" };
        let source = format!("struct R{{a:[i32;1]}} fn sum(p:&R,n:i32)->i32{{return p.a[0]+n;}} fn f(p:{parameter})->i32{{return sum(&*p,p.a[0]);}} fn main()->i32{{let mut r=R{{a:[4]}};return f({borrow});}}");
        Project::new(&source).run("8\n");
    }
}

#[cfg(target_os = "linux")]
#[test]
fn record_composition_documented_three_module_sample_produces_324() {
    let project = Project::new(include_str!(
        "../fixtures/typed-record-composition-samples/main.ox"
    ));
    fs::write(
        project.0.join("model.ox"),
        include_str!("../fixtures/typed-record-composition-samples/model.ox"),
    )
    .unwrap();
    fs::write(
        project.0.join("ops.ox"),
        include_str!("../fixtures/typed-record-composition-samples/ops.ox"),
    )
    .unwrap();
    project.run("324\n");
}

#[test]
fn replacement_respects_availability_nominal_types_and_active_borrows() {
    let types = "struct P{x:i32}struct H{p:P}";
    for (body, code, stage) in [
        ("fn f(h:H)->(){h.p=P{x:2};return;}", "E0304", "type"),
        ("fn f(h:&H)->(){h.p=P{x:2};return;}", "E0313", "ownership"),
        (
            "fn f(h:&mut H,p:P)->(){h.p=p;h.p=p;return;}",
            "E0310",
            "ownership",
        ),
        ("fn f(h:&mut H)->(){h.p=h.p;return;}", "E0305", "type"),
        (
            "fn f()->i32{let mut h=H{p:P{x:0}};let held=&h.p;h.p=P{x:2};return held.x;}",
            "E0311",
            "ownership",
        ),
        (
            "fn f()->i32{let mut h=H{p:P{x:0}};let held=&mut h.p;h.p=P{x:2};return held.x;}",
            "E0311",
            "ownership",
        ),
        (
            "fn f()->i32{let mut h=H{p:P{x:0}};let moved=h;h.p=P{x:2};return moved.p.x;}",
            "E0310",
            "ownership",
        ),
    ] {
        Project::new(&format!("{types}{body}")).reject(code, stage);
    }
    Project::new("struct C{} struct R{c:C} fn f()->(){let mut r=R{c:C{}};r.c=C{};return;}fn main()->i32{f();return 42;}").run("42\n");
    Project::new("struct R{a:[i32;1]} fn f()->(){let mut r=R{a:[1]};r.a=[2];return;}fn main()->i32{f();return 42;}").run("42\n");
}

const REPLACE_ARRAY: &str = r#"
struct Packet { data: [i32; 2] }
fn main() -> i32 {
    let mut p = Packet { data: [0, 0] };
    let array = [20,22];
    p.data = array;
    return p.data[0] + p.data[1];
}
"#;

const REPLACE_RECORD: &str = r#"
struct Point { x: i32, y: i32 }
struct Size { n: i32 }
struct Picture { origin: Point, size: Size }
fn reset(picture: &mut Picture, point: Point) -> () {
    picture.origin = point;
    return;
}
fn main() -> i32 {
    let mut picture = Picture { origin: Point { x: 9, y: 2 }, size: Size { n: 2 } };
    reset(&mut picture, Point { x: 10, y: 12 });
    let size = &picture.size;
    picture.origin = Point { x: picture.origin.x + picture.origin.y, y: 18 };
    return picture.origin.x + picture.origin.y + size.n;
}
"#;

const REPLACE_ORDER: &str = r#"
struct P { x: i32 }
struct R { p: P, total: i32 }
fn update(r: &mut R) -> P {
    r.p.x = r.p.x + 1;
    r.total = r.total + r.p.x;
    return P { x: r.p.x + 2 };
}
fn main() -> i32 {
    let mut r = R { p: P { x: 19 }, total: 0 };
    r.p = update(&mut r);
    return r.p.x + r.total;
}
"#;

const REPLACE_BYTES: &str = r#"
use alloc::bytes::new;
use alloc::bytes::len;
use alloc::bytes::ByteBuf;
use alloc::bytes::try_resize;
struct Packet { data: ByteBuf, mark: i32 }
struct Inbox { live: Packet, pending: Packet }
fn load(n: i32) -> ByteBuf {
    let mut b = new();
    try_resize(&mut b, n, 7u8);
    return b;
}
fn reset(packet: &mut Packet, data: ByteBuf) -> () {
    packet.data = data;
    return;
}
fn main() -> i32 {
    let mut inbox = Inbox { live: Packet { data: load(64), mark: 20 }, pending: Packet { data: load(1), mark: 1 } };
    for i in 0..64 {
        inbox.live.data = load(512);
        if len(&inbox.live.data) != 512 { return -1; }
        reset(&mut inbox.live, load(20));
        if len(&inbox.live.data) != 20 { return -2; }
    }
    let pending = &inbox.pending;
    inbox.live = Packet { data: load(20), mark: 20 };
    return len(&inbox.live.data) + inbox.live.mark + pending.mark + len(&*pending.data);
}
"#;

const REPLACE_GENERIC: &str = r#"
use alloc::bytes::new;
use alloc::bytes::len;
use alloc::bytes::ByteBuf;
use alloc::bytes::try_push;
struct Cell<T> { value: T }
enum State<T> { Full(T), Missing }
fn set<T>(cell: &mut Cell<T>, value: T) -> () {
    cell.value = value;
    return;
}
fn main() -> i32 {
    let mut a = Cell { value: 41 };
    set(&mut a, 40);
    let mut b = Cell::<State<ByteBuf>> { value: State::Full(new()) };
    set(&mut b, State::<ByteBuf>::Missing);
    let mut data = new();
    try_push(&mut data, 42u8);
    set(&mut b, State::Full(data));
    let Cell { value } = b;
    match value {
        State::Missing => { return -2; },
        State::Full(bytes) => { return a.value + len(&bytes) + 1; },
    }
}
"#;

const REPLACE_VECTOR: &str = r#"
use alloc::vec::new;
use alloc::vec::try_reserve;
use alloc::vec::push_reserved;
use alloc::vec::pop_last;
use alloc::bytes::new as bytes_new;
use alloc::bytes::ByteBuf;
use alloc::bytes::try_resize;
use alloc::bytes::len;
struct Packet { data: ByteBuf, n: i32 }
fn load(n: i32) -> ByteBuf {
    let mut b = bytes_new();
    try_resize(&mut b, n, 3u8);
    return b;
}
fn reset(packet: &mut Packet) -> () {
    packet.data = load(20);
    return;
}
fn main() -> i32 {
    let mut queue = new::<Packet>();
    try_reserve(&mut queue, 1);
    push_reserved(&mut queue, Packet { data: load(3), n: 22 });
    for i in 0..64 {
        let entry = &mut queue[0];
        entry.data = load(512);
        if len(&*entry.data) != 512 { return -1; }
        reset(&mut *entry);
    }
    let result = pop_last(&mut queue);
    return result.n + len(&result.data);
}
"#;

const REPLACE_ROWS: &str = r#"
use alloc::vec::Vec;
use alloc::vec::new;
use alloc::vec::try_reserve;
use alloc::vec::push_reserved;
use alloc::vec::pop_last;
use alloc::bytes::new as bytes_new;
use alloc::bytes::ByteBuf;
use alloc::bytes::try_resize;
use alloc::bytes::len;
struct Packet { data: ByteBuf, n: i32 }
fn load(n: i32) -> ByteBuf {
    let mut b = bytes_new();
    try_resize(&mut b, n, 3u8);
    return b;
}
enum Choice { Data(ByteBuf), Missing }
struct Bag { rows: Vec<Packet>, extras: Vec<Choice> }
fn packets() -> Vec<Packet> {
    let mut q = new::<Packet>();
    try_reserve(&mut q, 2);
    push_reserved(&mut q, Packet { data: load(256), n: 1 });
    push_reserved(&mut q, Packet { data: load(20), n: 2 });
    return q;
}
fn extras() -> Vec<Choice> {
    let mut q = new::<Choice>();
    try_reserve(&mut q, 2);
    push_reserved(&mut q, Choice::Data(load(20)));
    push_reserved(&mut q, Choice::Missing);
    return q;
}
fn main() -> i32 {
    let mut bag = Bag { rows: packets(), extras: extras() };
    for i in 0..64 {
        bag.rows = packets();
        bag.extras = extras();
    }
    let item = pop_last(&mut bag.rows);
    let skip = pop_last(&mut bag.extras);
    match pop_last(&mut bag.extras) {
        Choice::Missing => { return -1; },
        Choice::Data(bytes) => { return len(&bytes) + item.n + len(&item.data); },
    }
}
"#;

#[cfg(target_os = "linux")]
const REPLACE_LOCKED: &str = r#"
use std::fs::try_open_locked;
use std::fs::OpenResult;
use std::fs::File;
struct Guard { file: File }
fn available(path: &[u8]) -> bool {
    match try_open_locked(&*path) {
        OpenResult::Opened(handle) => { return true; },
        OpenResult::Error(code) => { return false; },
        OpenResult::MemoryLimit => { return false; },
        OpenResult::AllocationFailed => { return false; },
    }
}
fn main() -> i32 {
    let a = b"a.bin";
    let b = b"b.bin";
    match try_open_locked(&a) {
        OpenResult::Opened(first) => {
            let mut active = Guard { file: first };
            match try_open_locked(&b) {
                OpenResult::Opened(second) => {
                    if available(&a) { return -1; }
                    active.file = second;
                    if !available(&a) { return -2; }
                    if available(&b) { return -3; }
                    return 42;
                },
                OpenResult::Error(code) => { return -4; },
                OpenResult::MemoryLimit => { return -5; },
                OpenResult::AllocationFailed => { return -6; },
            }
        },
        OpenResult::Error(code) => { return -7; },
        OpenResult::MemoryLimit => { return -8; },
        OpenResult::AllocationFailed => { return -9; },
    }
}
"#;

const REPLACEMENTS: &[(&str, &str)] = &[
    ("array", REPLACE_ARRAY),
    ("nested", REPLACE_RECORD),
    ("evaluation order", REPLACE_ORDER),
    ("buffers", REPLACE_BYTES),
    ("generic", REPLACE_GENERIC),
    ("pinned element", REPLACE_VECTOR),
    ("vectors", REPLACE_ROWS),
    #[cfg(target_os = "linux")]
    ("file lock", REPLACE_LOCKED),
];

fn run_field_programs(cases: &[(&str, &str)], profiles: &[&str]) {
    for &(name, source) in cases {
        for policy in ["bounded", "hosted"] {
            let p = Project::new(source);
            let limit = if policy == "hosted" {
                "heap-limit = 4096\n"
            } else {
                ""
            };
            fs::write(p.0.join("oxid.toml"), format!(
                "[project]\nname = \"replacement\"\nedition = \"typed-preview\"\nentry = \"main.ox\"\n\
                [build]\nentry-mode = \"result\"\n[execution]\npolicy = \"{policy}\"\n{limit}"
            )).unwrap();
            let invoke = |args: &[&str]| {
                Command::new(env!("CARGO_BIN_EXE_oxid"))
                    .current_dir(&p.0)
                    .env_remove("OXID_PATH")
                    .env("OXID_CACHE_DIR", p.0.join("cache"))
                    .args(args)
                    .output()
                    .unwrap()
            };
            for &profile in profiles {
                let context = format!("{name} {policy} {profile}");
                let output = if profile == "interpreter" {
                    invoke(&["run"])
                } else {
                    let compiled = invoke(&["build", "--profile", profile]);
                    assert!(compiled.status.success(), "{context} {compiled:?}");
                    let directory = p.0.join(profile);
                    fs::create_dir(&directory).unwrap();
                    let executable = format!("replacement{}", std::env::consts::EXE_SUFFIX);
                    Command::new(p.0.join(".oxid/bin").join(executable))
                        .current_dir(directory)
                        .env_clear()
                        .output()
                        .unwrap()
                };
                assert!(output.status.success(), "{context} {output:?}");
                assert_eq!(output.stdout, b"42\n", "{context} {output:?}");
                assert!(output.stderr.is_empty(), "{context} {output:?}");
            }
        }
    }
}

#[test]
fn replacement_releases_previous_contents_and_preserves_sibling_borrows() {
    run_field_programs(REPLACEMENTS, &["interpreter"]);
}

#[test]
#[ignore = "requires LLVM 19.1.7"]
fn replacement_native_profiles_release_previous_contents_and_preserve_siblings() {
    run_field_programs(REPLACEMENTS, &["dev", "release"]);
}

const MOVE_FIELDS: &str = r#"
struct P { value: i32 }
struct Pair { left: P, right: P }
fn select(p: Pair) -> P { return p.right; }
fn main() -> i32 {
    let mut p = Pair { left: P { value: 20 }, right: P { value: 22 } };
    let right = &p.right;
    let first = p.left;
    if right.value != 22 { return -1; }
    p.left = P { value: 0 };
    return first.value + right.value + p.left.value;
}
"#;

const MOVE_ARRAYS: &str = r#"
struct Packet { data: [i32; 2], id: i32 }
fn main() -> i32 {
    let p = Packet { data: [1, 40], id: 1 };
    let data = p.data;
    return data[0] + data[1] + p.id;
}
"#;

const MOVE_NESTED: &str = r#"
struct P { x: i32 }
struct Pair { a: P, b: P }
struct Message { head: Pair, body: P }
fn check(m: Message) -> i32 { return m.head.a.x + m.head.b.x + m.body.x; }
fn main() -> i32 {
    let mut m = Message { head: Pair { a: P { x: 18 }, b: P { x: 22 } }, body: P { x: 2 } };
    for i in 0..30 {
        let part = m.head.a;
        m.head.b.x = part.x + 4;
        if m.head.b.x != 22 { return -1; }
        m.head.a = part;
    }
    let first = m.head.a;
    let second = m.head.b;
    m.head = Pair { a: second, b: first };
    return check(m);
}
"#;

const MOVE_BRANCH: &str = r#"
struct P { value: i32 }
struct Pair { left: P, right: P }
fn sum(p: Pair) -> i32 { return p.left.value + p.right.value; }
fn compute(flag: bool) -> i32 {
    let mut p = Pair { left: P { value: 20 }, right: P { value: 22 } };
    if flag {
        let original = p.left;
        if original.value != 20 { return -1; }
    }
    p.left = P { value: 20 };
    if sum(p) != 42 { return -2; }
    return 21;
}
fn main() -> i32 { return compute(false) + compute(true); }
"#;

const MOVE_GENERIC: &str = r#"
struct Pair<T> { first: T, second: T }
struct Point { x: i32 }
fn swap<T>(pair: Pair<T>, flag: bool) -> Pair<T> {
    let mut p = pair;
    if flag {
        let old = p.first;
        p.first = p.second;
        p.second = old;
    }
    for i in 0..2 {
        let before = p.second;
        p.second = p.first;
        p.first = before;
    }
    return p;
}
fn main() -> i32 {
    let pair = Pair { first: Point { x: 20 }, second: Point { x: 22 } };
    let p = swap(pair,true);
    let q = swap(Pair { first: 20, second: 22 },false);
    return p.first.x + q.first;
}
"#;

const MOVE_REASSIGN: &str = r#"
struct Bucket<T> { active: T, other: T }
struct Point { x: i32 }
fn read<T>(b: Bucket<T>, flag: bool, new: T) -> T {
    let mut tmp = b;
    if flag {
        let old = tmp.active;
    } else {
        let spare = tmp.other;
    }
    tmp.active = new;
    return tmp.active;
}
fn main() -> i32 {
    let b = Bucket { active: Point { x: 0 }, other: Point { x: 1 } };
    let r = read(b,true,Point { x: 42 });
    return r.x;
}
"#;

const MOVE_NESTED_GENERIC: &str = r#"
struct Cell<T> { value: T }
struct Pair<T> { a: Cell<T>, b: Cell<T> }
struct Point { x: i32 }
enum Turn { Left, Right }
fn update<T>(pair: Pair<T>, side: Turn, replacement: T) -> T {
    let mut p = pair;
    match side {
        Turn::Left => { let x = p.a.value; },
        Turn::Right => { let y = p.b.value; },
    }
    p.a = Cell { value: replacement };
    return p.a.value;
}
fn main() -> i32 {
    let p = Pair { a: Cell { value: Point { x: 1 } }, b: Cell { value: Point { x: 2 } } };
    let result = update(p, Turn::Left, Point { x: 42 });
    return result.x;
}
"#;

const MOVE_BYTES: &str = r#"
use alloc::bytes::ByteBuf;
use alloc::bytes::new;
use alloc::bytes::len;
use alloc::bytes::try_resize;
struct Inbox { today: ByteBuf, tomorrow: ByteBuf }
fn data(n: i32) -> ByteBuf {
    let mut b = new();
    try_resize(&mut b, n, 7u8);
    return b;
}
fn read(value: Inbox) -> ByteBuf {
    let buf = value.today;
    if len(&value.tomorrow) != 512 {return new();}
    return buf;
}
fn main() -> i32 {
    let mut p = Inbox { today: data(42), tomorrow: data(512) };
    for i in 0..64 {
        let current = p.today;
        p.today = p.tomorrow;
        if len(&p.today) != 512 || len(&current) != 42 { return -1; }
        p.tomorrow = p.today;
        p.today = current;
    }
    let buf = read(p);
    return len(&buf);
}
"#;

const MOVE_ENUMS: &str = r#"
use alloc::bytes::ByteBuf;
use alloc::bytes::new;
use alloc::bytes::len;
use alloc::bytes::try_resize;
enum Choice { Empty, Data(ByteBuf) }
struct Packet { item: Choice, code: i32 }
fn make() -> Packet {
    let mut data = new();
    try_resize(&mut data, 40, 7u8);
    return Packet { item: Choice::Data(data), code: 2 };
}
fn main() -> i32 {
    let mut p = make();
    let value = p.item;
    p = make();
    match value {
        Choice::Empty => { return -1; },
        Choice::Data(bytes) => { return len(&bytes) + p.code; },
    }
}
"#;

const MOVE_PACKET: &str = r#"
use alloc::bytes::ByteBuf;
use alloc::bytes::new;
use alloc::bytes::len;
use alloc::bytes::try_resize;
enum Choice { Empty, Data(ByteBuf) }
struct Packet { item: Choice, code: i32 }
struct Envelope { packet: Packet, id: i32 }
fn make() -> Envelope {
    let mut data = new();
    try_resize(&mut data, 39, 7u8);
    let value = Packet { item: Choice::Data(data), code: 2 };
    return Envelope { packet: value, id: 1 };
}
fn main() -> i32 {
    let mut envelope = make();
    let value = envelope.packet;
    let id = envelope.id;
    envelope.packet = Packet { item: Choice::Empty, code: 0 };
    let payload = value.item;
    match payload {
        Choice::Empty => { return -1; },
        Choice::Data(bytes) => { return len(&bytes) + value.code + id; },
    }
}
"#;

const MOVE_VECTORS: &str = r#"
use alloc::vec::Vec;
use alloc::vec::new;
use alloc::vec::try_reserve;
use alloc::vec::push_reserved;
use alloc::vec::pop_last;
use alloc::bytes::new as bytes_new;
use alloc::bytes::ByteBuf;
use alloc::bytes::try_resize;
use alloc::bytes::len;
struct Packet { data: ByteBuf, n: i32 }
fn load(n: i32) -> ByteBuf {
    let mut b = bytes_new();
    try_resize(&mut b, n, 3u8);
    return b;
}
enum Choice { Data(ByteBuf), Missing }
struct Bag { rows: Vec<Packet>, extras: Vec<Choice> }
fn packets() -> Vec<Packet> {
    let mut q = new::<Packet>();
    try_reserve(&mut q, 2);
    push_reserved(&mut q, Packet { data: load(256), n: 1 });
    push_reserved(&mut q, Packet { data: load(20), n: 2 });
    return q;
}
fn extras() -> Vec<Choice> {
    let mut q = new::<Choice>();
    try_reserve(&mut q, 2);
    push_reserved(&mut q, Choice::Data(load(20)));
    push_reserved(&mut q, Choice::Missing);
    return q;
}
fn main() -> i32 {
    let mut bag = Bag { rows: packets(), extras: extras() };
    for i in 0..45 {
        let mut queue = bag.rows;
        let top = pop_last(&mut queue);
        if len(&top.data) != 20 { return -3; }
        bag.rows = packets();
    }
    let mut more = bag.extras;
    let item = pop_last(&mut bag.rows);
    let skip = pop_last(&mut more);
    match pop_last(&mut more) {
        Choice::Missing => { return -1; },
        Choice::Data(bytes) => { return len(&bytes) + item.n + len(&item.data); },
    }
}
"#;

const MOVE_OPTION: &str = r#"
use alloc::bytes::ByteBuf;
use alloc::bytes::try_resize;
use alloc::bytes::new;
use alloc::bytes::len;
enum Option<T> { None, Some(T) }
struct Record { value: Option<ByteBuf>, extra: ByteBuf }
fn data(n: i32) -> ByteBuf {
    let mut b = new();
    try_resize(&mut b,n,9u8);
    return b;
}
fn take(r: Record) -> Option<i32> {
    let bytes = r.value?;
    return Option::Some(len(&bytes) + len(&r.extra));
}
fn main() -> i32 {
    for i in 0..64 {
        match take(Record { value: Option::<ByteBuf>::None, extra: data(512) }) {
            Option::None => {},
            Option::Some(n) => { return -1; },
        }
    }
    match take(Record { value: Option::Some(data(22)), extra: data(20) }) {
        Option::None => { return -2; },
        Option::Some(n) => { return n; },
    }
}
"#;

#[cfg(target_os = "linux")]
const MOVE_FILES: &str = r#"
use std::fs::try_open_locked;
use std::fs::OpenResult;
use std::fs::File;
struct Guard { file: File }
fn available(path: &[u8]) -> bool {
    match try_open_locked(&*path) {
        OpenResult::Opened(handle) => { return true; },
        OpenResult::Error(code) => { return false; },
        OpenResult::MemoryLimit => { return false; },
        OpenResult::AllocationFailed => { return false; },
    }
}
struct Pair { left: Guard, right: Guard }
fn extract(pair: Pair) -> File { return pair.left.file; }
fn main() -> i32 {
    let a = b"a.bin";
    let b = b"b.bin";
    match try_open_locked(&a) {
        OpenResult::Opened(first) => {
            match try_open_locked(&b) {
                OpenResult::Opened(second) => {
                    let keep = extract(Pair { left: Guard { file: first }, right: Guard { file: second } });
                    if available(&a) { return -1; }
                    if !available(&b) { return -2; }
                    return 42;
                },
                OpenResult::Error(code) => { return -3; },
                OpenResult::MemoryLimit => { return -4; },
                OpenResult::AllocationFailed => { return -5; },
            }
        },
        OpenResult::Error(code) => { return -6; },
        OpenResult::MemoryLimit => { return -7; },
        OpenResult::AllocationFailed => { return -8; },
    }
}
"#;

const PARTIAL_MOVES: &[(&str, &str)] = &[
    ("fields", MOVE_FIELDS),
    ("arrays", MOVE_ARRAYS),
    ("nested", MOVE_NESTED),
    ("branch", MOVE_BRANCH),
    ("generic", MOVE_GENERIC),
    ("reassign", MOVE_REASSIGN),
    ("nested generic", MOVE_NESTED_GENERIC),
    ("bytes", MOVE_BYTES),
    ("enums", MOVE_ENUMS),
    ("packet", MOVE_PACKET),
    ("vectors", MOVE_VECTORS),
    ("option", MOVE_OPTION),
    #[cfg(target_os = "linux")]
    ("files", MOVE_FILES),
];

#[test]
fn partial_moves_keep_siblings_and_restore_complete_values() {
    run_field_programs(PARTIAL_MOVES, &["interpreter"]);
    Project::new("struct C{} struct R{c:C} fn f(r:R)->C{return r.c;}fn main()->i32{let c=f(R{c:C{}});return 42;}").run("42\n");
    Project::new("struct R{a:[i32;1]} fn f(r:R)->[i32;1]{return r.a;}fn main()->i32{let a=f(R{a:[42]});return a[0];}").run("42\n");
}

#[test]
#[ignore = "requires LLVM 19.1.7"]
fn partial_moves_native_profiles_have_identical_results_and_cleanup() {
    run_field_programs(PARTIAL_MOVES, &["dev", "release"]);
}

#[test]
fn partial_moves_block_overlapping_paths_including_loop_backedges() {
    let types = "struct P{x:i32}struct Pair{first:P,second:P}struct R{head:Pair,tail:P}";
    let init = "let mut p=Pair{first:P{x:20},second:P{x:22}};";
    let nested = "let mut r=R{head:p,tail:P{x:1}};";
    for body in [
        "let a=p.first;return p.first.x;",
        "let a=p.first;let b=p.first;return b.x;",
        "let a=p.first;let b=p;return b.second.x;",
        "let a=p.first;let b=&p;return b.second.x;",
        "let a=p.first;let b=&mut p.first;return b.x;",
        "let a=p.first;p.first.x=1;return 0;",
        "if true{let a=p.first;}return p.first.x;",
        "for i in 0..2{let a=p.first;}return 42;",
        "for i in 0..2{let a=p.first;if true {continue;}p.first=a;}return 42;",
        "for i in 0..2{let a=p.first;if true {break;}p.first=a;}return p.first.x;",
        "let a=p.first;let Pair{second,..}=p;return second.x;",
    ] {
        let s = format!("{types}fn main()->i32{{{init}{body}}}");
        let message = Project::new(&s).reject("E0310", "ownership");
        assert!(
            message.contains("field that has been moved") && message.contains("field moved here"),
            "{message}"
        );
    }
    for body in [
        "let a=r.head;let b=r.head.first;return b.x;",
        "let a=r.head;r.head.first=P{x:0};return 0;",
        "let a=r.head.first;let b=r.head;return b.second.x;",
        "let a=r.head.first;let b=&r.head;return b.second.x;",
        "let a=r.head.first;let b=r.head.second;r.head.first=a;let next=r;return next.tail.x;",
    ] {
        let s = format!("{types}fn main()->i32{{{init}{nested}{body}}}");
        Project::new(&s).reject("E0310", "ownership");
    }
    for body in [
        "let a=&p.first;let b=p.first;return b.x;",
        "let a=&mut p;let b=p.first;return b.x;",
    ] {
        let s = format!("{types}fn main()->i32{{{init}{body}}}");
        Project::new(&s).reject("E0311", "ownership");
    }
    for (parameters, call, code) in [
        ("a:P,b:&Pair", "p.first,&p", "E0310"),
        ("a:&Pair,b:P", "&p,p.first", "E0311"),
        ("a:&P,b:P", "&p.first,p.first", "E0311"),
    ] {
        let s=format!("{types}fn take({parameters})->i32{{return 0;}}fn main()->i32{{{init}return take({call});}}");
        Project::new(&s).reject(code, "ownership");
    }
    Project::new(&format!(
        "{types}fn read(x:Pair)->Pair{{let a=x.first;return x;}}fn main()->i32{{return 0;}}"
    ))
    .reject("E0310", "ownership");
}

#[test]
fn partial_moves_in_uncalled_generic_functions_join_both_branch_and_loop_exits() {
    let setup = "struct P<T>{x:T,y:T}fn run<T>(pair:P<T>,item:T,flag:bool)->T{let mut p=pair;";
    for body in [
        "let a=p.x;return p.x;",
        "let a=p.x;let h=&p;return p.y;",
        "let a=&p;let b=p.x;return b;",
        "if flag{let a=p.x;}return p.x;",
        "while flag{let a=p.x;}return p.y;",
        "while flag{let a=p.x;if flag {continue;}p.x=a;}return p.y;",
        "while flag{let a=p.x;if flag {break;}p.x=a;}return p.x;",
        "if flag{let a=p.x;}else{let b=p.y;}p.x=item;return p.y;",
        "let a=p.x;p.x=p.y;return p.y;",
    ] {
        let s = format!("{setup}{body}}}fn main()->i32{{return 0;}}");
        Project::new(&s).reject("E0300", "generics");
    }
    for body in [
        "let a=p.x;let b=p.y;p.y=b;p.x=a;return p.x;",
        "if flag{let a=p.x;}else{let b=p.y;}p.x=item;return p.x;",
        "for i in 0..3{let a=p.x;p.x=a;}return p.x;",
        "let a=p.x;let b=&p.y;return a;",
    ] {
        let s = format!("{setup}{body}}}fn main()->i32{{return 42;}}");
        Project::new(&s).run("42\n");
    }
}

mod borrowed_results {
    use super::*;

    const SELECTORS: &str = r#"
struct Point { x: i32 }
struct Pair { left: Point, right: Point }
fn left(pair: &Pair) -> &Point { return &pair.left; }
fn right(pair: &mut Pair) -> &mut Point { return &mut pair.right; }
fn add(pair: &mut Pair) -> () {
    let a = left(&*pair);
    let b = right(&mut *pair);
    b.x = b.x + a.x;
    return;
}
fn main() -> i32 {
    let mut pair = Pair { left: Point { x: 2 }, right: Point { x: 0 } };
    for i in 0..21 { add(&mut pair); }
    let other = pair.left;
    let result = right(&mut pair);
    return result.x;
}
"#;

    const NESTED: &str = r#"
struct P { x: i32 }
struct Pair { first: P, last: P }
struct Wrap<T> { item: T }
fn same<T>(v: &Wrap<T>) -> &Wrap<T> { return &*v; }
fn first(v: &Wrap<Pair>) -> &P { return &v.item.first; }
fn main() -> i32 {
    let w = Wrap { item: Pair { first: P { x: 21 }, last: P { x: 0 } } };
    let p = same(&w);
    let a = first(&*p);
    let b = first(&w);
    return a.x + b.x;
}
"#;

    const BUFFER: &str = r#"
use alloc::bytes::ByteBuf;
use alloc::bytes::new;
use alloc::bytes::try_resize;
use alloc::bytes::len;
struct Packet { bytes: ByteBuf, code: i32 }
fn data(p: &mut Packet) -> &mut ByteBuf { return &mut p.bytes; }
fn main() -> i32 {
    let mut p = Packet { bytes: new(), code: 2 };
    for i in 0..41 {
        let buf = data(&mut p);
        if i == 0 { continue; }
        try_resize(&mut *buf, i, 7u8);
    }
    return len(&p.bytes) + p.code;
}
"#;
    const THROUGH_ARGUMENT: &str = r#"
struct Point { x: i32 }
struct Pair { left: Point, right: Point }
struct Row { pair: Pair, offset: Point }
struct Table { active: Row }
fn first(pair: &mut Pair) -> &mut Point { return &mut pair.left; }
fn same(p: &Point) -> &Point { return &*p; }
fn increment(row: &mut Row) -> () {
    let p = first(&mut *row.pair);
    let q = same(&*row.pair.right);
    p.x = p.x + q.x;
    return;
}
fn main() -> i32 {
    let mut t = Table { active: Row {
        pair: Pair { left: Point { x: 17 }, right: Point { x: 3 } },
        offset: Point { x: 22 }
    } };
    increment(&mut t.active);
    let p = first(&mut t.active.pair);
    let q = same(&t.active.offset);
    p.x = p.x + q.x;
    return p.x;
}
"#;

    const FIELD_BUFFER: &str = r#"
use alloc::bytes::ByteBuf;
use alloc::bytes::new;
use alloc::bytes::try_resize;
use alloc::bytes::len;
struct Packet { bytes: ByteBuf, code: i32 }
struct Frame { head: Packet, tail: Packet }
fn data(p: &mut Packet) -> &mut ByteBuf { return &mut p.bytes; }
fn main() -> i32 {
    let mut f = Frame {
        head: Packet { bytes: new(), code: 2 },
        tail: Packet { bytes: new(), code: 3 }
    };
    let tail = f.tail;
    for i in 0..41 {
        let b = data(&mut f.head);
        if i == 0 { continue; }
        try_resize(&mut *b, i, 7u8);
    }
    return len(&f.head.bytes) + f.head.code + tail.code - 3;
}
"#;
    const GENERIC_ARGUMENT: &str = r#"
struct P { n:i32 }
struct Boxed<T>{ item:T }
struct Frame{ box1:Boxed<P>, box2:Boxed<P> }
fn get<T>(v:&Boxed<T>) -> &T { return &v.item; }
fn change<T>(v:&mut Boxed<T>) -> &mut T { return &mut v.item; }
fn main()->i32{
    let mut frame=Frame{box1:Boxed {item:P{n:20}},box2:Boxed {item:P{n:22}}};
    let left=change(&mut frame.box1);
    let right=get::<P>(&frame.box2);
    left.n=left.n+right.n;
    return left.n;
}
"#;
    const CASES: &[(&str, &str)] = &[
        ("field argument", THROUGH_ARGUMENT),
        ("generic argument", GENERIC_ARGUMENT),
        ("field buffer", FIELD_BUFFER),
        ("selectors", SELECTORS),
        ("nested", NESTED),
        ("buffer", BUFFER),
    ];

    #[test]
    fn returned_loans_end_with_the_callers_scope() {
        run_field_programs(CASES, &["interpreter"]);
    }

    #[test]
    #[ignore = "requires LLVM 19.1.7"]
    fn returned_loans_native_profiles_preserve_ownership_and_cleanup() {
        run_field_programs(CASES, &["dev", "release"]);
    }

    #[test]
    fn returned_loans_check_the_declaring_module_and_public_visibility() {
        let lib = "pub struct P{pub x:i32}pub struct H{item:P}\
            pub fn make()->H{return H{item:P{x:42}};}pub fn get(h:&H)->&P{return &h.item;}";
        let p=Project::new("mod state;fn main()->i32{let h=crate::state::make();let p=crate::state::get(&h);return p.x;}");
        fs::write(p.0.join("state.ox"), lib).unwrap();
        p.run("42\n");
        fs::write(
            p.0.join("state.ox"),
            lib.replace("pub struct P", "struct P"),
        )
        .unwrap();
        p.reject("E0207", "resolve");
        fs::write(p.0.join("state.ox"), lib).unwrap();
        fs::write(p.0.join("main.ox"),"mod state;fn bad(h:&crate::state::H)->&crate::state::P{return &h.item;}fn main()->i32{return 0;}").unwrap();
        p.reject("E0206", "type");
    }

    #[test]
    fn returned_loans_reject_unrelated_origins_and_hidden_side_effects() {
        let types = "struct P{x:i32}struct Q{x:i32}struct H<T>{item:T}";
        for bad in [
            "fn bad(p:&P)->&P{let local=P{x:0};return &local;}",
            "fn bad(p:&P)->&P{return &missing;}",
            "fn bad<T>(h:&H<T>)->&T{let n=0;return &h.item;}",
            "fn bad<T>(h:&H<T>)->&H<T>{return h;}",
            "fn bad<T>(h:&mut H<T>)->&T{return &h.item;}",
            "fn bad(p:&mut P)->&mut P{p.x=42;return &mut p;}",
            "fn bad(p:&P)->&P{if true{return &p;}return &p;}",
        ] {
            Project::new(&format!("{types}{bad}fn main()->i32{{return 0;}}"))
                .reject("E0312", "resolve");
        }
        Project::new(
            "struct P{x:i32}struct Q{x:i32}fn bad(p:&P)->&Q{return &p;}fn main()->i32{return 0;}",
        )
        .reject("E0300", "type");
    }

    #[test]
    fn returned_loans_reject_overlaps_before_and_after_the_call() {
        let head = "struct P{x:i32}struct R{a:P,b:P}fn get(r:&R)->&P{return &r.a;}\
            fn edit(r:&mut R)->&mut P{return &mut r.a;}\
            fn main()->i32{let mut r=R{a:P{x:20},b:P{x:22}};";
        for (body, code) in [
            ("let p=get(&r);r.a.x=1;return p.x;", "E0311"),
            ("let p=edit(&mut r);let q=get(&r);return q.x;", "E0311"),
            ("let p=&r.a;let q=edit(&mut r);return q.x;", "E0311"),
            ("let p=get(&r);let old=r;return p.x;", "E0311"),
            ("let p=edit(&mut r);r.a=P{x:0};return p.x;", "E0311"),
            ("let p=get(&r);p.x=1;return p.x;", "E0313"),
            ("let p=r.a;let other=get(&r);return other.x;", "E0310"),
        ] {
            Project::new(&format!("{head}{body}}}")).reject(code, "ownership");
        }
        Project::new(&format!("{head}get(&r);return 0;}}")).reject("E0312", "type");
    }

    #[test]
    fn returned_fields_check_the_argument_and_result_in_their_own_modules() {
        let public = "pub struct P{pub x:i32}pub struct H{item:P}pub struct Row{pub h:H}\
            pub fn make()->Row{return Row{h:H{item:P{x:42}}};}\
            pub fn select(h:&H)->&P{return &h.item;}";
        let p=Project::new("mod state;fn main()->i32{let row=crate::state::make();let p=crate::state::select(&row.h);return p.x;}");
        fs::write(p.0.join("state.ox"), public).unwrap();
        p.run("42\n");
        fs::write(p.0.join("state.ox"), public.replace("pub h:H", "h:H")).unwrap();
        p.reject("E0206", "type");
    }

    #[test]
    fn returned_field_arguments_cannot_hide_conflicting_loans_or_moves() {
        let head = "struct P{x:i32}struct R{a:P,b:P}struct T{r:R,p:P}\
            fn get(r:&R)->&P{return &r.a;}fn edit(r:&mut R)->&mut P{return &mut r.a;}\
            fn main()->i32{let mut t=T{r:R{a:P{x:1},b:P{x:2}},p:P{x:3}};";
        for (body, code, stage) in [
            (
                "let p=get(&t.r);t.r.a.x=1;return p.x;",
                "E0311",
                "ownership",
            ),
            (
                "let p=edit(&mut t.r);let q=get(&t.r);return q.x;",
                "E0311",
                "ownership",
            ),
            (
                "let p=&t.r.a;let q=edit(&mut t.r);return q.x;",
                "E0311",
                "ownership",
            ),
            (
                "let p=get(&t.r);let q=t.r;return p.x;",
                "E0311",
                "ownership",
            ),
            (
                "let p=t.r;let q=get(&t.r);return q.x;",
                "E0310",
                "ownership",
            ),
            ("let p=get(&t.r);p.x=1;return p.x;", "E0313", "ownership"),
            ("let p=edit(&t.r);return p.x;", "E0300", "type"),
            ("let p=get(&t.p);return p.x;", "E0300", "type"),
            ("let p=get(&t.r.a.x);return p.x;", "E0300", "type"),
            ("let p=get(&t.missing);return p.x;", "E0305", "type"),
        ] {
            Project::new(&format!("{head}{body}}}")).reject(code, stage);
        }
    }

    #[test]
    fn inferred_field_arguments_preserve_permissions_and_partial_moves() {
        for (before, after, code, stage) in [
            (
                "let left=change(&mut frame.box1);",
                "let r=&frame;let left=change(&mut *r.box1);",
                "E0300",
                "generics",
            ),
            (
                "left.n=left.n+right.n;",
                "frame.box1=Boxed {item:P{n:0}};",
                "E0311",
                "ownership",
            ),
            ("left=change(", "left=change::<bool>(", "E0300", "generics"),
            (
                "let right=",
                "let prior=frame.box2.item;let right=",
                "E0310",
                "ownership",
            ),
        ] {
            assert_eq!(GENERIC_ARGUMENT.matches(before).count(), 1);
            Project::new(&GENERIC_ARGUMENT.replace(before, after)).reject(code, stage);
        }
    }

    #[test]
    fn borrowed_field_arguments_keep_comments_and_generic_types_when_formatted() {
        let p = Project::new(&GENERIC_ARGUMENT.replace("frame.box1", "frame /* keep */ . box1"));
        let formatted = p.command("fmt").output().unwrap();
        assert!(formatted.status.success(), "{formatted:?}");
        assert!(String::from_utf8_lossy(&formatted.stdout).contains("/* keep */"));
        fs::write(p.0.join("main.ox"), &formatted.stdout).unwrap();
        p.run("42\n");
        assert_eq!(p.command("fmt").output().unwrap().stdout, formatted.stdout);
    }

    #[test]
    fn returned_loans_round_trip_through_the_formatter() {
        let p = Project::new(&NESTED.replace("&v.item.first", "&v /* keep */ . item . first"));
        let formatted = p.command("fmt").output().unwrap();
        assert!(formatted.status.success(), "{formatted:?}");
        assert!(String::from_utf8_lossy(&formatted.stdout).contains("/* keep */"));
        fs::write(p.0.join("main.ox"), &formatted.stdout).unwrap();
        p.run("42\n");
        assert_eq!(p.command("fmt").output().unwrap().stdout, formatted.stdout);
    }
}
