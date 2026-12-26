#[allow(clippy::items_after_test_module)]
mod runtime {
    include!("main.rs");

    pub fn entry(args: Vec<String>) {
        main(args);
    }
}

mod doctor_cli;
mod frontend;
mod https;
mod lsp_cli;
mod migration_cli;
mod profile_cli;
mod program_arguments;
mod program_environment;
mod program_termination;
mod project_cli;
mod project_lock;
mod project_package;
mod project_registry;
mod project_vendor;

fn main() {
    let arguments: Vec<_> = std::env::args_os().collect();
    if arguments.get(1).is_some_and(|arg| arg == "profile") {
        std::process::exit(profile_cli::dispatch(&arguments[2..]));
    }
    let mut invocation = match program_arguments::Invocation::parse(arguments) {
        Ok(invocation) => invocation,
        Err(message) => argument_error(message),
    };
    let _program_arguments = match invocation.enter() {
        Ok(scope) => scope,
        Err(message) => argument_error(message),
    };
    let mut args = std::mem::take(&mut invocation.compiler);
    if let Some(code) = lsp_cli::dispatch(&args) {
        std::process::exit(code);
    }
    if let Some(code) = project_package::dispatch(&args) {
        std::process::exit(code);
    }
    if let Some(code) = project_vendor::dispatch(&args) {
        std::process::exit(code);
    }
    if let Some(code) = project_registry::dispatch(&args) {
        std::process::exit(code);
    }
    if let Some(code) = doctor_cli::dispatch(&args) {
        std::process::exit(code);
    }
    if let Some(code) = migration_cli::dispatch(&args) {
        std::process::exit(code);
    }
    if let Some(code) = project_cli::dispatch(&mut args) {
        std::process::exit(code);
    }
    if let Some(code) = frontend::dispatch(&mut args) {
        std::process::exit(code);
    }
    match invocation.legacy(args) {
        Ok(args) => runtime::entry(args),
        Err(message) => argument_error(message),
    }
}

fn argument_error(message: &str) -> ! {
    use std::io::Write;
    let _ = writeln!(std::io::stderr().lock(), "error: {message}");
    std::process::exit(2);
}
