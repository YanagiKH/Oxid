use alloc::bytes::GrowStatus;
use alloc::bytes::new;
use alloc::bytes::try_resize;
use crate::tensor::Tensor;
use crate::tensor::TensorResult;
use crate::tensor::Error;

pub struct State { pub weights: Tensor, pub updates: u64 }

fn finite(number: f64) -> bool {
    return ((number.to_bits() >> 52) & 2047u64) != 2047u64;
}

fn decode(bytes: &[u8]) -> TensorResult<State> {
    if bytes.len() != 124 { return TensorResult::<State>::Err(Error::InvalidCheckpoint); }
    let magic = b"OXRN0001";
    for index in 0..8 {
        if bytes[index] != magic[index] { return TensorResult::<State>::Err(Error::InvalidCheckpoint); }
    }
    if crate::tensor::codec::get32(&*bytes, 120) != crate::tensor::codec::checksum(&*bytes, 120) {
        return TensorResult::<State>::Err(Error::InvalidCheckpoint);
    }
    let updates = crate::tensor::codec::get64(&*bytes, 8);
    let loss = crate::tensor::codec::load(&*bytes, 2);
    if updates == 0u64 || !finite(loss) || loss < 0.0 { return TensorResult::<State>::Err(Error::InvalidCheckpoint); }
    let mut values = [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
    crate::tensor::codec::decode_values(&*bytes, 24, &mut values);
    for index in 0..12 {
        if !finite(values[index]) { return TensorResult::<State>::Err(Error::InvalidCheckpoint); }
    }
    let made = crate::tensor::from_slice(6, 2, &values);
    match made {
        TensorResult::Ok(weights) => { return TensorResult::Ok(State { weights: weights, updates: updates }); },
        TensorResult::Err(error) => { return TensorResult::<State>::Err(error); },
    }
}

pub fn load(path: &[u8]) -> TensorResult<State> {
    if path.len() == 0 {
        let initial = crate::network::initial();
        match initial {
            TensorResult::Ok(weights) => { return TensorResult::Ok(State { weights: weights, updates: 0u64 }); },
            TensorResult::Err(error) => { return TensorResult::<State>::Err(error); },
        }
    }
    let loaded = crate::storage::load_bytes(&*path);
    match loaded {
        TensorResult::Ok(bytes) => { return decode(&bytes); },
        TensorResult::Err(error) => { return TensorResult::<State>::Err(error); },
    }
}

pub fn save(path: &[u8], weights: &Tensor, updates: u64, loss: f64) -> TensorResult<()> {
    if !finite(loss) || loss < 0.0 { return TensorResult::<()>::Err(Error::NonFinite); }
    let mut values = [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0];
    let copied = crate::tensor::copy_values(&*weights, &mut values);
    match copied { TensorResult::Ok(done) => {}, TensorResult::Err(error) => { return TensorResult::<()>::Err(error); } }
    let mut bytes = new();
    let grown = try_resize(&mut bytes, 124, 0u8);
    match grown {
        GrowStatus::Ok => {},
        GrowStatus::CapacityOverflow => { return TensorResult::<()>::Err(Error::SizeOverflow); },
        GrowStatus::AllocationFailed => { return TensorResult::<()>::Err(Error::AllocationFailed); },
        GrowStatus::MemoryLimit => { return TensorResult::<()>::Err(Error::MemoryLimit); },
    }
    let magic = b"OXRN0001";
    crate::tensor::codec::write_magic(&mut bytes, &magic);
    crate::tensor::codec::put64(&mut bytes, 8, updates);
    crate::tensor::codec::store(&mut bytes, 2, loss);
    crate::tensor::codec::encode_values(&mut bytes, 24, &values);
    let crc = crate::tensor::codec::checksum(&bytes, 120);
    crate::tensor::codec::put32(&mut bytes, 120, crc);
    return crate::storage::save_new_bytes(&*path, &bytes);
}
