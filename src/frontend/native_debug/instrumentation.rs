//! Insert timing calls only around functions with source declarations.
//! LLVM names stay numeric. Source strings are escaped byte by byte.
use super::*;

fn constant(out: &mut Output, id: usize, kind: &str, text: &str) -> fmt::Result {
    write!(
        out,
        "@__oxid_profile_{kind}_{id} = private constant [{} x i8] c\"",
        text.len().checked_add(1).ok_or(fmt::Error)?
    )?;
    for byte in text.bytes() {
        match byte {
            b' '..=b'~' if byte != b'"' && byte != b'\\' => out.write_char(char::from(byte))?,
            _ => write!(out, "\\{byte:02X}")?,
        }
    }
    writeln!(out, "\\00\"")
}

fn render_profile(
    out: &mut Output,
    module: &str,
    project: &ProjectSources,
    names: Option<&NativeSourceNames<'_>>,
) -> fmt::Result {
    let sources = project.sources();
    let mut id = 0usize;
    let mut pending = None;
    let mut active = false;
    for line in module.lines() {
        if let Some(text) = line.strip_prefix(FUNCTION) {
            if active || pending.is_some() {
                return Err(fmt::Error);
            }
            let at = span(text, project)?;
            if let Some(function) = source_function(project, at) {
                let file = sources.get(at.file);
                let path = names
                    .and_then(|n| n.path(at.file))
                    .unwrap_or_else(|| file.path());
                id = id.checked_add(1).ok_or(fmt::Error)?;
                constant(out, id, "name", sources.text(function.name))?;
                constant(out, id, "file", path)?;
                writeln!(
                    out,
                    "@__oxid_profile_row_{id} = internal global [8 x i64] zeroinitializer, align 8"
                )?;
                pending = Some(file.line_number(function.name.start));
            }
        }
        if active && line.trim_start().starts_with("ret ") {
            writeln!(
                out,
                "  call void @__oxid_profile_leave(ptr %oxid_profile_frame)"
            )?;
        }
        writeln!(out, "{line}")?;
        if line == "entry:" {
            if let Some(row) = pending.take() {
                writeln!(out, "  %oxid_profile_frame = alloca [4 x i64], align 8")?;
                writeln!(out, "  call void @__oxid_profile_enter(ptr %oxid_profile_frame, ptr @__oxid_profile_row_{id}, ptr @__oxid_profile_name_{id}, ptr @__oxid_profile_file_{id}, i64 {row})")?;
                active = true;
            }
        }
        if line == "}" {
            if pending.is_some() {
                return Err(fmt::Error);
            }
            active = false;
        }
    }
    if active || pending.is_some() || id == 0 {
        return Err(fmt::Error);
    }
    writeln!(
        out,
        "declare void @__oxid_profile_enter(ptr, ptr, ptr, ptr, i64)"
    )?;
    writeln!(out, "declare void @__oxid_profile_leave(ptr)")
}

pub(in crate::frontend) fn instrument(
    module: &str,
    project: &ProjectSources,
    names: Option<&NativeSourceNames<'_>>,
) -> Result<String, Box<Diagnostic>> {
    if let Some(names) = names {
        names.validate(project.sources())?;
    }
    let mut out = Output {
        length: 0,
        maximum: MAX_DEBUG_IR_BYTES,
        text: None,
        exceeded: false,
    };
    render_profile(&mut out, module, project, names).map_err(|_| {
        failure("function profiling needs valid source locations and a bounded native module")
    })?;
    let mut text = String::new();
    text.try_reserve_exact(out.length)
        .map_err(|_| failure("cannot allocate function profiling metadata"))?;
    out.maximum = out.length;
    out.length = 0;
    out.text = Some(text);
    render_profile(&mut out, module, project, names)
        .map_err(|_| failure("function profiling metadata changed during emission"))?;
    if out.exceeded || out.length != out.maximum {
        return Err(failure("function profiling byte count mismatch"));
    }
    Ok(out.text.expect("allocated output"))
}
