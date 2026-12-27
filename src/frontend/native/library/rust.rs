//! Stream bindings for the checked ABI. No source or caller strings enter Rust code.
use super::{
    Delivery, File, Linkage, Options, ScalarResult, Signature, BATCH_SYMBOL, CALLBACK_SYMBOL,
    HOST_SYMBOL, OWNED_BATCH_SYMBOL,
};
use std::io::{self, Write};

#[allow(dead_code)]
pub(super) struct WriterBank {
    file: File,
    inputs: [(Signature, &'static Options); 2],
    formatting: [std::fmt::Arguments<'static>; 3],
    arguments: [[*const (); 2]; 6],
    text: [&'static str; 8],
    numbers: [usize; 4],
    writes: [io::Result<()>; 2],
}

pub(super) fn write_module(
    mut file: File,
    signature: Signature,
    options: &Options,
) -> io::Result<()> {
    let arity = signature.parameters;
    let result = signature.result;
    let (output, convert) = match result {
        ScalarResult::I32 => ("i32", "value"),
        ScalarResult::Bool => ("u8", "value != 0"),
    };
    let link = match options.linkage {
        Linkage::Shared => "dylib",
        Linkage::Static => "static",
    };
    let symbol = match options.delivery {
        Delivery::Host => HOST_SYMBOL,
        Delivery::Callback => CALLBACK_SYMBOL,
        Delivery::OwnedBatch => OWNED_BATCH_SYMBOL,
        Delivery::Batch => BATCH_SYMBOL,
        Delivery::Output => result.symbol(),
    };
    writeln!(file, "pub const ARITY: usize = {arity};")?;
    writeln!(file, "#[link(name = \"oxid_library\", kind = \"{link}\")]")?;
    writeln!(
        file,
        "unsafe extern \"C\" {{\n    #[link_name = \"{symbol}\"]"
    )?;
    write!(file, "    fn invoke(")?;
    if !matches!(options.delivery, Delivery::Batch | Delivery::OwnedBatch) {
        for i in 0..arity {
            write!(file, "arg{i}: i32, ")?;
        }
    }
    match options.delivery {
        Delivery::Output => write!(file, "out: *mut {output}")?,
        Delivery::Host => file.write_all(b"host: unsafe extern \"C\" fn(*mut std::ffi::c_void, i32, *mut i32) -> i32, context: *mut std::ffi::c_void, out: *mut i32")?,
        Delivery::Callback => file.write_all(b"visit: unsafe extern \"C\" fn(*mut std::ffi::c_void, i32), context: *mut std::ffi::c_void")?,
        Delivery::OwnedBatch => file.write_all(b"args: *const i32, count: u64, rows: u64, out: *mut OwnedBatch, allocate: Allocate, release: Deallocate, context: *mut Void")?,
        Delivery::Batch => file.write_all(b"args: *const i32, count: u64, rows: u64, out: *mut i32, finish: unsafe extern \"C\" fn(*mut std::ffi::c_void, i32, u64), context: *mut std::ffi::c_void")?,
    }
    file.write_all(b") -> i32;\n")?;
    if options.delivery == Delivery::OwnedBatch {
        writeln!(
            file,
            "    fn oxid_library_release_v1(owner: *mut OwnedBatch) -> i32;"
        )?;
    }
    file.write_all(COMMON.as_bytes())?;
    if options.delivery == Delivery::OwnedBatch {
        return file.write_all(OWNED_BATCH.as_bytes());
    }
    if options.delivery == Delivery::Batch {
        return file.write_all(BATCH.as_bytes());
    }
    // A zero-parameter export still takes the empty argument array.
    let args = if arity == 0 { "_args" } else { "args" };
    let ty = result.name();
    if options.delivery == Delivery::Host {
        writeln!(
            file,
            "    /// Return None from host to stop this call with status 5."
        )?;
        writeln!(file, "    pub fn call_with<F: FnMut(i32) -> Option<i32>>(self, {args}: [i32; ARITY], host: F) -> Result<{ty}, i32> {{")?;
        file.write_all(HOST.as_bytes())?;
    } else if options.delivery == Delivery::Callback {
        writeln!(file, "    pub fn visit<F: FnOnce({ty})>(self, {args}: [i32; ARITY], visit: F) -> Result<(), i32> {{")?;
        file.write_all(CONTEXT.as_bytes())?;
        writeln!(file, "        unsafe extern \"C\" fn deliver<F: FnOnce({ty})>(ptr: *mut std::ffi::c_void, value: i32) {{")?;
        file.write_all(DELIVER.as_bytes())?;
        writeln!(file, "                    visit({convert});")?;
        file.write_all(CATCH.as_bytes())?;
    } else {
        writeln!(
            file,
            "    pub fn call(self, {args}: [i32; ARITY]) -> Result<{ty}, i32> {{"
        )?;
        writeln!(file, "        let mut value = 0;")?;
    }
    write!(file, "        let status = unsafe {{ invoke(")?;
    for i in 0..arity {
        write!(file, "args[{i}], ")?;
    }
    if options.delivery == Delivery::Host {
        file.write_all(HOST_RESUME.as_bytes())?;
        writeln!(
            file,
            "        if status == 0 {{ Ok({convert}) }} else {{ Err(status) }}"
        )?;
    } else if options.delivery == Delivery::Output {
        writeln!(file, "&mut value) }};")?;
        writeln!(
            file,
            "        if status == 0 {{ Ok({convert}) }} else {{ Err(status) }}"
        )?;
    } else {
        file.write_all(RESUME.as_bytes())?;
    }
    file.write_all(b"    }\n}\n")
}

const COMMON: &str = r#"}

#[derive(Clone, Copy)]
pub struct Library(());

impl Library {
    /// # Safety
    /// Link and load only the matching trusted Oxid library for this module.
    /// Keep it loaded while any handle or returned owner can still be used.
    pub unsafe fn linked() -> Self {
        Self(())
    }

"#;

const HOST: &str = r#"        struct Context<F> {
            host: F,
            panic: Option<Box<dyn std::any::Any + Send>>,
        }
        unsafe extern "C" fn dispatch<F: FnMut(i32) -> Option<i32>>(
            ptr: *mut std::ffi::c_void, input: i32, result: *mut i32,
        ) -> i32 {
            // The matching library calls synchronously and never retains either pointer.
            let context = unsafe { &mut *ptr.cast::<Context<F>>() };
            match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| (context.host)(input))) {
                Ok(Some(value)) => {
                    unsafe { *result = value };
                    0
                }
                Ok(None) => 1,
                Err(payload) => {
                    context.panic = Some(payload);
                    1
                }
            }
        }
        let mut context = Context { host, panic: None };
        let mut value = 0;
"#;

const HOST_RESUME: &str = r#"dispatch::<F>, std::ptr::addr_of_mut!(context).cast(), &mut value) };
        if let Some(payload) = context.panic {
            std::panic::resume_unwind(payload);
        }
"#;

const CONTEXT: &str = r#"        struct Context<F> {
            visit: Option<F>,
            panic: Option<Box<dyn std::any::Any + Send>>,
        }
"#;

const DELIVER: &str = r#"            // The library invokes this once, synchronously, before returning.
            let context = unsafe { &mut *ptr.cast::<Context<F>>() };
            if let Some(visit) = context.visit.take() {
                context.panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
"#;

const CATCH: &str = r#"                })).err();
            }
        }
        let mut context = Context { visit: Some(visit), panic: None };
"#;

const RESUME: &str = r#"deliver::<F>, std::ptr::addr_of_mut!(context).cast()) };
        if let Some(payload) = context.panic {
            std::panic::resume_unwind(payload);
        }
        if status == 0 { Ok(()) } else { Err(status) }
"#;

const BATCH: &str = r#"    /// On error, the first completed rows contain valid results.
    pub fn batch(self, args: &[[i32; ARITY]], out: &mut [i32]) -> Result<(), BatchError> {
        unsafe extern "C" fn finish(ptr: *mut std::ffi::c_void, _: i32, completed: u64) {
            // The completion pointer is valid only during the invocation.
            unsafe { *ptr.cast::<usize>() = completed as usize };
        }
        if args.len() != out.len() {
            return Err(BatchError { status: 4, completed: 0 });
        }
        let mut completed = 0usize;
        let status = unsafe {
            invoke(args.as_ptr().cast(), (args.len() * ARITY) as u64, args.len() as u64,
                   out.as_mut_ptr(), finish, std::ptr::addr_of_mut!(completed).cast())
        };
        if status == 0 { Ok(()) } else { Err(BatchError { status, completed }) }
    }
}

#[derive(Debug, PartialEq, Eq)]
pub struct BatchError {
    pub status: i32,
    pub completed: usize,
}
"#;

const OWNED_BATCH: &str = r#"    /// Allocate with Rust's global allocator. No partial batch escapes on error.
    pub fn owned_batch(self, args: &[[i32; ARITY]]) -> Result<OwnedBatch, i32> {
        unsafe extern "C" fn allocate(_: *mut Void, rows: u64) -> *mut Void {
            let Ok(layout) = std::alloc::Layout::array::<i32>(rows as usize) else {
                return std::ptr::null_mut();
            };
            if layout.size() == 0 { return std::ptr::null_mut(); }
            unsafe { std::alloc::alloc(layout).cast() }
        }
        unsafe extern "C" fn release(_: *mut Void, ptr: *mut Void, rows: u64) {
            // The library returns the exact nonempty allocation and row count.
            let layout = unsafe { std::alloc::Layout::from_size_align_unchecked(
                rows as usize * std::mem::size_of::<i32>(), std::mem::align_of::<i32>()) };
            unsafe { std::alloc::dealloc(ptr.cast(), layout) };
        }
        let mut owner = OwnedBatch {
            data: std::ptr::null(), rows: 0, context: std::ptr::null_mut(), deallocate: None,
        };
        let status = unsafe {
            invoke(args.as_ptr().cast(), (args.len() * ARITY) as u64, args.len() as u64,
                   &mut owner, allocate, release, std::ptr::null_mut())
        };
        if status == 0 { Ok(owner) } else { Err(status) }
    }
}

use std::ffi::c_void as Void;
type Allocate = unsafe extern "C" fn(*mut Void, u64) -> *mut Void;
type Deallocate = unsafe extern "C" fn(*mut Void, *mut Void, u64);

/// Immutable results. Dropping this owner releases the allocation.
#[repr(C)]
#[derive(Debug)]
pub struct OwnedBatch {
    data: *const i32,
    rows: u64,
    context: *mut Void,
    deallocate: Option<Deallocate>,
}

// This binding uses no host context. The allocation is unique, immutable after
// publication, and may be freed on any thread by Rust's global allocator.
unsafe impl Send for OwnedBatch {}
unsafe impl Sync for OwnedBatch {}

impl std::ops::Deref for OwnedBatch {
    type Target = [i32];

    fn deref(&self) -> &[i32] {
        if self.rows == 0 { return &[]; }
        // All rows are initialized before the library publishes the owner.
        unsafe { std::slice::from_raw_parts(self.data, self.rows as usize) }
    }
}

impl Drop for OwnedBatch {
    fn drop(&mut self) {
        unsafe { oxid_library_release_v1(self) };
    }
}
"#;
