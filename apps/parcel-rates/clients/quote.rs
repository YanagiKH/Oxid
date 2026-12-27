use std::io::{self, BufRead, Read, Write};
use std::process::ExitCode;

mod rates {
    include!(env!("OXID_BINDINGS"));
}

fn parse(line: &[u8]) -> Option<[i32; 3]> {
    let line = line.strip_suffix(b"\n").unwrap_or(line);
    if line.len() > 128 {
        return None;
    }
    let mut fields = std::str::from_utf8(line)
        .ok()?
        .split([' ', '\t', '\r'])
        .filter(|field| !field.is_empty());
    let mut row = [0; 3];
    for value in &mut row {
        *value = fields.next()?.parse().ok()?;
    }
    fields.next().is_none().then_some(row)
}

fn main() -> io::Result<ExitCode> {
    // The matching library and generated binding are distributed together.
    let library = unsafe { rates::Library::linked() };
    let mut input = io::stdin().lock();
    let mut output = io::stdout().lock();
    let mut line = Vec::with_capacity(129);
    let mut rows = Vec::with_capacity(128);
    let mut prices = [0; 128];
    let mut number = 0_u64;
    loop {
        line.clear();
        let end = input.by_ref().take(129).read_until(b'\n', &mut line)? == 0;
        if !end {
            number += 1;
            let Some(row) = parse(&line) else {
                eprintln!("Invalid input on line {number}");
                return Ok(ExitCode::from(2));
            };
            rows.push(row);
        }
        if !rows.is_empty() && (end || rows.len() == prices.len()) {
            let prices = &mut prices[..rows.len()];
            if let Err(e) = library.batch(&rows, prices) {
                eprintln!(
                    "Batch failed with status {} after {} rows",
                    e.status, e.completed
                );
                return Ok(ExitCode::FAILURE);
            }
            for cost in prices {
                writeln!(output, "{cost}")?;
            }
            rows.clear();
        }
        if end {
            output.flush()?;
            return Ok(ExitCode::SUCCESS);
        }
    }
}
