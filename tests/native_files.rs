//! Public file ownership and binary transport contracts.
#![cfg(all(
    target_os = "linux",
    target_pointer_width = "64",
    target_endian = "little",
    any(target_arch = "x86_64", target_arch = "aarch64")
))]
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
    sync::atomic::{AtomicUsize, Ordering},
};

static NEXT: AtomicUsize = AtomicUsize::new(0);
struct Project(PathBuf);
impl Project {
    fn new(source: &str) -> Self {
        let root = std::env::temp_dir().join(format!(
            "oxid-files-{}-{}",
            std::process::id(),
            NEXT.fetch_add(1, Ordering::Relaxed)
        ));
        fs::create_dir(&root).unwrap();
        fs::create_dir(root.join("src")).unwrap();
        fs::write(root.join("src/main.ox"), source).unwrap();
        fs::write(root.join("oxid.toml"), "[project]\nname=\"files\"\nedition=\"typed-preview\"\nentry=\"src/main.ox\"\n[build]\nentry-mode=\"result\"\n").unwrap();
        Self(root)
    }
    fn command(&self, arguments: &[&str]) -> Output {
        Command::new(env!("CARGO_BIN_EXE_oxid"))
            .args(arguments)
            .current_dir(&self.0)
            .output()
            .unwrap()
    }
}
impl Drop for Project {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}
fn success(output: Output, expected: &[u8]) {
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    assert_eq!(output.stdout, expected, "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
}
const ROUND_TRIP: &str = r#"
use std::fs::File;
use std::fs::OpenResult;
use std::fs::FileStatus;
use std::fs::create;
use std::fs::open_read;
use std::fs::read_some;
use std::fs::write_some;
use std::fs::sync_all;
use std::fs::close;
use std::io::ReadSomeStatus;
use std::io::WriteSomeStatus;
fn write(file:&mut File, bytes:&[u8])->bool{
    let mut offset=0;
    while offset<bytes.len(){
        let status=write_some(&mut *file,&*bytes[offset..bytes.len()]);
        match status{
            WriteSomeStatus::Written(count)=>{if count==0{return false;}offset=offset+count;},
            WriteSomeStatus::Error(code)=>{return false;},
        }
    }
    return true;
}
fn store()->i32{
    let path=b"data.bin";
    let opened=create(&path);
    match opened{
        OpenResult::Opened(file)=>{
            let mut output=file;
            let bytes=b"Oxid\0\xFF\n👋";
            if !write(&mut output,&bytes){return -1;}
            let synced=sync_all(&mut output);
            match synced{FileStatus::Ok=>{},FileStatus::Error(code)=>{return -2;},}
            let closed=close(&mut output);
            match closed{FileStatus::Ok=>{},FileStatus::Error(code)=>{return -3;},}
            let again=close(&mut output);
            match again{FileStatus::Ok=>{},FileStatus::Error(code)=>{return -4;},}
            let failed=write_some(&mut output,&bytes);
            match failed{WriteSomeStatus::Written(count)=>{return -5;},WriteSomeStatus::Error(code)=>{if code!=9{return -6;}},}
            return bytes.len();
        },
        OpenResult::Error(code)=>{return -7;},
        OpenResult::MemoryLimit=>{return -8;},
        OpenResult::AllocationFailed=>{return -9;},
    }
}
fn main()->i32{
    let stored=store();
    if stored!=11{return stored;}
    let path=b"data.bin";
    let opened=open_read(&path);
    match opened{
        OpenResult::Opened(file)=>{
            let mut input=file;
            let expected=b"Oxid\0\xFF\n👋";
            let mut buffer=b"xxx";
            let mut offset=0;
            while true{
                let status=read_some(&mut input,&mut buffer);
                match status{
                    ReadSomeStatus::Data(count)=>{
                        if count<=0{return -10;}
                        let mut index=0;
                        while index<count{
                            if offset>=expected.len(){return -11;}
                            if buffer[index]!=expected[offset]{return -12;}
                            index=index+1;offset=offset+1;
                        }
                    },
                    ReadSomeStatus::Eof=>{return offset;},
                    ReadSomeStatus::Error(code)=>{return -13;},
                }
            }
            return -17;
        },
        OpenResult::Error(code)=>{return -14;},
        OpenResult::MemoryLimit=>{return -15;},
        OpenResult::AllocationFailed=>{return -16;},
    }
}
"#;

#[test]
fn file_handles_round_trip_binary_data_partial_reads_eof_sync_and_close() {
    let project = Project::new(ROUND_TRIP);
    success(project.command(&["run"]), b"11\n");
    assert_eq!(
        fs::read(project.0.join("data.bin")).unwrap(),
        [b"Oxid\0\xFF\n".as_slice(), "👋".as_bytes()].concat()
    );
}

#[test]
fn invalid_paths_return_errors_without_truncating_the_valid_prefix() {
    let source = r#"
use std::fs::OpenResult;
use std::fs::create;
fn main()->i32{
    let path=b"keep.bin\0suffix";
    let result=create(&path);
    match result{
        OpenResult::Opened(file)=>{return -1;},
        OpenResult::Error(code)=>{return code;},
        OpenResult::MemoryLimit=>{return -2;},
        OpenResult::AllocationFailed=>{return -3;},
    }
}

"#;
    let project = Project::new(source);
    fs::write(project.0.join("keep.bin"), b"retained").unwrap();
    success(project.command(&["run"]), b"22\n");
    assert_eq!(fs::read(project.0.join("keep.bin")).unwrap(), b"retained");
}

const RAW_PATH: &str = r#"
use std::fs::OpenResult;
use std::fs::create;
fn main()->i32{
    let path=b"raw_\xFF.bin";
    let result=create(&path);
    match result{
        OpenResult::Opened(file)=>{return 0;},
        OpenResult::Error(code)=>{return -1;},
        OpenResult::MemoryLimit=>{return -2;},
        OpenResult::AllocationFailed=>{return -3;},
    }
}
"#;

#[test]
fn paths_preserve_non_utf8_linux_bytes() {
    use std::os::unix::ffi::OsStringExt;
    let project = Project::new(RAW_PATH);
    success(project.command(&["run"]), b"0\n");
    assert!(project
        .0
        .join(std::ffi::OsString::from_vec(b"raw_\xFF.bin".to_vec()))
        .is_file());
}

const UNUSED_FILES: &str = r#"
use std::fs::File;
fn relay(file:File)->File{return file;}
fn discard(file:File)->i32{return 0;}
fn inspect(file:&File)->i32{return 0;}
fn main()->i32{return 0;}
"#;

#[test]
fn unused_file_signatures_are_checked_without_opening_a_file() {
    let project = Project::new(UNUSED_FILES);
    success(project.command(&["run"]), b"0\n");
}

#[test]
fn file_ownership_errors_precede_creation_and_preserve_existing_outputs() {
    let source = r#"
use std::fs::OpenResult;
use std::fs::create;
use std::fs::close;
fn main()->i32{
    let path=b"keep.bin";let opened=create(&path);
    match opened{
        OpenResult::Opened(file)=>{
            let mut first=file;let second=first;
            close(&mut first);return 0;
        },
        OpenResult::Error(code)=>{return -1;},
        OpenResult::MemoryLimit=>{return -2;},
        OpenResult::AllocationFailed=>{return -3;},
    }
}
"#;
    let project = Project::new(source);
    fs::write(project.0.join("keep.bin"), b"retained").unwrap();
    let result = project.command(&["run"]);
    assert_eq!(result.status.code(), Some(1), "{result:?}");
    assert!(
        String::from_utf8_lossy(&result.stderr).contains("E0310"),
        "{result:?}"
    );
    assert_eq!(fs::read(project.0.join("keep.bin")).unwrap(), b"retained");
}

const BUFFER_PATH_AND_FIELD: &str = r#"
use std::fs::File;
use std::fs::OpenResult;
use std::fs::create;
use std::fs::write_some;
use std::io::WriteSomeStatus;
use alloc::bytes::new;
use alloc::bytes::try_extend;
struct Holder{file:File}
enum Wrapped{Item(Holder),Empty}
fn relay(file:File)->File{return file;}
fn main()->i32{
    let mut path=new();let spelling=b"field.bin";
    try_extend(&mut path,&spelling);
    let opened=create(&path);
    match opened{
        OpenResult::Opened(file)=>{
            let holder=Holder{file:relay(file)};
            let wrapped=Wrapped::Item(holder);
            match wrapped{
                Wrapped::Empty=>{return -1;},
                Wrapped::Item(payload)=>{
                    let mut target=payload;let bytes=b"field";
                    let result=write_some(&mut target.file,&bytes);
                    match result{
                        WriteSomeStatus::Written(n)=>{return n;},
                        WriteSomeStatus::Error(code)=>{return -2;},
                    }
                },
            }
        },
        OpenResult::Error(code)=>{return -3;},
        OpenResult::MemoryLimit=>{return -4;},
        OpenResult::AllocationFailed=>{return -5;},
    }
}
"#;
#[test]
fn buffer_paths_and_file_moves_through_nested_records_and_enums() {
    let project = Project::new(BUFFER_PATH_AND_FIELD);
    success(project.command(&["run"]), b"5\n");
    assert_eq!(fs::read(project.0.join("field.bin")).unwrap(), b"field");
}

const FILE_TRANSFER: &str = r#"
use crate::file_io::read_exact;
use crate::file_io::write_all;
use crate::file_io::ReadExact;
use crate::file_io::WriteAll;
use std::fs::File;
use std::fs::create;
use std::fs::open_read;
use std::fs::OpenResult;
use std::fs::close;
use std::fs::FileStatus;

fn fill(file:&mut File)->i32 {
    let data=[0u8,42u8,13u8,10u8,26u8,255u8];
    let written=write_all(&mut *file,&data);
    match written { WriteAll::Complete=>{return 0;},
        WriteAll::NoProgress(count)=>{return 1;}, WriteAll::Error(error)=>{return 2;}, }
}

fn verify(file:&mut File)->i32 {
    let mut first=[99u8,99u8,99u8,99u8];
    let read_first=read_exact(&mut *file,&mut first);
    match read_first { ReadExact::Complete=>{},
        ReadExact::EndOfFile(count)=>{return 3;}, ReadExact::Error(error)=>{return 4;}, }
    if first[0]!=0u8 || first[1]!=42u8 || first[2]!=13u8 || first[3]!=10u8{return 5;}
    let mut second=[99u8,99u8,99u8,99u8];
    let read_second=read_exact(&mut *file,&mut second);
    match read_second { ReadExact::Complete=>{return 6;},
        ReadExact::EndOfFile(count)=>{if count!=2{return 7;}}, ReadExact::Error(error)=>{return 8;}, }
    if second[0]!=26u8 || second[1]!=255u8 || second[2]!=99u8 || second[3]!=99u8{return 9;}
    let empty=read_exact(&mut *file,&mut second[0..0]);
    match empty { ReadExact::Complete=>{},
        ReadExact::EndOfFile(count)=>{return 10;}, ReadExact::Error(error)=>{return 11;}, }
    let rejected=write_all(&mut *file,&first);
    match rejected { WriteAll::Complete=>{return 12;}, WriteAll::NoProgress(count)=>{return 13;},
        WriteAll::Error(error)=>{if error.transferred!=0 || error.code<=0{return 14;}}, }
    return 42;
}

fn main()->i32 {
    let path=b"payload.dat";
    let output=create(&path);
    match output {
        OpenResult::Opened(value)=>{
            let mut file=value;
            let status=fill(&mut file);
            if status!=0{return status;}
            let closed=close(&mut file);
            match closed { FileStatus::Ok=>{}, FileStatus::Error(code)=>{return 15;}, }
        }, OpenResult::Error(code)=>{return 16;},
        OpenResult::MemoryLimit=>{return 17;}, OpenResult::AllocationFailed=>{return 18;},
    }
    let input=open_read(&path);
    match input {
        OpenResult::Opened(value)=>{let mut file=value; return verify(&mut file);},
        OpenResult::Error(code)=>{return 19;},
        OpenResult::MemoryLimit=>{return 20;}, OpenResult::AllocationFailed=>{return 21;},
    }
}
"#;
const TIMED_READ: &str = r#"
use crate::file_io::read_exact_until;
use crate::file_io::TimedRead;
use std::time::monotonic_millis;
use std::fs::open_async;
use std::fs::open_regular_read;
use std::fs::OpenResult;
use std::fs::File;

fn verify(file: &mut File) -> i32 {
    let mut bytes = [99u8, 99u8, 99u8, 99u8];
    let expired = read_exact_until(&mut *file, &mut bytes, 0i64);
    match expired {
        TimedRead::TimedOut(count) => { if count != 0 { return 1; } },
        TimedRead::Complete => { return 2; },
        TimedRead::EndOfFile(count) => { return 3; },
        TimedRead::Error(error) => { return 4; },
    }
    if bytes[0] != 99u8 { return 6; }
    let empty = read_exact_until(&mut *file, &mut bytes[0..0], 0i64);
    match empty {
        TimedRead::Complete => {},
        TimedRead::TimedOut(count) => { return 7; },
        TimedRead::EndOfFile(count) => { return 8; },
        TimedRead::Error(error) => { return 9; },
    }
    let deadline = monotonic_millis() + 15000i64;
    let first = read_exact_until(&mut *file, &mut bytes, deadline);
    match first {
        TimedRead::Complete => {},
        TimedRead::TimedOut(count) => { return 11; },
        TimedRead::EndOfFile(count) => { return 12; },
        TimedRead::Error(error) => { return 13; },
    }
    if bytes[0] != 0u8 || bytes[1] != 42u8 || bytes[2] != 13u8 || bytes[3] != 10u8 { return 15; }
    let second = read_exact_until(&mut *file, &mut bytes, deadline);
    match second {
        TimedRead::Complete => { return 16; },
        TimedRead::TimedOut(count) => { return 17; },
        TimedRead::EndOfFile(count) => { if count != 2 { return 18; } },
        TimedRead::Error(error) => { return 19; },
    }
    if bytes[0] != 26u8 || bytes[1] != 255u8 || bytes[2] != 13u8 || bytes[3] != 10u8 { return 21; }
    return 42;
}

fn main() -> i32 {
    let path = b"payload.dat";
    let regular = open_regular_read(&path);
    match regular {
        OpenResult::Opened(value) => {
            let mut ordinary = value;
            let mut bytes = [42u8];
            let deadline = monotonic_millis() + 15000i64;
            let result = read_exact_until(&mut ordinary, &mut bytes, deadline);
            match result {
                TimedRead::Error(error) => {
                    if error.code != 22 || error.transferred != 0 { return 22; }
                },
                TimedRead::Complete => { return 23; },
                TimedRead::TimedOut(count) => { return 24; },
                TimedRead::EndOfFile(count) => { return 25; },
            }
            if bytes[0] != 42u8 { return 27; }
        },
        OpenResult::Error(code) => { return 28; },
        OpenResult::MemoryLimit => { return 29; },
        OpenResult::AllocationFailed => { return 30; },
    }
    let opened = open_async(&path);
    match opened {
        OpenResult::Opened(value) => {
            let mut file = value;
            return verify(&mut file);
        },
        OpenResult::Error(code) => { return 31; },
        OpenResult::MemoryLimit => { return 32; },
        OpenResult::AllocationFailed => { return 33; },
    }
}
"#;

const FILE_COPY: &str = r#"
use crate::file_io::copy;
use crate::file_io::CopyResult;
use std::fs::File;
use std::fs::create;
use std::fs::open_read;
use std::fs::OpenResult;

fn matches(result:CopyResult,kind:i32,written:i64)->bool {
    match result {
        CopyResult::Complete(count)=>{return kind==0&&written==count;},
        CopyResult::EmptyBuffer=>{return kind==1;},
        CopyResult::ReadError(error)=>{return kind==2&&written==error.written&&error.code>0;},
        CopyResult::WriteError(error)=>{return kind==3&&written==error.written&&error.code>0;},
        CopyResult::TooLarge(count)=>{return false;},
        CopyResult::NoProgress(count)=>{return false;},
    }
}

fn verify(input:&mut File,output:&mut File)->i32 {
    let mut buffer=[99u8,99u8,99u8];
    let empty=copy(&mut *input,&mut *output,&mut buffer[0..0]);
    if !matches(empty,1,0i64){return 1;}
    let wrong_direction=copy(&mut *output,&mut *input,&mut buffer);
    if !matches(wrong_direction,2,0i64){return 2;}
    let copied=copy(&mut *input,&mut *output,&mut buffer);
    if !matches(copied,0,7i64){return 3;}
    let eof=copy(&mut *input,&mut *output,&mut buffer);
    if !matches(eof,0,0i64){return 4;}
    return 42;
}

fn write_error(input_path:&[u8])->i32 {
    let selected=open_read(&*input_path);
    match selected {
        OpenResult::Opened(value)=>{
            let mut input=value;
            let reopened=open_read(&*input_path);
            match reopened {
                OpenResult::Opened(fresh)=>{
                    let mut readonly=fresh;
                    let mut buffer=[0u8,0u8,0u8];
                    let rejected=copy(&mut input,&mut readonly,&mut buffer);
                    if matches(rejected,3,0i64){return 42;}
                    return 5;
                },
                OpenResult::Error(code)=>{return 6;},
                OpenResult::MemoryLimit=>{return 7;},
                OpenResult::AllocationFailed=>{return 8;},
            }
        },
        OpenResult::Error(code)=>{return 9;},
        OpenResult::MemoryLimit=>{return 10;},
        OpenResult::AllocationFailed=>{return 11;},
    }
}

fn main()->i32 {
    let input_path=b"input.dat";
    let output_path=b"copy.dat";
    let selected=open_read(&input_path);
    match selected {
        OpenResult::Opened(value)=>{
            let mut input=value;
            let opened=create(&output_path);
            match opened {
                OpenResult::Opened(destination)=>{
                    let mut output=destination;
                    let copied=verify(&mut input,&mut output);
                    if copied!=42{return copied;}
                    return write_error(&input_path);
                },
                OpenResult::Error(code)=>{return 12;},
                OpenResult::MemoryLimit=>{return 13;},
                OpenResult::AllocationFailed=>{return 14;},
            }
        },
        OpenResult::Error(code)=>{return 15;},
        OpenResult::MemoryLimit=>{return 16;},
        OpenResult::AllocationFailed=>{return 17;},
    }
}
"#;
const TRANSFERRED_BYTES: [u8; 6] = [0, 42, 13, 10, 26, 255];
const COPY_BYTES: [u8; 7] = [255, 0, 42, 13, 10, 26, 200];

fn file_io_project(source: &str) -> Project {
    let project = Project::new(source);
    let library = project.0.join("file_io");
    fs::create_dir_all(library.join("src")).unwrap();
    fs::write(
        library.join("oxid.toml"),
        include_str!("../packages/file_io/oxid.toml"),
    )
    .unwrap();
    fs::write(
        library.join("src/lib.ox"),
        include_str!("../packages/file_io/src/lib.ox"),
    )
    .unwrap();
    let manifest = project.0.join("oxid.toml");
    let mut contents = fs::read_to_string(&manifest).unwrap();
    contents.push_str("[dependencies]\nfile_io = \"file_io\"\n");
    fs::write(manifest, contents).unwrap();
    project
}

#[test]
fn file_transfer_library_preserves_the_prefix_and_reports_partial_eof() {
    let project = file_io_project(FILE_TRANSFER);
    success(project.command(&["run"]), b"42\n");
    assert_eq!(
        fs::read(project.0.join("payload.dat")).unwrap(),
        TRANSFERRED_BYTES
    );
}

#[test]
fn timed_file_reads_can_resume_after_a_deadline_and_preserve_the_unused_tail() {
    let project = file_io_project(TIMED_READ);
    fs::write(project.0.join("payload.dat"), TRANSFERRED_BYTES).unwrap();
    success(project.command(&["run"]), b"42\n");
    assert_eq!(
        fs::read(project.0.join("payload.dat")).unwrap(),
        TRANSFERRED_BYTES
    );
}

#[test]
fn file_copy_library_distinguishes_empty_buffers_eof_and_read_write_errors() {
    let project = file_io_project(FILE_COPY);
    fs::write(project.0.join("input.dat"), COPY_BYTES).unwrap();
    success(project.command(&["run"]), b"42\n");
    for file in ["input.dat", "copy.dat"] {
        assert_eq!(fs::read(project.0.join(file)).unwrap(), COPY_BYTES);
    }
}

#[test]
#[ignore = "requires Linux x86_64 or ARM64 LLVM 19.1.7 in OXID_LLVM_BIN"]
fn file_transfer_library_deploys_without_package_sources() {
    for (source, output, expected) in [
        (FILE_TRANSFER, "payload.dat", TRANSFERRED_BYTES.as_slice()),
        (FILE_COPY, "copy.dat", COPY_BYTES.as_slice()),
        (TIMED_READ, "payload.dat", TRANSFERRED_BYTES.as_slice()),
    ] {
        let project = file_io_project(source);
        for profile in ["dev", "release"] {
            let built = project.command(&["build", "--profile", profile]);
            assert!(built.status.success(), "{built:?}");
            let deployment = project.0.join(profile);
            fs::create_dir(&deployment).unwrap();
            fs::copy(project.0.join(".oxid/bin/files"), deployment.join("files")).unwrap();
            fs::write(deployment.join("input.dat"), COPY_BYTES).unwrap();
            if source == TIMED_READ {
                fs::write(deployment.join("payload.dat"), TRANSFERRED_BYTES).unwrap();
            }
        }
        for directory in ["src", "file_io", ".oxid"] {
            fs::remove_dir_all(project.0.join(directory)).unwrap();
        }
        fs::remove_file(project.0.join("oxid.toml")).unwrap();
        for profile in ["dev", "release"] {
            let deployment = project.0.join(profile);
            success(
                Command::new(deployment.join("files"))
                    .current_dir(&deployment)
                    .env_clear()
                    .output()
                    .unwrap(),
                b"42\n",
            );
            assert_eq!(fs::read(deployment.join(output)).unwrap(), expected);
        }
    }
}

#[test]
#[ignore = "requires Linux x86_64 or ARM64 LLVM 19.1.7 in OXID_LLVM_BIN"]
fn native_files_preserve_binary_data_and_survive_source_removal() {
    for source in [UNUSED_FILES, RAW_PATH] {
        for profile in ["dev", "release"] {
            let project = Project::new(source);
            let built = project.command(&["build", "--profile", profile]);
            assert!(built.status.success(), "{built:?}");
            success(
                Command::new(project.0.join(".oxid/bin/files"))
                    .current_dir(&project.0)
                    .env_clear()
                    .output()
                    .unwrap(),
                b"0\n",
            );
        }
    }
    for profile in ["dev", "release"] {
        let project = Project::new(BUFFER_PATH_AND_FIELD);
        let built = project.command(&["build", "--profile", profile]);
        assert!(built.status.success(), "{built:?}");
        success(
            Command::new(project.0.join(".oxid/bin/files"))
                .current_dir(&project.0)
                .env_clear()
                .output()
                .unwrap(),
            b"5\n",
        );
        assert_eq!(fs::read(project.0.join("field.bin")).unwrap(), b"field");
    }
    for profile in ["dev", "release"] {
        let project = Project::new(ROUND_TRIP);
        let built = project.command(&["build", "--profile", profile]);
        assert!(built.status.success(), "{built:?}");
        let executable = project.0.join("files");
        fs::copy(project.0.join(".oxid/bin/files"), &executable).unwrap();
        fs::remove_dir_all(project.0.join("src")).unwrap();
        fs::remove_dir_all(project.0.join(".oxid")).unwrap();
        fs::remove_file(project.0.join("oxid.toml")).unwrap();
        success(
            Command::new(&executable)
                .current_dir(&project.0)
                .env_clear()
                .output()
                .unwrap(),
            b"11\n",
        );
        assert_eq!(
            fs::read(project.0.join("data.bin")).unwrap(),
            [b"Oxid\0\xFF\n".as_slice(), "👋".as_bytes()].concat()
        );
    }
}

const CLOSED_PIPE: &str = r#"
use std::fs::OpenResult;
use std::fs::create;
use std::fs::write_some;
use std::io::WriteSomeStatus;
fn marker()->i32{
    let path=b"marker.bin";let opened=create(&path);
    match opened{
        OpenResult::Opened(file)=>{
            let mut output=file;let bytes=b"caught";
            let result=write_some(&mut output,&bytes);
            match result{WriteSomeStatus::Written(n)=>{if n==6{return 0;}return 3;},WriteSomeStatus::Error(code)=>{return 4;},}
        },
        OpenResult::Error(code)=>{return 5;},OpenResult::MemoryLimit=>{return 6;},OpenResult::AllocationFailed=>{return 7;},
    }
}
fn main()->i32{
    let path=b"/dev/stdout";let opened=create(&path);
    match opened{
        OpenResult::Opened(file)=>{
            let mut output=file;let bytes=b"x";
            let result=write_some(&mut output,&bytes);
            match result{WriteSomeStatus::Written(n)=>{return 1;},WriteSomeStatus::Error(code)=>{if code==32{return marker();}return 2;},}
        },
        OpenResult::Error(code)=>{return 8;},OpenResult::MemoryLimit=>{return 9;},OpenResult::AllocationFailed=>{return 10;},
    }
}
"#;

fn closed_pipe(command: &mut Command, project: &Project) {
    use std::os::fd::FromRawFd;
    let mut descriptors = [-1; 2];
    // SAFETY: pipe2 initializes exactly two descriptors in this writable array.
    assert_eq!(
        unsafe { libc::pipe2(descriptors.as_mut_ptr(), libc::O_CLOEXEC) },
        0
    );
    // SAFETY: Each newly returned descriptor is owned exactly once here.
    let reader = unsafe { fs::File::from_raw_fd(descriptors[0]) };
    let writer = unsafe { fs::File::from_raw_fd(descriptors[1]) };
    drop(reader);
    let output = command
        .current_dir(&project.0)
        .stdout(writer)
        .output()
        .unwrap();
    // The program receives Error(EPIPE) and writes its marker. Result printing
    // subsequently refuses the closed stdout with the documented exit code74.
    assert_eq!(output.status.code(), Some(74), "{output:?}");
    assert_eq!(fs::read(project.0.join("marker.bin")).unwrap(), b"caught");
}

#[test]
fn file_write_delivers_epipe_before_result_output_failure() {
    let project = Project::new(CLOSED_PIPE);
    closed_pipe(
        Command::new(env!("CARGO_BIN_EXE_oxid")).arg("run"),
        &project,
    );
}

#[test]
#[ignore = "requires LLVM 19.1.7 in OXID_LLVM_BIN"]
fn native_file_write_delivers_epipe_after_source_removal_in_both_optimizations() {
    for profile in ["dev", "release"] {
        let project = Project::new(CLOSED_PIPE);
        let built = project.command(&["build", "--profile", profile]);
        assert!(built.status.success(), "{built:?}");
        let executable = project.0.join("files");
        fs::copy(project.0.join(".oxid/bin/files"), &executable).unwrap();
        fs::remove_dir_all(project.0.join("src")).unwrap();
        fs::remove_dir_all(project.0.join(".oxid")).unwrap();
        fs::remove_file(project.0.join("oxid.toml")).unwrap();
        closed_pipe(Command::new(executable).env_clear(), &project);
    }
}
