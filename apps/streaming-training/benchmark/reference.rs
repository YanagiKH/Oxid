use std::fs::File;
use std::io::{self, BufReader, Read, Write};
use std::path::Path;
use std::process::ExitCode;

type Row = [f64; 3];

fn invalid_data() -> io::Error {
    io::Error::from(io::ErrorKind::InvalidData)
}

fn batches(
    path: &Path,
    batch_size: usize,
    mut consume: impl FnMut(&[Row]) -> io::Result<()>,
) -> io::Result<usize> {
    if !path.metadata()?.is_file() {
        return Err(invalid_data());
    }
    let mut source = BufReader::with_capacity(4096, File::open(path)?);
    let mut header = [0; 24];
    source.read_exact(&mut header)?;
    let count = u32::from_le_bytes(header[8..12].try_into().unwrap()) as usize;
    if &header[..8] != b"OXDS0001"
        || !(1..=i32::MAX as usize).contains(&count)
        || header[12..] != [2, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0]
    {
        return Err(invalid_data());
    }
    let mut batch = Vec::new();
    batch
        .try_reserve_exact(count.min(batch_size))
        .map_err(io::Error::other)?;
    let mut remaining = count;
    while remaining > 0 {
        let size = remaining.min(batch_size);
        batch.clear();
        for _ in 0..size {
            let mut bytes = [0; 24];
            source.read_exact(&mut bytes)?;
            let values: Row = std::array::from_fn(|column| {
                f64::from_le_bytes(bytes[8 * column..8 * column + 8].try_into().unwrap())
            });
            if values.iter().any(|value| !value.is_finite()) {
                return Err(invalid_data());
            }
            batch.push(values);
        }
        remaining -= size;
        if remaining == 0 && source.read(&mut [0; 1])? != 0 {
            return Err(invalid_data());
        }
        consume(&batch)?;
    }
    Ok(count)
}

#[derive(Default)]
struct Model {
    first: [[f64; 8]; 2],
    hidden_bias: [f64; 8],
    second: [f64; 8],
    output_bias: f64,
}

impl Model {
    fn initialized() -> Self {
        let mut model = Self::default();
        let mut state = 42_u32;
        let mut draw = |scale| {
            state ^= state << 13;
            state ^= state >> 17;
            state ^= state << 5;
            (f64::from(state >> 8) / 16777216.0 * 2.0 - 1.0) * scale
        };
        for value in model.first.iter_mut().flatten() {
            *value = draw(3.0_f64.sqrt());
        }
        for value in &mut model.second {
            *value = draw(0.75_f64.sqrt());
        }
        model
    }

    fn forward(&self, row: &Row) -> ([f64; 8], f64) {
        let hidden = std::array::from_fn(|index| {
            (row[0] * self.first[0][index]
                + row[1] * self.first[1][index]
                + self.hidden_bias[index])
                .max(0.0)
        });
        let estimate = hidden
            .iter()
            .zip(self.second)
            .map(|(a, b)| a * b)
            .sum::<f64>();
        (hidden, estimate + self.output_bias)
    }

    fn train(&mut self, batch: &[Row]) -> io::Result<()> {
        let mut gradient = Self::default();
        for row in batch {
            let (hidden, predicted) = self.forward(row);
            let residual = 2.0 * (predicted - row[2]) / batch.len() as f64;
            gradient.output_bias += residual;
            for (index, value) in hidden.into_iter().enumerate() {
                gradient.second[index] += value * residual;
                let previous = if value > 0.0 {
                    residual * self.second[index]
                } else {
                    0.0
                };
                gradient.hidden_bias[index] += previous;
                gradient.first[0][index] += row[0] * previous;
                gradient.first[1][index] += row[1] * previous;
            }
        }
        for (value, derivative) in self
            .first
            .iter_mut()
            .flatten()
            .zip(gradient.first.into_iter().flatten())
            .chain(self.hidden_bias.iter_mut().zip(gradient.hidden_bias))
            .chain(self.second.iter_mut().zip(gradient.second))
            .chain(std::iter::once((
                &mut self.output_bias,
                gradient.output_bias,
            )))
        {
            *value -= 0.05 * derivative;
            if !value.is_finite() {
                return Err(invalid_data());
            }
        }
        Ok(())
    }

    fn loss(&self, path: &Path, batch_size: usize) -> io::Result<(usize, f64)> {
        let mut sum = 0.0;
        let rows = batches(path, batch_size, |batch| {
            for row in batch {
                let residual = self.forward(row).1 - row[2];
                sum += residual * residual;
            }
            if !sum.is_finite() {
                return Err(invalid_data());
            }
            Ok(())
        })?;
        Ok((rows, sum / rows as f64))
    }
}

fn fit(path: &Path, maximum: usize, batch_size: usize, target: f64) -> io::Result<()> {
    let mut model = Model::initialized();
    let (rows, initial) = model.loss(path, batch_size)?;
    let mut loss = initial;
    let mut epochs = 0;
    let mut updates = 0;
    while epochs < maximum && loss > target {
        let trained = batches(path, batch_size, |batch| {
            model.train(batch)?;
            updates += 1;
            Ok(())
        })?;
        let (evaluated, measured) = model.loss(path, batch_size)?;
        if trained != rows || evaluated != rows {
            return Err(invalid_data());
        }
        epochs += 1;
        loss = measured;
    }
    writeln!(
        io::stdout(),
        "Rows: {rows}\nEpochs: {epochs}\nBatches: {updates}\nInitial MSE: {initial:.5e}\nFinal MSE: {loss:.5e}"
    )
}

fn main() -> ExitCode {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let [path, maximum, batch_size, target] = args.as_slice() else {
        return ExitCode::from(2);
    };
    let (Some(maximum), Some(batch_size), Some(target)) = (
        maximum.to_str().and_then(|text| text.parse::<usize>().ok()),
        batch_size
            .to_str()
            .and_then(|text| text.parse::<usize>().ok()),
        target.to_str().and_then(|text| text.parse::<f64>().ok()),
    ) else {
        return ExitCode::from(2);
    };
    if !(1..=1_000_000).contains(&maximum)
        || !(1..=i32::MAX as usize).contains(&batch_size)
        || !target.is_finite()
        || target < 0.0
    {
        return ExitCode::from(2);
    }
    if fit(Path::new(path), maximum, batch_size, target).is_err() {
        return ExitCode::FAILURE;
    }
    ExitCode::SUCCESS
}
