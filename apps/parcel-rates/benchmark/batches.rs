// Both implementations use this driver. Load all rows once and price them
// repeatedly, without text formatting or disk I/O inside the pricing loop.
use std::hint::black_box;
use std::io::{self, Read, Write};

mod rates {
    include!(env!("OXID_BINDINGS"));
}

const ROWS: usize = 128;
const PASSES: usize = 32;

fn main() -> io::Result<()> {
    let mut bytes = Vec::new();
    io::stdin().lock().read_to_end(&mut bytes)?;
    if bytes.is_empty() || bytes.len() % 12 != 0 {
        return Err(io::Error::from(io::ErrorKind::InvalidData));
    }
    let rows: Vec<[i32; 3]> = bytes
        .chunks_exact(12)
        .map(|row| {
            std::array::from_fn(|i| i32::from_le_bytes(row[i * 4..][..4].try_into().unwrap()))
        })
        .collect();
    // The benchmark builds and loads the generated library and binding together.
    let library = unsafe { rates::Library::linked() };
    let mut output = vec![0i32; rows.len()];
    if let Err(e) = library.batch(&rows[..1], &mut []) {
        assert_eq!((e.status, e.completed), (4, 0));
    } else {
        panic!("a mismatched output was accepted");
    }
    for _ in 0..PASSES {
        for (args, out) in rows.chunks(ROWS).zip(output.chunks_mut(ROWS)) {
            if let Err(e) = library.batch(black_box(args), out) {
                panic!(
                    "batch failed with status {} after {} rows",
                    e.status, e.completed
                );
            }
            black_box(out);
        }
    }
    let mut stdout = io::BufWriter::new(io::stdout().lock());
    for price in output {
        stdout.write_all(&price.to_le_bytes())?;
    }
    stdout.flush()
}
