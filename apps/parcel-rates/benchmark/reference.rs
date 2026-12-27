// Same interface as the generated Rust binding. The reference has no FFI.
#[derive(Clone, Copy)]
pub struct Library;

pub struct BatchError {
    pub status: i32,
    pub completed: usize,
}

fn quote([grams, zone, express]: [i32; 3]) -> i32 {
    if !(1..=30_000).contains(&grams) {
        return -1;
    }
    if !(1..=3).contains(&zone) {
        return -2;
    }
    if !(0..=1).contains(&express) {
        return -3;
    }
    let extra = (grams - 1) / 500;
    let distance = zone - 1;
    let standard = 350 + distance * 200 + extra * (65 + distance * 35);
    if express == 1 {
        (standard * 3 + 1) / 2
    } else {
        standard
    }
}

impl Library {
    pub fn linked() -> Self {
        Self
    }

    pub fn batch(self, input: &[[i32; 3]], output: &mut [i32]) -> Result<(), BatchError> {
        if input.len() != output.len() {
            return Err(BatchError {
                status: 4,
                completed: 0,
            });
        }
        for (parcel, price) in input.iter().zip(output) {
            *price = quote(*parcel);
        }
        Ok(())
    }
}
