use std::{
    fs,
    path::PathBuf,
    process::Command,
    sync::atomic::{AtomicUsize, Ordering},
};
static NEXT: AtomicUsize = AtomicUsize::new(0);
struct Input(PathBuf);
impl Input {
    fn new(source: &str) -> Self {
        let p = Self(std::env::temp_dir().join(format!(
            "oxid-local-references-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        )));
        fs::create_dir(&p.0).unwrap();
        fs::write(p.0.join("main.ox"), source).unwrap();
        p
    }
    fn invoke(&self, args: &[&str]) -> std::process::Output {
        Command::new(env!("CARGO_BIN_EXE_oxid"))
            .current_dir(&self.0)
            .args(args)
            .env("OXID_CACHE_DIR", self.0.join("cache"))
            .output()
            .unwrap()
    }
}
impl Drop for Input {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
const FILE_FIELD_SAMPLE: &str = r#"use std::fs::File;use std::fs::create;use std::fs::OpenResult;use std::fs::write_some;use std::io::WriteSomeStatus;
struct Output{file:File,extra:i32}
fn main()->i32{let path=b"local-field-output.bin";let opened_file=create(&path);match opened_file{
OpenResult::Opened(opened)=>{let mut result=Output{file:opened,extra:40};let writer=&mut result.file;let bytes=b"ok";
let written=write_some(&mut *writer,&bytes);match written{WriteSomeStatus::Written(count)=>{return result.extra+count;},WriteSomeStatus::Error(code)=>{return -1;},}},
OpenResult::Error(code)=>{return -2;},OpenResult::AllocationFailed=>{return -3;},OpenResult::MemoryLimit=>{return -4;},}}"#;

fn samples() -> [(&'static str, &'static [u8]); 61] {
    [
        ("struct Cell<T>{value:T} fn main()->i32{let value=Cell{value:42};let r=&value;return r.value;}",b"42\n"),
        ("struct Value{x:i32} fn main()->i32{let value=Value{x:42};let r=&value;let copy=r.x;return copy;}",b"42\n"),
        ("struct Value{x:i32} fn read(v:&Value)->i32{return v.x;} fn main()->i32{let value=Value{x:21};let a=&value;let b=&value;return read(&*a)+b.x;}",b"42\n"),
        ("struct Value{x:i32} fn bump(v:&mut Value)->(){v.x=v.x+1;return;} fn main()->i32{let mut value=Value{x:40};let r=&mut value;bump(&mut *r);r.x=r.x+1;return r.x;}",b"42\n"),
        ("struct Value{x:i32} fn main()->i32{let mut value=Value{x:1};let parent=&mut value;if true{let child=&mut *parent;child.x=42;}return parent.x;}",b"42\n"),
        ("struct Value{x:i32} fn main()->i32{let mut value=Value{x:39};let mut i=0;while i<3{let r=&mut value;r.x=r.x+1;i=i+1;}return value.x;}",b"42\n"),
        ("fn main()->i32{let mut values:[i32;3]=[10,20,30];if true{let r=&mut values;r[1]=42;return r[1];}return 0;}",b"42\n"),
        ("struct Value{x:i32} fn relay(v:&Value)->i32{let r=&*v;return r.x;} fn main()->i32{let value=Value{x:42};let r:&Value=&value;return relay(&*r);}",b"42\n"),
        ("use alloc::bytes::new;use alloc::bytes::try_push;use alloc::bytes::len;fn main()->i32{let mut bytes=new();if true{let r=&mut bytes;try_push(&mut *r,42u8);}return len(&bytes);}",b"1\n"),
        ("struct Value{x:i32} fn main()->i32{let mut value=Value{x:40};while true{let r=&mut value;r.x=42;break;}return value.x;}",b"42\n"),
        ("struct Value{x:i32} fn main()->i32{let mut value=Value{x:39};let mut i=0;while i<3{let r=&mut value;r.x=r.x+1;i=i+1;continue;}return value.x;}",b"42\n"),
        ("struct Value{x:i32} fn main()->i32{let mut value=Value{x:0};if false{let r=&mut value;r.x=7;}else{let r=&mut value;r.x=42;}return value.x;}",b"42\n"),
        ("struct Value{x:i32} fn read(v:&mut Value)->i32{let a=&mut *v;if true{let b=&*a;return b.x;}return 0;}fn main()->i32{let mut value=Value{x:42};return read(&mut value);}",b"42\n"),
        ("struct Value{x:i32} fn consume(v:Value)->i32{return v.x;}fn main()->i32{let value=Value{x:42};if true{let r=&value;let x=r.x;}return consume(value);}",b"42\n"),
        ("struct Value{x:i32} fn main()->i32{let value=Value{x:21};let a=&value;let b=&*a;return b.x+value.x;}",b"42\n"),
        ("struct Cell<T>{value:T}fn read<T:Copy>(cell:&Cell<T>)->T{let r=&*cell;return r.value;}fn main()->i32{let cell=Cell{value:42};return read(&cell);}",b"42\n"),
        ("enum Choice{No,Yes}struct Value{x:i32}fn main()->i32{let mut value=Value{x:0};let choice=Choice::Yes;match choice{Choice::No=>{let r=&mut value;r.x=1;},Choice::Yes=>{let r=&mut value;r.x=42;},}return value.x;}",b"42\n"),
        ("struct Cell<T>{value:T,n:i32}fn update<T>(cell:&mut Cell<T>)->i32{let current=&mut *cell;current.n=42;return current.n;}fn main()->i32{let mut cell=Cell{value:true,n:0};return update(&mut cell);}",b"42\n"),
        ("struct Part{n:i32}struct Pair{left:Part,right:Part}fn bump(part:&mut Part)->(){part.n=part.n+1;return;}fn main()->i32{let mut pair=Pair{left:Part{n:19},right:Part{n:21}};if true{let left=&mut pair.left;let right=&mut pair.right;bump(&mut *left);right.n=22;}return pair.left.n+pair.right.n;}",b"42\n"),
        ("struct Part{n:i32}struct Middle{part:Part}struct Root{middle:Middle}fn main()->i32{let mut root=Root{middle:Middle{part:Part{n:40}}};let whole=&mut root;if true{let selected=&mut *whole.middle.part;selected.n=42;}return whole.middle.part.n;}",b"42\n"),
        ("struct Part{n:i32}struct Pair{left:Part,right:Part}fn main()->i32{let mut pair=Pair{left:Part{n:20},right:Part{n:0}};let left:&Part=&pair.left;pair.right.n=22;return left.n+pair.right.n;}",b"42\n"),
        ("struct Part{n:i32}struct Wrap{part:Part}fn main()->i32{let mut root=Wrap{part:Part{n:39}};let mut i=0;while i<3{let child=&mut root.part;child.n=child.n+1;i=i+1;continue;}let last=&root.part;return last.n;}",b"42\n"),
        ("struct Part{n:i32}struct Root{part:Part}fn read<T>(root:&Root)->i32{let selected=&*root.part;return selected.n;}fn main()->i32{let root=Root{part:Part{n:42}};return read::<bool>(&root);}",b"42\n"),
        ("struct Part{n:i32}struct Middle{part:Part}struct Pair{left:Middle,right:Middle}fn main()->i32{let mut pair=Pair{left:Middle{part:Part{n:1}},right:Middle{part:Part{n:2}}};let left=&mut pair.left;let right=&mut pair.right;let a=&mut *left.part;let b=&mut *right.part;a.n=20;b.n=22;return a.n+b.n;}",b"42\n"),
        ("struct Samples{first:[i64;2],tail:i32}fn main()->i32{let mut data=Samples{first:[0i64,40i64],tail:1};let view=&mut data.first;let tail=data.tail;view[1]=view[1]+tail.to_i64();let result=view[1];return result.to_i32_checked()+data.tail;}",b"42\n"),
        (r#"use alloc::bytes::ByteBuf;use alloc::bytes::GrowStatus;use alloc::bytes::new;use alloc::bytes::try_push;use alloc::bytes::len;
struct Buffers{left:ByteBuf,right:ByteBuf}
fn grow(buf:&mut ByteBuf,value:u8)->bool{let result=try_push(&mut *buf,value);match result{GrowStatus::Ok=>{return true;},GrowStatus::CapacityOverflow=>{return false;},GrowStatus::AllocationFailed=>{return false;},GrowStatus::MemoryLimit=>{return false;},}}
fn first(buf:&[u8])->i32{let value=buf[0];return value.to_i32();}
fn main()->i32{let mut pair=Buffers{left:new(),right:new()};let left=&mut pair.left;let right=&mut pair.right;for i in 0..128{if !grow(&mut *left,20u8)||!grow(&mut *right,22u8){return -1;}}if len(&*left)!=128||len(&*right)!=128{return -2;}return first(&*left)+first(&*right);}"#,b"42\n"),
        (r#"use alloc::vec::Vec;use alloc::vec::new;use alloc::vec::try_push;use alloc::vec::GrowStatus;
struct Samples{values:Vec<i64>}
fn main()->i32{let mut data=Samples{values:new::<i64>()};let view=&mut data.values;
let pushed=try_push(&mut *view,41i64);match pushed{GrowStatus::Ok=>{},GrowStatus::CapacityOverflow=>{return -1;},GrowStatus::AllocationFailed=>{return -2;},GrowStatus::MemoryLimit=>{return -3;},}
view[0]=view[0]+1i64;let long=view[0];return long.to_i32_checked();}"#,b"42\n"),
        (r#"use alloc::vec::Vec;use alloc::vec::new;use alloc::vec::try_push;use alloc::vec::GrowStatus;
#[derive(Copy)]struct Point{x:i32,y:i32}struct Points{values:Vec<Point>}
fn main()->i32{let mut points=Points{values:new::<Point>()};let view=&mut points.values;
let pushed=try_push(&mut *view,Point{x:19,y:21});match pushed{GrowStatus::Ok=>{},GrowStatus::CapacityOverflow=>{return -1;},GrowStatus::AllocationFailed=>{return -2;},GrowStatus::MemoryLimit=>{return -3;},}
let before=view[0];view[0]=Point{x:99,y:23};let after=view[0];return before.x+after.y;}"#,b"42\n"),
        ("fn main()->i32{let a=[0,19,23,7];let r=&a[1..3];return r[0]+r[1];}",b"42\n"),
        ("fn main()->i32{let mut a=[1,3,37,8];if true{let r:&mut [i32]=&mut a[1..3];r[1]=r[0]+r[1]+r.len();}return a[2];}",b"42\n"),
        ("use alloc::vec::new;use alloc::vec::try_push;#[derive(Copy)]struct Point{x:i32}fn main()->i32{let mut v=new::<Point>();try_push(&mut v,Point{x:0});try_push(&mut v,Point{x:41});let r:&mut [Point]=&mut v[1..2];let p=r[0];r[0]=Point{x:p.x+r.len()};let q=r[0];return q.x;}",b"42\n"),
        ("use alloc::bytes::new;use alloc::bytes::try_push;fn main()->i32{let mut b=new();try_push(&mut b,0u8);try_push(&mut b,40u8);let r=&mut b[1..2];r[0]=r[0]+1u8;let n=r[0];return n.to_i32()+r.len();}",b"42\n"),
        ("use alloc::bytes::new;use alloc::bytes::try_push;fn main()->i32{let mut b=new();try_push(&mut b,7u8);try_push(&mut b,8u8);try_push(&mut b,42u8);let r=&b[1..3];let s=&*r[1..2];let n=s[0];return n.to_i32();}",b"42\n"),
        ("struct Pair{data:[i32;3],extra:i32}fn main()->i32{let mut p=Pair{data:[1,2,40],extra:0};let data:&mut [i32]=&mut p.data;let r=&mut *data[1..3];p.extra=2;r[1]=r[1]+p.extra;return r[1];}",b"42\n"),
        ("fn main()->i32{let mut i=1;let a=[0,41,7];let r=&a[i..i+1];i=2;return r[0]+r.len();}",b"42\n"),
        ("fn main()->i32{let mut a=[0,0,40];let base=&mut a[1..3];if true{let r=&mut *base[1..2];r[0]=r[0]+1;}return base[1]+1;}",b"42\n"),
        ("fn main()->i32{let a=[0,0,42,0];let r=&a[1..4];let child=&*r[1..2];return child[0];}",b"42\n"),
        ("fn choose(a:&mut [i32],n:i32)->i32{let r=&mut *a[n..n+1];r[0]=r[0]+1;return r[0];}fn main()->i32{let mut a=[0,0,41,0];return choose(&mut a[1..4],1);}",b"42\n"),
        ("fn main()->i32{let a=[0,42];let r=&a[2..2];return a[1]+r.len();}",b"42\n"),
        ("fn main()->i32{let mut a=[0,38];for i in 0..6{let r=&mut a[1..2];if i==1{continue;}if i==5{break;}r[0]=r[0]+1;}return a[1];}",b"42\n"),
        ("fn first<T:Copy>(v:&[T])->T{let r:&[T]=&*v[1..2];return r[0];}fn main()->i32{let a=[1,42];return first::<i32>(&a);}",b"42\n"),
        ("fn add(v:&[i32])->i32{return v[0]+v[1];}fn main()->i32{let a=[1,2,19,23,4];let r=&a[1..4];return add(&*r[1..3]);}",b"42\n"),
        ("fn main()->i32{let a=[0i64,41i64];let r=&a[1..2];let v=r[0];return v.to_i32_checked()+r.len();}",b"42\n"),
        ("use alloc::vec::new;use alloc::vec::try_push;fn main()->i32{let mut v=new::<i32>();try_push(&mut v,1);try_push(&mut v,39);if true{let r=&mut v[1..2];r[0]=r[0]+r.len();}try_push(&mut v,2);return v[1]+v[2];}",b"42\n"),
        (FILE_FIELD_SAMPLE,b"42\n"),
        ("use alloc::bytes::new;use alloc::bytes::try_push;fn add(a:&mut [u8])->i32{let s=&mut *a;let v=s[0];s[0]=v+1u8;let child=&*s;let after=child[0];return after.to_i32()+child.len();}fn main()->i32{let mut b=new();try_push(&mut b,90u8);try_push(&mut b,40u8);try_push(&mut b,20u8);let root:&mut [u8]=&mut b;return add(&mut *root[1..2]);}",b"42\n"),
        ("use alloc::bytes::new;use alloc::bytes::try_push;use alloc::bytes::ByteBuf;struct Pair{b:ByteBuf,extra:i32}fn main()->i32{let mut p=Pair{b:new(),extra:20};try_push(&mut p.b,22u8);let s:&[u8]=&p.b;let b=s[0];return p.extra+b.to_i32();}",b"42\n"),
        ("use alloc::bytes::new;use alloc::bytes::try_push;fn empty(a:&[u8])->i32{let s=&*a;return s.len();}fn main()->i32{let mut b=new();try_push(&mut b,3u8);let root:&[u8]=&b;return 42+empty(&*root[1..1]);}",b"42\n"),
        ("fn head<T:Copy>(values:&[T])->T{let local:&[T]=&*values;return local[0];}fn main()->i32{let a=[42,0];return head::<i32>(&a);}",b"42\n"),
        ("use alloc::vec::new;use alloc::vec::try_push;fn main()->i32{let mut v=new::<i32>();try_push(&mut v,40);if true{let s:&mut [i32]=&mut v;s[0]=s[0]+1;}try_push(&mut v,1);return v[0]+v[1];}",b"42\n"),
        ("fn inner(a:&mut [i32])->i32{if true{let b=&mut *a;b[0]=42;return b[0];}return 0;}fn main()->i32{let mut a=[0,0];let v:&mut [i32]=&mut a;let n=inner(&mut *v[1..2]);return v[1]+n-42;}",b"42\n"),
        ("fn main()->i32{let a=[20,22];let view:&[i32]=&a;let other=&*view;return view[0]+other[1];}",b"42\n"),
        ("fn main()->i32{let mut a=[1,41];if true{let view:&mut [i32]=&mut a;view[0]=view[1]+1;}return a[0];}",b"42\n"),
        ("fn sum(values:&[i32])->i32{let r=&*values;return r[0]+r[1];}fn main()->i32{let a=[0,19,23,0];return sum(&a[1..3]);}",b"42\n"),
        ("fn touch(values:&mut [i32])->(){let r=&mut *values;if true{let child=&mut *r;child[0]=40;}r[0]=r[0]+r.len();return;}fn main()->i32{let mut a=[0,0,0,0];touch(&mut a[1..3]);return a[1];}",b"42\n"),
        ("struct Row{data:[i32;2],extra:i32}fn main()->i32{let mut row=Row{data:[0,20],extra:0};let r:&mut [i32]=&mut row.data;row.extra=22;r[0]=r[1]+row.extra;return r[0];}",b"42\n"),
        ("fn size<T>(p:&[i32])->i32{let r=&*p;return r.len();}fn main()->i32{let a=[0];return 42+size::<i32>(&a[1..1]);}",b"42\n"),
        ("fn main()->i32{let mut a=[38,1];for i in 0..6{let r:&mut [i32]=&mut a;if i==1{continue;}if i==5{break;}r[0]=r[0]+1;}return a[0];}",b"42\n"),
        ("use alloc::bytes::new;use alloc::bytes::try_push;fn main()->i32{let mut b=new();try_push(&mut b,40u8);if true{let r:&mut [u8]=&mut b;r[0]=41u8;}let s:&[u8]=&b;let n=s[0];return n.to_i32()+s.len();}",b"42\n"),
        ("use alloc::vec::new;use alloc::vec::try_push;fn main()->i32{let mut v=new::<i32>();try_push(&mut v,41);let r:&mut [i32]=&mut v;r[0]=r[0]+r.len();return r[0];}",b"42\n"),
        ("use alloc::vec::Vec;use alloc::vec::new;use alloc::vec::try_push;#[derive(Copy)]struct Point{x:i32}struct Row{p:Vec<Point>}fn main()->i32{let mut v=Row{p:new::<Point>()};try_push(&mut v.p,Point{x:0});let r:&mut [Point]=&mut v.p;r[0]=Point{x:42};let p=r[0];return p.x;}",b"42\n"),
    ]
}
#[test]
fn local_references_keep_their_values_across_statements_calls_and_scopes() {
    for (source, expected) in samples() {
        let input = Input::new(source);
        let checked = input.invoke(&["check", "main.ox", "--edition=typed-preview"]);
        assert!(
            checked.status.success(),
            "{}",
            String::from_utf8_lossy(&checked.stderr)
        );
        let actual = input.invoke(&["run", "main.ox", "--edition=typed-preview"]);
        assert!(
            actual.status.success(),
            "{}",
            String::from_utf8_lossy(&actual.stderr)
        );
        assert_eq!(actual.stdout, expected);
        assert!(actual.stderr.is_empty());
        if source == FILE_FIELD_SAMPLE {
            assert_eq!(
                fs::read(input.0.join("local-field-output.bin")).unwrap(),
                b"ok"
            );
        }
    }
}
#[test]
fn local_references_reject_unavailable_owners_conflicts_and_invalid_grants() {
    for source in [
        "struct Value{x:i32} fn main()->i32{let value=Value{x:42};let r=&mut value;return r.x;}",
        "struct Value{x:i32} fn main()->i32{let mut value=Value{x:42};let r=&value;r.x=0;return r.x;}",
        "struct Value{x:i32} fn main()->i32{let mut value=Value{x:42};let a=&mut value;let b=&mut value;return a.x+b.x;}",
        "struct Value{x:i32} fn main()->i32{let value=Value{x:42};let r=&value;let moved=value;return r.x;}",
        "struct Value{x:i32} fn main()->i32{let mut value=Value{x:42};let p=&mut value;let child=&mut *p;return p.x+child.x;}",
        "struct Value{x:i32} fn main()->i32{let value=Value{x:42};if true{let r=&value;}return r.x;}",
        "struct Value{x:i32} fn main()->i32{let value=Value{x:42};let r:&mut Value=&value;return r.x;}",
        "struct Value{x:i32} fn main()->i32{let value=Value{x:42};let mut r=&value;return r.x;}",
        "struct Value{x:i32} fn main()->i32{let mut value=Value{x:42};let r=&mut value;value=Value{x:0};return r.x;}",
        "struct Value{x:i32} fn main()->i32{let value=Value{x:42};let r=&value;let b=&r;return b.x;}",
        "struct Value{x:i32} fn main()->i32{let mut value=Value{x:42};let a=&value;let b=&mut *a;return b.x;}",
        "struct A{x:i32}struct B{x:i32}fn main()->i32{let value=A{x:42};let r:&B=&value;return r.x;}",
        "struct V{x:i32}fn bad<T>(v:&mut V)->i32{let r=&*v;v.x=0;return r.x;}fn main()->i32{return 0;}",
        "struct V{x:i32}fn bad<T>()->i32{let mut v=V{x:0};let r=&v;v=V{x:1};return r.x;}fn main()->i32{return 0;}",
        "fn bad<T>(value:i32)->i32{let r=&value;return 0;}fn main()->i32{return 0;}",
        "fn bad<T>(value:&[i32])->i32{let r=&mut *value;return 0;}fn main()->i32{return 0;}",
        "fn main()->i32{let mut a=[41];let v:&mut [i32]=&a;v[0]=42;return v[0];}",
        "fn main()->i32{let a=[1];let v:&[u8]=&a;return v.len();}",
        "fn main()->i32{let a=[1];let v:&[i32]=&a;v[0]=2;return 0;}",
        "fn main()->i32{let mut a=[1];let v:&[i32]=&a;a[0]=2;return v[0];}",
        "fn main()->i32{let mut a=[1];let v:&mut [i32]=&mut a;let r=&mut *v;return v[0]+r[0];}",
        "fn main()->i32{let a=[1];let v:&[i32]=&a;let fixed:&[i32;1]=&*v;return fixed[0];}",
        "fn main()->i32{let a=[1];if true{let v:&[i32]=&a;}return v[0];}",
        "use alloc::vec::new;use alloc::vec::try_push;fn main()->i32{let mut v=new::<i32>();let s:&[i32]=&v;try_push(&mut v,3);return s.len();}",
        "use alloc::bytes::new;use alloc::bytes::try_push;fn main()->i32{let mut b=new();let s:&mut [u8]=&mut b;try_push(&mut b,1u8);return s.len();}",
        "struct X{a:[i32;2]}fn main()->i32{let mut x=X{a:[1,2]};let a:&mut [i32]=&mut x.a;let b=&x.a;return a[0]+b[0];}",
    ] {
        let actual=Input::new(source).invoke(&["check","main.ox","--edition=typed-preview"]);
        assert!(!actual.status.success(),"{source}");
        let error=String::from_utf8(actual.stderr).unwrap();
        assert!(error.contains("main.ox"),"{error}");
        assert!(!error.contains("E0500"),"{error}");
    }
}

#[test]
fn local_slices_reject_wrong_types_access_and_escaping() {
    for (source, code) in [
        ("fn main()->i32{let a=[1,2];let r=&a[true..1];return 0;}","E0300"),
        ("fn main()->i32{let a=[1,2];let r=&a[0..1u8];return 0;}","E0300"),
        ("use alloc::vec::new;use alloc::vec::try_push;fn main()->i32{let mut v=new::<i32>();try_push(&mut v,1);let r=&v[0..1];try_push(&mut v,2);return r[0];}","E0311"),
        ("fn main()->i32{let a=[0,1];let r=&a[0..1];r[0]=0;return 0;}","E0313"),
        ("fn main()->i32{let a=[0,1];let r=&a[0..1];let s=&r[0..1];return s[0];}","E0312"),
        ("fn main()->i32{let a=[1,2];let r:&[u8]=&a[0..1];return 0;}","E0300"),
        ("fn main()->i32{let a=[1,2];let r:&[i32;1]=&a[0..1];return 0;}","E0300"),
        ("fn main()->i32{let a=[1,2];let r=&mut a[0..1];return 0;}","E0304"),
        ("fn main()->i32{let mut a=[1,2];let r=&a[0..1];let s=&mut *r[0..1];return s[0];}","E0313"),
        ("fn main()->i32{let mut a=[1,2];let r=&mut a[0..1];return a[0];}","E0311"),
        ("fn main()->i32{let mut a=[1,2];let r=&a[0..1];a[0]=4;return r[0];}","E0311"),
        ("fn main()->i32{let mut a=[1,2];let r=&mut a[0..2];let s=&mut *r[0..1];r[0]=7;return s[0];}","E0311"),
        ("fn main()->i32{let a=[0];let r=&a[0..1];return r;}","E0312"),
    ] {
        let result=Input::new(source).invoke(&["check", "main.ox", "--edition=typed-preview"]);
        let error = String::from_utf8(result.stderr).unwrap();
        assert!(!result.status.success() && error.contains(&format!("error[{code}]")),"{source}: {error}");
    }
}

fn invalid_ranges() -> [(&'static str, &'static str); 14] {
    [
        ("fn main()->i32{let a=[0,1,2];let r=&a[0-1..1];return 0;}","&a[0-1..1]"),
        ("fn main()->i32{let a=[0,1,2];let r=&a[2..1];return 0;}","&a[2..1]"),
        ("fn main()->i32{let a=[0,1,2];let r=&a[0..4];return 0;}","&a[0..4]"),
        ("fn main()->i32{let mut a=[0,1,2];let x=&mut a[1..2];let r=&mut *x[0..2];return 0;}","&mut *x[0..2]"),
        ("fn main()->i32{let a=[0,1,2];let x=&a[1..1];let r=&*x[0..1];return 0;}","&*x[0..1]"),
        ("fn main()->i32{let a=[0,1,2];let x=&a[1..2];let r=&*x[2..2];return 0;}","&*x[2..2]"),
        ("fn main()->i32{let a=[0,1,2];let x=&a[0..2];let r=&*x[0..2147483647];return 0;}","&*x[0..2147483647]"),
        ("fn main()->i32{let a=[0,1,2];let x=&a[1..2];let r=x[1];return 0;}","x[1]"),
        ("fn main()->i32{let a=[0,1,2];let x=&a[2..2];let r=x[0];return 0;}","x[0]"),
        ("fn main()->i32{let a=[0,1,2];let i=1;let r=&a[2..i];return 0;}","&a[2..i]"),
        ("use alloc::vec::new;use alloc::vec::try_push;fn main()->i32{let mut v=new::<i32>();try_push(&mut v,1);let r=&v[0..2];return 0;}","&v[0..2]"),
        ("use alloc::vec::new;use alloc::vec::try_push;fn main()->i32{let mut v=new::<i32>();try_push(&mut v,1);try_push(&mut v,2);let x=&mut v[1..2];let r=&mut *x[0..2];return 0;}","&mut *x[0..2]"),
        ("use alloc::bytes::new;use alloc::bytes::try_push;fn main()->i32{let mut b=new();try_push(&mut b,1u8);try_push(&mut b,2u8);let x=&b[0..1];let r=&*x[0..2];return 0;}","&*x[0..2]"),
        ("use alloc::vec::new;use alloc::vec::try_push;#[derive(Copy)]struct Point{x:i32}fn main()->i32{let mut v=new::<Point>();try_push(&mut v,Point{x:1});let r=&v[0..2];return 0;}","&v[0..2]"),
    ]
}

fn require_bounds_error(source: &str, access: &str, result: std::process::Output) {
    let column = source.find(access).unwrap() + 1;
    let error = String::from_utf8(result.stderr).unwrap();
    assert!(
        !result.status.success() && result.stdout.is_empty(),
        "{source}"
    );
    assert!(
        error.contains("E0606") && error.contains(&format!("main.ox:1:{column}")),
        "{error}"
    );
}

#[test]
fn local_ranges_check_bounds_at_the_borrow_even_for_unused_slices() {
    for (source, access) in invalid_ranges() {
        let input = Input::new(source);
        let checked = input.invoke(&["check", "main.ox", "--edition=typed-preview"]);
        assert!(
            checked.status.success(),
            "{}",
            String::from_utf8_lossy(&checked.stderr)
        );
        require_bounds_error(
            source,
            access,
            input.invoke(&["run", "main.ox", "--edition=typed-preview"]),
        );
    }
}

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#[test]
#[ignore = "requires pinned LLVM 19.1.7"]
fn native_local_ranges_preserve_the_bounds_error_and_source_position() {
    for (source, access) in invalid_ranges() {
        let input = Input::new(source);
        fs::write(
            input.0.join("oxid.toml"),
            r#"[project]
name="ranged"
edition="typed-preview"
entry="main.ox"
[build]
entry-mode="result"
"#,
        )
        .unwrap();
        for profile in ["dev", "release"] {
            let built = input.invoke(&["build", "--profile", profile]);
            assert!(
                built.status.success(),
                "{}",
                String::from_utf8_lossy(&built.stderr)
            );
            let result = Command::new(input.0.join(".oxid/bin/ranged"))
                .env_clear()
                .current_dir(&input.0)
                .output()
                .unwrap();
            require_bounds_error(source, access, result);
        }
    }
}

#[test]
fn local_field_references_reject_overlap_and_wrong_field_types() {
    let declarations = "struct Part{n:i32}struct Pair{left:Part,right:Part}";
    for (source, diagnostic) in [
        ("fn main()->i32{let mut pair=Pair{left:Part{n:1},right:Part{n:2}};let a=&pair.left;let b=&mut pair.left;return a.n+b.n;}", "E0311"),
        ("fn main()->i32{let pair=Pair{left:Part{n:1},right:Part{n:2}};let a=&pair.left;let moved=pair;return a.n;}", "E0311"),
        ("fn reader(pair:&Pair)->i32{let a=&mut *pair.left;return a.n;}", "E0313"),
        ("fn main()->i32{let pair=Pair{left:Part{n:1},right:Part{n:2}};let field=&pair.left.n;return 0;}", "E0300"),
        ("fn main()->i32{let pair=Pair{left:Part{n:1},right:Part{n:2}};let field=&pair.unknown;return 0;}", "E0305"),
        ("fn main()->i32{let pair=Pair{left:Part{n:1},right:Part{n:2}};let field:&Pair=&pair.left;return 0;}", "E0300"),
    ] {
        let input = Input::new(&format!("{declarations}{source}"));
        let result = input.invoke(&["check", "main.ox", "--edition=typed-preview"]);
        assert!(!result.status.success(), "{source}");
        let message = String::from_utf8(result.stderr).unwrap();
        assert!(message.contains(diagnostic) && !message.contains("E0500"), "{message}");
    }
    let nested = "struct Part{n:i32}struct Middle{part:Part}struct Root{middle:Middle}fn main()->i32{let mut root=Root{middle:Middle{part:Part{n:42}}};let parent=&mut root.middle;let child=&mut *parent.part;parent.part.n=0;return child.n;}";
    let result = Input::new(nested).invoke(&["check", "main.ox", "--edition=typed-preview"]);
    assert!(!result.status.success());
    assert!(String::from_utf8_lossy(&result.stderr).contains("E0311"));
}

#[test]
fn formatting_local_references_preserves_program_results() {
    for (source, expected) in samples() {
        let input = Input::new(source);
        let formatted = input.invoke(&["fmt", "main.ox", "--edition=typed-preview"]);
        assert!(
            formatted.status.success(),
            "{}",
            String::from_utf8_lossy(&formatted.stderr)
        );
        fs::write(input.0.join("main.ox"), &formatted.stdout).unwrap();
        let checked = input.invoke(&["fmt", "main.ox", "--edition=typed-preview", "--check"]);
        assert!(
            checked.status.success(),
            "{}",
            String::from_utf8_lossy(&checked.stderr)
        );
        let result = input.invoke(&["run", "main.ox", "--edition=typed-preview"]);
        assert!(
            result.status.success(),
            "{}",
            String::from_utf8_lossy(&result.stderr)
        );
        assert_eq!(result.stdout, expected);
        assert!(result.stderr.is_empty());
    }
}

#[test]
fn local_reference_parent_chains_admit_the_bound_and_report_exhaustion() {
    for depth in [1, 4, 64, 65] {
        let mut source = String::from(
            "struct V{x:i32}fn read(v:&V)->i32{return v.x;}fn main()->i32{let v=V{x:42};let r0=&v;",
        );
        for id in 1..depth {
            source.push_str(&format!("let r{id}=&*r{};", id - 1));
        }
        source.push_str(&format!("return read(&*r{});}}", depth - 1));
        let actual = Input::new(&source).invoke(&["run", "main.ox", "--edition=typed-preview"]);
        if depth <= 64 {
            assert!(
                actual.status.success(),
                "{}",
                String::from_utf8_lossy(&actual.stderr)
            );
            assert_eq!(actual.stdout, b"42\n");
            assert!(actual.stderr.is_empty());
        } else {
            assert!(!actual.status.success());
            assert!(actual.stdout.is_empty());
            assert!(String::from_utf8_lossy(&actual.stderr).contains("E0400"));
        }
    }
}

fn capability_cases() -> Vec<(String, bool)> {
    let mut cases = Vec::new();
    for first_exclusive in [false, true] {
        for second_exclusive in [false, true] {
            for child in [false, true] {
                let acquisition = if child {
                    first_exclusive || !second_exclusive
                } else {
                    !first_exclusive && !second_exclusive
                };
                for target in ["root", "first", "second"] {
                    for write in [false, true] {
                        // Whole-value capability rules: shared siblings may read;
                        // a child suspends conflicting parent access; only an
                        // exclusive leaf may write.
                        let permission = match target {
                            "root" => !first_exclusive && !second_exclusive && !write,
                            "first" => (!child || !second_exclusive) && !write,
                            "second" => !write || second_exclusive,
                            _ => unreachable!(),
                        };
                        let first = if first_exclusive { "mut " } else { "" };
                        let second = if second_exclusive { "mut " } else { "" };
                        let source = if child { "*first" } else { "root" };
                        let action = if write {
                            format!("{target}.x=42;")
                        } else {
                            String::new()
                        };
                        cases.push((format!("struct V{{x:i32}}fn main()->i32{{let mut root=V{{x:42}};let first=&{first}root;if true{{let second=&{second}{source};{action}return {target}.x;}}return 0;}}"), acquisition && permission));
                    }
                }
            }
        }
    }
    cases
}

#[test]
fn local_reference_programs_match_independent_whole_value_capabilities() {
    let cases = capability_cases();
    assert_eq!(cases.len(), 48);
    assert_eq!(cases.iter().filter(|(_, allowed)| *allowed).count(), 10);
    for (source, allowed) in cases {
        for unused_generic in [false, true] {
            let source = if unused_generic {
                source.replace("fn main()->i32", "fn unused<T>()->i32")
                    + "fn main()->i32{return 0;}"
            } else {
                source.clone()
            };
            let input = Input::new(&source);
            for operation in ["check", "run"] {
                let result = input.invoke(&[operation, "main.ox", "--edition=typed-preview"]);
                assert_eq!(
                    result.status.success(),
                    allowed,
                    "{source}: {}",
                    String::from_utf8_lossy(&result.stderr)
                );
                if allowed {
                    assert!(result.stderr.is_empty());
                    if operation == "run" {
                        assert_eq!(
                            result.stdout,
                            if unused_generic {
                                b"0\n".as_slice()
                            } else {
                                b"42\n".as_slice()
                            }
                        );
                    }
                } else {
                    assert!(!String::from_utf8_lossy(&result.stderr).contains("E0500"));
                }
            }
        }
    }
}

#[cfg(all(
    target_os = "linux",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
#[test]
#[ignore = "requires pinned LLVM 19.1.7"]
fn local_reference_native_programs_run_after_removing_sources_and_build_storage() {
    let evidence = std::env::var_os("OXID_LOCAL_REFERENCES_NATIVE_EVIDENCE").map(|path| {
        let path = PathBuf::from(path).join(if cfg!(debug_assertions) {
            "debug"
        } else {
            "release"
        });
        assert!(
            !path.exists(),
            "evidence directory must be new: {}",
            path.display()
        );
        fs::create_dir_all(&path).unwrap();
        path
    });
    let cases = samples()
        .into_iter()
        .map(|(source, expected)| (source.to_owned(), expected))
        .chain(
            capability_cases()
                .into_iter()
                .filter(|(_, allowed)| *allowed)
                .map(|(source, _)| (source, b"42\n".as_slice())),
        );
    for (case, (source, expected)) in cases.enumerate() {
        for policy in ["bounded", "hosted"] {
            let retained = evidence.as_ref().map(|root| {
                let path = root.join(format!("case-{case}-{policy}"));
                fs::create_dir(&path).unwrap();
                fs::write(path.join("source.ox"), &source).unwrap();
                path
            });
            let input = Input::new(&source);
            fs::write(input.0.join("oxid.toml"),format!("[project]\nname=\"local-references\"\nedition=\"typed-preview\"\nentry=\"main.ox\"\n[build]\nentry-mode=\"result\"\n[execution]\npolicy=\"{policy}\"\n")).unwrap();
            let deployment = input.0.join("deployment");
            fs::create_dir(&deployment).unwrap();
            for profile in ["dev", "release"] {
                let built = input.invoke(&["build", "--profile", profile]);
                if let Some(path) = &retained {
                    fs::write(path.join(format!("build-{profile}.stdout")), &built.stdout).unwrap();
                    fs::write(path.join(format!("build-{profile}.stderr")), &built.stderr).unwrap();
                }
                assert!(
                    built.status.success(),
                    "{}",
                    String::from_utf8_lossy(&built.stderr)
                );
                fs::copy(
                    input.0.join(".oxid/bin/local-references"),
                    deployment.join(profile),
                )
                .unwrap();
            }
            fs::remove_file(input.0.join("main.ox")).unwrap();
            fs::remove_file(input.0.join("oxid.toml")).unwrap();
            for dir in ["cache", ".oxid"] {
                let p = input.0.join(dir);
                if p.exists() {
                    fs::remove_dir_all(p).unwrap();
                }
            }
            for profile in ["dev", "release"] {
                let actual = Command::new(deployment.join(profile))
                    .env_clear()
                    .current_dir(&deployment)
                    .output()
                    .unwrap();
                assert!(
                    actual.status.success(),
                    "{}",
                    String::from_utf8_lossy(&actual.stderr)
                );
                assert_eq!(actual.stdout, expected);
                assert!(actual.stderr.is_empty());
                if source == FILE_FIELD_SAMPLE {
                    let written = fs::read(deployment.join("local-field-output.bin")).unwrap();
                    assert_eq!(written, b"ok");
                    if let Some(path) = &retained {
                        fs::write(path.join(format!("{profile}-file-output.bin")), written)
                            .unwrap();
                    }
                }
                if let Some(path) = &retained {
                    let executable = path.join(profile);
                    fs::copy(deployment.join(profile), &executable).unwrap();
                    assert_eq!(&fs::read(&executable).unwrap()[..4], b"\x7fELF");
                    fs::write(path.join(format!("{profile}.stdout")), &actual.stdout).unwrap();
                    fs::write(path.join(format!("{profile}.stderr")), &actual.stderr).unwrap();
                    fs::write(
                        path.join(format!("{profile}.status")),
                        actual.status.code().unwrap().to_string(),
                    )
                    .unwrap();
                }
            }
        }
    }
}
