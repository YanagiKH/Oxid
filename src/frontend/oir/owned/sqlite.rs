//! Fallible connection ownership in the hosted resource registry.
use super::*;
use crate::frontend::builtin_catalog::experimental::Function;
use std::ffi::c_void;

unsafe extern "C" {
    fn oxid_db_open(path: *const u8, length: i32, db: *mut *mut c_void) -> i32;
    fn oxid_db_run(
        db: *mut c_void,
        sql: *const u8,
        length: i32,
        operation: i32,
        value: *mut i32,
    ) -> i32;
    fn oxid_db_close(db: *mut c_void);
}

pub(super) struct Connection(NonNull<c_void>);

const _: () = {
    assert!(size_of::<Connection>() <= DB_CONTROL as usize);
    assert!(std::mem::align_of::<Connection>() <= std::mem::align_of::<Header>());
};

impl Drop for Connection {
    fn drop(&mut self) {
        // SAFETY: the connection belongs exclusively to this heap node.
        unsafe { oxid_db_close(self.0.as_ptr()) }
    }
}

impl Heap {
    pub(super) fn sqlite_open(&mut self, path: &[u8]) -> Result<OpenValue> {
        let node = match self.reserve_file_node(
            DB_NODE,
            DB_CONTROL,
            ALLOCATION_CHARGE + u64::from(DB_CONTROL),
        )? {
            Ok(node) => node,
            Err(value) => return Ok(value),
        };
        let mut handle = std::ptr::null_mut();
        // SAFETY: the validated path is shorter than 4096 bytes and borrowed only during this call.
        let code = unsafe { oxid_db_open(path.as_ptr(), path.len() as i32, &mut handle) };
        let Some(connection) = NonNull::new(handle) else {
            self.unlink(node);
            return Ok(OpenValue::Error(code));
        };
        // SAFETY: only a successful open transfers the non-null handle. The
        // initialized marker publishes the connection after writing its tail.
        let identity = unsafe {
            node.as_ptr()
                .add(1)
                .cast::<Connection>()
                .write(Connection(connection));
            (*node.as_ptr()).initialized = 0;
            (*node.as_ptr()).identity
        };
        Ok(OpenValue::Opened(FileDescriptor {
            identity,
            reserved: 0,
        }))
    }

    pub(in crate::frontend::oir::owned) fn sqlite_run(
        &self,
        value: &FileDescriptor,
        sql: &[u8],
        operation: Function,
    ) -> Result<std::result::Result<Option<i32>, i32>> {
        let Some(node) = self.locate_file(value)? else {
            return Ok(Err(9));
        };
        // SAFETY: a live database node contains an initialized Connection.
        // The validated exclusive file loan keeps it live during the call.
        let connection = unsafe {
            if node.as_ref().capacity != DB_NODE {
                return Ok(Err(22));
            }
            &*node.as_ptr().add(1).cast::<Connection>()
        };
        let Ok(length) = i32::try_from(sql.len()) else {
            return Ok(Err(18));
        };
        let opcode = match operation {
            Function::SqliteExecute => 0,
            Function::SqliteQueryI32 => 1,
            Function::SqliteStartExecute => 2,
            Function::SqliteStartQueryI32 => 3,
            Function::SqlitePoll => 4,
            Function::SqliteCancel => 5,
            _ => return Ok(Err(21)),
        };
        let mut number = 0;
        // SAFETY: submissions copy the SQL before returning. Only the owner
        // writes to number. Neither borrowed pointer reaches a worker.
        let code = unsafe {
            oxid_db_run(
                connection.0.as_ptr(),
                sql.as_ptr(),
                length,
                opcode,
                &mut number,
            )
        };
        Ok(match (matches!(opcode, 1 | 4), code) {
            (true, 100) => Ok(Some(number)),
            (true, 101) | (false, 0) => Ok(None),
            (_, code) => Err(code),
        })
    }
}
