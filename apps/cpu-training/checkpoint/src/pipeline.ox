use crate::tensor::TensorResult;
use crate::tensor::Error;
use crate::tensor::model::Model;
use crate::tensor::optimizer::State;
use crate::tensor::data::Dataset;
use crate::tensor::data::Sampler;
use crate::tensor::data::session::Restored;

pub struct Recovery { pub model: Model, pub optimizer: State, pub dataset: Dataset, pub sampler: Sampler, pub slot: i32 }

pub fn save_dataset(path: &[u8], data: &Dataset) -> TensorResult<()>{
    let encoded = crate::tensor::data::checkpoint::encode(&*data);
    match encoded { TensorResult::Ok(bytes) => { return crate::storage::save_bytes(&*path, &bytes); }, TensorResult::Err(error) => { return TensorResult::<()>:: Err(error); } }
}

pub fn load_dataset(path: &[u8]) -> TensorResult<Dataset>{
    let loaded = crate::storage::load_bytes(&*path);
    match loaded { TensorResult::Ok(bytes) => { return crate::tensor::data::checkpoint::decode(&bytes); }, TensorResult::Err(error) => { return TensorResult::<Dataset>:: Err(error); } }
}

pub fn save(path: &[u8], model: &Model, state: &State, data: &Dataset, sampler: &Sampler) -> TensorResult<()>{
    let encoded = crate::tensor::data::session::encode(&*model, &*state, &*data, &*sampler);
    match encoded { TensorResult::Ok(bytes) => { return crate::storage::save_bytes(&*path, &bytes); }, TensorResult::Err(error) => { return TensorResult::<()>:: Err(error); } }
}

pub fn load(path: &[u8]) -> TensorResult<Restored>{
    let loaded = crate::storage::load_bytes(&*path);
    match loaded { TensorResult::Ok(bytes) => { return crate::tensor::data::session::decode(&bytes); }, TensorResult::Err(error) => { return TensorResult::<Restored>:: Err(error); } }
}

fn selected(restored: Restored, slot: i32) -> TensorResult<Recovery>{
    let Restored { model: model, optimizer: optimizer, dataset: dataset, sampler: sampler } = restored;
    return TensorResult::Ok(Recovery { model: model, optimizer: optimizer, dataset: dataset, sampler: sampler, slot: slot });
}

fn second_only(path: &[u8]) -> TensorResult<Recovery>{
    let loaded = load(&*path);
    match loaded { TensorResult::Ok(restored) => { return selected(restored, 1); }, TensorResult::Err(error) => { return TensorResult::<Recovery>:: Err(error); } }
}

fn select(first: Restored, second: TensorResult<Restored>) -> TensorResult<Recovery>{
    match second {
        TensorResult::Ok(other) => {
            if crate::tensor::data::batch_count(&other.sampler) > crate::tensor::data::batch_count(&first.sampler) { return selected(other, 1); }
            return selected(first, 0);
        },
        TensorResult::Err(error) => {
            let fallback = crate::recoverable(error);
            match fallback { TensorResult::Ok(done) => { return selected(first, 0); }, TensorResult::Err(fatal) => { return TensorResult::<Recovery>:: Err(fatal); } }
        }
    }
}

pub fn load_latest(first_path: &[u8], second_path: &[u8]) -> TensorResult<Recovery>{
    let first = load(&*first_path);
    match first {
        TensorResult::Ok(restored) => { return select(restored, load(&*second_path)); },
        TensorResult::Err(error) => {
            let fallback = crate::recoverable(error);
            match fallback { TensorResult::Ok(done) => { return second_only(&*second_path); }, TensorResult::Err(fatal) => { return TensorResult::<Recovery>:: Err(fatal); } }
        }
    }
}
