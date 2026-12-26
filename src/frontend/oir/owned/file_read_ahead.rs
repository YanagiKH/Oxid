//! One bounded block per asynchronous file. Only the worker touches the OS
//! cursor. The interpreter copies from a published block into an active loan.
use super::FileAccess;
use std::sync::{Arc, Condvar, Mutex, TryLockError};
use std::thread::{Builder, JoinHandle};

pub(super) const BYTES: usize = 16 * 1024;
pub(super) const CONTROL: u32 = 256;
pub(super) const MAX_READERS: usize = 8;

struct Block {
    bytes: Vec<u8>,
    start: usize,
    result: Result<usize, i32>,
}
#[derive(Default)]
struct State {
    ready: Option<Block>,
    stopping: bool,
}
#[derive(Default)]
pub(super) struct Reader {
    state: Mutex<State>,
    changed: Condvar,
}
pub(super) struct Worker {
    pub(super) reader: Arc<Reader>,
    thread: JoinHandle<()>,
}
const _: () = {
    assert!(size_of::<Worker>() + size_of::<Reader>() + 2 * size_of::<usize>() <= CONTROL as usize);
    assert!(align_of::<Worker>() <= 8);
};

impl Worker {
    pub(super) fn start(fd: i32) -> Result<Self, i32> {
        let mut bytes = Vec::new();
        bytes.try_reserve_exact(BYTES).map_err(|_| 12)?;
        bytes.resize(BYTES, 0);
        let reader = Arc::new(Reader::default());
        let worker = Arc::clone(&reader);
        let thread = Builder::new()
            .stack_size(256 * 1024)
            .spawn(move || worker.run(fd, bytes))
            .map_err(|_| 11)?;
        Ok(Self { reader, thread })
    }

    pub(super) fn stop(self) {
        self.reader.state.lock().unwrap().stopping = true;
        self.reader.changed.notify_one();
        // A read already in the kernel may finish. Never let it outlive fd.
        let _ = self.thread.join();
    }
}

impl Reader {
    pub(super) fn wait(&self, milliseconds: i32) -> Result<(), i32> {
        let timeout =
            std::time::Duration::from_millis(u64::try_from(milliseconds).map_err(|_| 22)?);
        let state = self.state.lock().map_err(|_| 5)?;
        let pending = |state: &mut State| {
            !state.stopping
                && state
                    .ready
                    .as_ref()
                    .is_none_or(|block| matches!(block.result, Ok(n) if n > 0 && block.start == n))
        };
        let (mut state, _) = self
            .changed
            .wait_timeout_while(state, timeout, pending)
            .map_err(|_| 5)?;
        if state.stopping {
            Err(9)
        } else if pending(&mut state) {
            Err(11)
        } else {
            Ok(())
        }
    }

    fn run(&self, fd: i32, mut bytes: Vec<u8>) {
        loop {
            if self.state.lock().unwrap().stopping {
                return;
            }
            // This private buffer never aliases program memory. No lock is
            // held across the system call, so a poll can always return.
            let mut budget = BYTES;
            let result = FileAccess::ordinary(Some(fd))
                .read(&mut bytes, &mut budget)
                .expect("one block has an exact byte budget")
                .map_err(|code| if code == 11 { 5 } else { code });
            let mut state = self.state.lock().unwrap();
            if state.stopping {
                return;
            }
            state.ready = Some(Block {
                bytes,
                start: 0,
                result,
            });
            self.changed.notify_one();
            if !matches!(result, Ok(n) if n != 0) {
                return;
            }
            while !state.stopping && state.ready.as_ref().unwrap().start != result.unwrap() {
                state = self.changed.wait(state).unwrap();
            }
            if state.stopping {
                return;
            }
            bytes = state.ready.take().unwrap().bytes;
        }
    }

    pub(super) fn read(&self, output: &mut [u8], poll: bool) -> Result<usize, i32> {
        if output.is_empty() {
            return Ok(0);
        }
        let mut state = if poll {
            match self.state.try_lock() {
                Ok(state) => state,
                Err(TryLockError::WouldBlock) => return Err(11),
                Err(TryLockError::Poisoned(_)) => return Err(5),
            }
        } else {
            self.state.lock().unwrap()
        };
        loop {
            if state.stopping {
                return Err(9);
            }
            if let Some(block) = state.ready.as_mut() {
                let end = block.result?;
                if end == 0 {
                    return Ok(0);
                }
                if block.start < end {
                    let n = output.len().min(end - block.start);
                    output[..n].copy_from_slice(&block.bytes[block.start..block.start + n]);
                    block.start += n;
                    if block.start == end {
                        self.changed.notify_one();
                    }
                    return Ok(n);
                }
            }
            if poll {
                return Err(11);
            }
            state = self.changed.wait(state).unwrap();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn waiting_does_not_consume_bytes_or_treat_an_exhausted_block_as_readable() {
        let reader = Reader::default();
        assert_eq!(reader.wait(-1), Err(22));
        assert_eq!(reader.wait(0), Err(11));
        let start = Instant::now();
        assert_eq!(reader.wait(5), Err(11));
        assert!(start.elapsed() >= Duration::from_millis(5));
        reader.state.lock().unwrap().ready = Some(Block {
            bytes: vec![0, 42],
            start: 0,
            result: Ok(2),
        });
        assert_eq!(reader.wait(0), Ok(()));
        let mut output = [0; 2];
        assert_eq!(reader.read(&mut output[..1], true), Ok(1));
        assert_eq!(reader.wait(i32::MAX), Ok(()));
        assert_eq!(reader.read(&mut output[1..], true), Ok(1));
        assert_eq!(output, [0, 42]);
        assert_eq!(reader.wait(0), Err(11));
        reader.state.lock().unwrap().ready.as_mut().unwrap().result = Ok(0);
        assert_eq!(reader.wait(0), Ok(()));
        reader.state.lock().unwrap().ready.as_mut().unwrap().result = Err(4);
        assert_eq!(reader.wait(0), Ok(()));
        assert_eq!(reader.read(&mut output, true), Err(4));
    }
}
