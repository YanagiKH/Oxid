use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering};

#[link(name = "oxid_library")]
unsafe extern "C" {
    fn oxid_library_batch_v1(
        args: *const i32,
        arg_count: u64,
        rows: u64,
        out: *mut i32,
        finish: extern "C" fn(*mut c_void, i32, u64),
        context: *mut c_void,
    ) -> i32;
}

static RELEASES: AtomicUsize = AtomicUsize::new(0);
struct Request {
    args: [i32; 4],
    out: [i32; 2],
    expected: i32,
    thread: std::thread::ThreadId,
}
impl Drop for Request {
    fn drop(&mut self) {
        RELEASES.fetch_add(1, Ordering::SeqCst);
    }
}

extern "C" fn finish(context: *mut c_void, status: i32, completed: u64) {
    // SAFETY: one Box is transferred to exactly one synchronous completion.
    let request = unsafe { Box::from_raw(context.cast::<Request>()) };
    let valid = request.thread == std::thread::current().id()
        && status == request.expected
        && completed == if status == 0 { 2 } else { 1 }
        && request.out == [request.args[0] / 2, if status == 0 { -2 } else { 99 }];
    if !valid {
        std::process::abort();
    }
}

fn main() {
    let workers: Vec<_> = (1..=8)
        .map(|i| {
            std::thread::spawn(move || {
                for n in 0..100 {
                    let expected = if n % 2 == 0 { 0 } else { 2 };
                    let request = Box::into_raw(Box::new(Request {
                        args: [i * n, 2, -4, 2 - expected],
                        out: [98, 99],
                        expected,
                        thread: std::thread::current().id(),
                    }));
                    // SAFETY: the two arrays are disjoint and live until finish.
                    let status = unsafe {
                        oxid_library_batch_v1(
                            (&raw const (*request).args).cast(),
                            4,
                            2,
                            (&raw mut (*request).out).cast(),
                            finish,
                            request.cast(),
                        )
                    };
                    assert_eq!(status, expected);
                }
            })
        })
        .collect();
    for worker in workers {
        worker.join().unwrap();
    }
    assert_eq!(RELEASES.load(Ordering::SeqCst), 800);
}
