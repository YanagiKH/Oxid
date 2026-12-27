//! One initial build and one rebuild per empty input line. Each request
//! discovers the project again so manifest and lock edits are effective.
use super::*;
use std::io::Read;

pub(super) fn run(args: &mut Vec<String>, options: &Options) -> i32 {
    if options.invalid
        || options.project_test_seen
        || options.edition.as_deref() == Some("legacy-0.9")
    {
        return report_error(options, "build --session requires a typed project", false);
    }
    if let Err(reason) = options
        .validate_lock_options()
        .and_then(|()| validate_build_options(options))
    {
        return report_error(options, &reason, false);
    }
    if options.has_workspace_options() && !matches!(workspace::discover(), Ok(Some(_))) {
        return report_error(
            options,
            "workspace selection requires an enclosing typed workspace",
            false,
        );
    }
    // Keep at most one set of syntax trees per graph in the current scope.
    // The workspace loader bounds the scope and checks aggregate source use.
    let mut graphs: Vec<frontend::BuildSession> = Vec::new();
    let mut input = io::stdin().lock();
    loop {
        for graph in &mut graphs {
            graph.begin();
        }
        let Some(status) = dispatch_once(args, Options::scan(args), Some(&mut graphs)) else {
            return report_error(options, "build --session requires a typed project", false);
        };
        let (parsed, reused) = graphs
            .iter()
            .map(frontend::BuildSession::counts)
            .fold((0, 0), |(p, r), (a, b)| (p + a, r + b));
        let reused_graphs = graphs.iter().filter(|graph| graph.reused_graph()).count();
        let reused_functions: usize = graphs
            .iter()
            .map(frontend::BuildSession::reused_functions)
            .sum();
        let message = if options.json() {
            format!("{{\"schema_version\":1,\"edition\":\"typed-preview\",\"kind\":\"build-session\",\"success\":{},\"parsed_modules\":{parsed},\"reused_modules\":{reused},\"reused_graphs\":{reused_graphs},\"reused_functions\":{reused_functions}}}\n", status == 0)
        } else {
            let outcome = if status == 0 { "succeeded" } else { "failed" };
            format!("Build {outcome}. Modules parsed {parsed}, reused {reused}. Verified builds reused {reused_graphs}. Function types reused {reused_functions}.\n")
        };
        let mut out = io::stdout().lock();
        if out
            .write_all(message.as_bytes())
            .and_then(|()| out.flush())
            .is_err()
        {
            return 74;
        }
        drop(out);
        match next_request(&mut input) {
            Ok(true) => {}
            Ok(false) => return status,
            Err(error) => return report_error(options, &error, false),
        }
    }
}

// A malformed request must not grow a line buffer or trigger another build.
fn next_request(input: &mut impl Read) -> Result<bool, String> {
    let mut byte = [0];
    let mut cr = false;
    loop {
        match input.read(&mut byte) {
            Ok(0) if !cr => return Ok(false),
            Ok(1) if byte[0] == b'\n' => return Ok(true),
            Ok(1) if !cr && byte[0] == b'\r' => cr = true,
            Ok(_) => return Err("send an empty line to rebuild or close stdin to exit".into()),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(format!("cannot read build request: {error}")),
        }
    }
}
