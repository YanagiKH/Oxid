//! Stream bindings for the checked ABI. No source or caller strings enter Rust code.
use super::{
    Delivery, File, Linkage, Options, ScalarResult, Signature, BATCH_SYMBOL, CALLBACK_SYMBOL,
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
        Delivery::Callback => CALLBACK_SYMBOL,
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
    if options.delivery != Delivery::Batch {
        for i in 0..arity {
            write!(file, "arg{i}: i32, ")?;
        }
    }
    match options.delivery {
        Delivery::Output => write!(file, "out: *mut {output}")?,
        Delivery::Callback => file.write_all(b"visit: unsafe extern \"C\" fn(*mut std::ffi::c_void, i32), context: *mut std::ffi::c_void")?,
        Delivery::Batch => file.write_all(b"args: *const i32, count: u64, rows: u64, out: *mut i32, finish: unsafe extern \"C\" fn(*mut std::ffi::c_void, i32, u64), context: *mut std::ffi::c_void")?,
    }
    file.write_all(COMMON.as_bytes())?;
    if options.delivery == Delivery::Batch {
        return file.write_all(BATCH.as_bytes());
    }
    // A zero-parameter export still takes the empty argument array.
    let args = if arity == 0 { "_args" } else { "args" };
    let ty = result.name();
    if options.delivery == Delivery::Callback {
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
    if options.delivery == Delivery::Output {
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

const COMMON: &str = r#") -> i32;
}

#[derive(Clone, Copy)]
pub struct Library(());

impl Library {
    /// # Safety
    /// Link and load only the matching trusted Oxid library for this module.
    /// Keep it loaded while any copy of this handle can still be used.
    pub unsafe fn linked() -> Self {
        Self(())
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
