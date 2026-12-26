//! An initialized heap tail exclusively owns a direct child or its cached exit code.
use super::*;

#[repr(C)]
struct Child {
    pid: i32,
    code: i32,
}

const _: () = {
    assert!(size_of::<Child>() == CHILD_CONTROL as usize);
    assert!(std::mem::align_of::<Child>() <= std::mem::align_of::<Header>());
};

unsafe extern "C" {
    fn oxid_child_spawn(bytes: *const u8, length: i32, child: *mut Child) -> i32;
    fn oxid_child_poll(child: *mut Child, terminate: i32, code: *mut i32) -> i32;
    fn oxid_child_close(child: *mut Child) -> i32;
}

impl Heap {
    pub(super) fn spawn_child(&mut self, args: &[u8]) -> Result<OpenValue> {
        let node = match self.reserve_file_node(
            CHILD_NODE,
            CHILD_CONTROL,
            ALLOCATION_CHARGE + u64::from(CHILD_CONTROL),
        )? {
            Ok(node) => node,
            Err(value) => return Ok(value),
        };
        // SAFETY: the validated argument block is shorter than 4096 bytes. The
        // callee only borrows it during spawn and initializes the tail on success.
        let error = unsafe {
            oxid_child_spawn(
                args.as_ptr(),
                args.len() as i32,
                node.as_ptr().add(1).cast(),
            )
        };
        if error != 0 {
            self.unlink(node);
            return Ok(OpenValue::Error(error));
        }
        // SAFETY: the header now owns the initialized tail. No allocation or
        // admission step remains after the OS has accepted the child.
        let identity = unsafe {
            (*node.as_ptr()).initialized = 0;
            (*node.as_ptr()).identity
        };
        Ok(OpenValue::Opened(FileDescriptor {
            identity,
            reserved: 0,
        }))
    }

    pub(in crate::frontend::oir::owned) fn poll_child(
        &mut self,
        value: &FileDescriptor,
        terminate: bool,
    ) -> Result<std::result::Result<i32, i32>> {
        let Some(node) = self.locate_file(value)? else {
            return Ok(Err(9));
        };
        let mut code = 0;
        // SAFETY: a checked exclusive loan pins the live child node. The
        // runtime may reap it and cache the exit code, but never frees it.
        let error = unsafe {
            if node.as_ref().capacity != CHILD_NODE {
                return Ok(Err(22));
            }
            oxid_child_poll(node.as_ptr().add(1).cast(), i32::from(terminate), &mut code)
        };
        Ok(if error == 0 { Ok(code) } else { Err(error) })
    }
}

/// The caller owns a live child node and immediately retires its header.
pub(super) unsafe fn close(node: NonNull<Header>) -> std::result::Result<(), i32> {
    let error = unsafe { oxid_child_close(node.as_ptr().add(1).cast()) };
    if error == 0 {
        Ok(())
    } else {
        Err(error)
    }
}
