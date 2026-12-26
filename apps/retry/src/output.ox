use std::io::WriteSomeStatus;
use std::io::write_some;
use std::io::write_stderr;
use std::process::termination_requested;

fn deliver(text: &[u8], errors: bool) -> WriteSomeStatus {
    if errors { return write_stderr(&*text); }
    return write_some(&*text);
}

pub fn write(text: &[u8], errors: bool) -> bool {
    let mut offset = 0;
    let length = text.len();
    while offset < length {
        if termination_requested() { return false; }
        let written = deliver(&*text[offset..length], errors);
        match written {
            WriteSomeStatus::Written(count) => {
                if count <= 0 { return false; }
                offset = offset + count;
            },
            WriteSomeStatus::Error(code) => {
                if code != 4 || termination_requested() { return false; }
            },
        }
    }
    return true;
}
