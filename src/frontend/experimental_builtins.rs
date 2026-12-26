//! Closed facts for the experimental buffer/binary slice. These identities
//! authorize nothing until source association and the ordinary OIR proof pass.
use super::{AggregateTy, BorrowKind, BorrowedTy, EnumId, ParameterTy, Ty, ValueTy};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub(in crate::frontend) enum Item {
    ByteBuf,
    GrowStatus,
    ReadSomeStatus,
    WriteSomeStatus,
    New,
    Len,
    Capacity,
    Reserve,
    Push,
    Extend,
    Resize,
    Truncate,
    ReadSome,
    WriteSome,
    Take,
    File,
    OpenResult,
    FileStatus,
    OpenRead,
    Create,
    FileReadSome,
    FileWriteSome,
    SyncAll,
    Close,
    ArgStatus,
    ArgCount,
    ArgBytes,
    SeekAbsolute,
    // These identities are never members of the historical ALL inventory.
    EnableTermination,
    TerminationRequested,
    WaitForTermination,
    MonotonicMillis,
    SleepMillis,
    UnixMillis,
    OpenAppend,
    WriteStderr,
    WaitForStdin,
    OpenRegularRead,
    ReadVariable,
    CreateNew,
    AllocationId,
    RandomU32,
    TryOpenLocked,
    OpenAsync,
    TryReadSome,
    WaitReadable,
    ListenLoopback,
    TryAccept,
    EnableTls,
    SqliteOpen,
    SqliteExecute,
    SqliteQueryI32,
    SqliteStartExecute,
    SqliteStartQueryI32,
    SqlitePoll,
    SqliteCancel,
    Spawn,
    TryWait,
    Terminate,
    ConnectIpv4,
    PollConnect,
    ConnectTlsIpv4,
    ConnectTlsHost,
    ConnectTlsHostAsync,
}
impl Item {
    pub const ALL: [Self; 56] = [
        Self::ByteBuf,
        Self::GrowStatus,
        Self::ReadSomeStatus,
        Self::WriteSomeStatus,
        Self::New,
        Self::Len,
        Self::Capacity,
        Self::Reserve,
        Self::Push,
        Self::Extend,
        Self::Resize,
        Self::Truncate,
        Self::ReadSome,
        Self::WriteSome,
        Self::Take,
        Self::File,
        Self::OpenResult,
        Self::FileStatus,
        Self::OpenRead,
        Self::Create,
        Self::FileReadSome,
        Self::FileWriteSome,
        Self::SyncAll,
        Self::Close,
        Self::ArgStatus,
        Self::ArgCount,
        Self::ArgBytes,
        Self::SeekAbsolute,
        Self::OpenAppend,
        Self::WriteStderr,
        Self::OpenRegularRead,
        Self::ReadVariable,
        Self::CreateNew,
        Self::AllocationId,
        Self::TryOpenLocked,
        Self::OpenAsync,
        Self::TryReadSome,
        Self::WaitReadable,
        Self::ListenLoopback,
        Self::TryAccept,
        Self::EnableTls,
        Self::SqliteOpen,
        Self::SqliteExecute,
        Self::SqliteQueryI32,
        Self::SqliteStartExecute,
        Self::SqliteStartQueryI32,
        Self::SqlitePoll,
        Self::SqliteCancel,
        Self::Spawn,
        Self::TryWait,
        Self::Terminate,
        Self::ConnectIpv4,
        Self::PollConnect,
        Self::ConnectTlsIpv4,
        Self::ConnectTlsHost,
        Self::ConnectTlsHostAsync,
    ];
    pub fn name(self) -> &'static str {
        match self {
            Self::ByteBuf => "ByteBuf",
            Self::GrowStatus => "GrowStatus",
            Self::ReadSomeStatus => "ReadSomeStatus",
            Self::WriteSomeStatus => "WriteSomeStatus",
            Self::New => "new",
            Self::Len => "len",
            Self::Capacity => "capacity",
            Self::Reserve => "try_reserve",
            Self::Push => "try_push",
            Self::Extend => "try_extend",
            Self::Resize => "try_resize",
            Self::Truncate => "truncate",
            Self::ReadSome => "read_some",
            Self::WriteSome => "write_some",
            Self::Take => "take",
            Self::File => "File",
            Self::OpenResult => "OpenResult",
            Self::FileStatus => "FileStatus",
            Self::OpenRead => "open_read",
            Self::OpenRegularRead => "open_regular_read",
            Self::ReadVariable => "read_variable",
            Self::Create => "create",
            Self::CreateNew => "create_new",
            Self::TryOpenLocked => "try_open_locked",
            Self::OpenAsync => "open_async",
            Self::TryReadSome => "try_read_some",
            Self::WaitReadable => "wait_readable",
            Self::ListenLoopback => "listen_loopback",
            Self::TryAccept => "try_accept",
            Self::EnableTls => "enable_tls",
            Self::SqliteOpen => "open",
            Self::SqliteExecute => "execute",
            Self::SqliteQueryI32 => "query_i32",
            Self::SqliteStartExecute => "start_execute",
            Self::SqliteStartQueryI32 => "start_query_i32",
            Self::SqlitePoll => "poll",
            Self::SqliteCancel => "cancel",
            Self::Terminate => "terminate",
            Self::ConnectIpv4 => "connect_ipv4",
            Self::PollConnect => "poll_connect",
            Self::ConnectTlsIpv4 => "connect_tls_ipv4",
            Self::ConnectTlsHost => "connect_tls_host",
            Self::ConnectTlsHostAsync => "connect_tls_host_async",
            Self::TryWait => "try_wait",
            Self::Spawn => "spawn",
            Self::AllocationId => "allocation_id",
            Self::FileReadSome => "read_some",
            Self::FileWriteSome => "write_some",
            Self::SyncAll => "sync_all",
            Self::Close => "close",
            Self::ArgStatus => "ArgStatus",
            Self::ArgCount => "arg_count",
            Self::ArgBytes => "arg_bytes",
            Self::SeekAbsolute => "seek_absolute",
            Self::OpenAppend => "open_append",
            Self::WriteStderr => "write_stderr",
            Self::EnableTermination => "enable_termination_notifications",
            Self::TerminationRequested => "termination_requested",
            Self::WaitForTermination => "wait_for_termination",
            Self::WaitForStdin => "wait_for_stdin",
            Self::MonotonicMillis => "monotonic_millis",
            Self::SleepMillis => "sleep_millis",
            Self::UnixMillis => "unix_millis",
            Self::RandomU32 => "try_u32",
        }
    }
    pub fn family(self) -> usize {
        match self {
            Self::ReadSomeStatus | Self::ReadSome => 1,
            Self::WriteSomeStatus | Self::WriteSome | Self::WriteStderr => 2,
            Self::File
            | Self::OpenResult
            | Self::FileStatus
            | Self::OpenRead
            | Self::OpenRegularRead
            | Self::Create
            | Self::CreateNew
            | Self::TryOpenLocked
            | Self::OpenAsync
            | Self::ListenLoopback
            | Self::TryAccept
            | Self::EnableTls
            | Self::SqliteOpen
            | Self::SqliteExecute
            | Self::SqliteQueryI32
            | Self::SqliteStartExecute
            | Self::SqliteStartQueryI32
            | Self::SqlitePoll
            | Self::SqliteCancel
            | Self::Spawn
            | Self::ConnectIpv4
            | Self::ConnectTlsIpv4
            | Self::ConnectTlsHost
            | Self::ConnectTlsHostAsync
            | Self::TryWait
            | Self::Terminate
            | Self::PollConnect
            | Self::FileReadSome
            | Self::TryReadSome
            | Self::WaitReadable
            | Self::FileWriteSome
            | Self::SyncAll
            | Self::Close
            | Self::SeekAbsolute
            | Self::OpenAppend => 3,
            Self::ArgStatus | Self::ArgCount | Self::ArgBytes | Self::ReadVariable => 4,
            Self::EnableTermination
            | Self::TerminationRequested
            | Self::WaitForTermination
            | Self::WaitForStdin => 5,
            Self::MonotonicMillis | Self::SleepMillis | Self::UnixMillis => 6,
            Self::RandomU32 => 7,
            _ => 0,
        }
    }
    pub fn path(self) -> [&'static str; 3] {
        match self.family() {
            0 => ["alloc", "bytes", self.name()],
            3 if matches!(
                self,
                Self::ListenLoopback
                    | Self::TryAccept
                    | Self::EnableTls
                    | Self::ConnectIpv4
                    | Self::ConnectTlsIpv4
                    | Self::ConnectTlsHost
                    | Self::ConnectTlsHostAsync
                    | Self::PollConnect
            ) =>
            {
                ["std", "net", self.name()]
            }
            3 if matches!(
                self,
                Self::SqliteOpen
                    | Self::SqliteExecute
                    | Self::SqliteQueryI32
                    | Self::SqliteStartExecute
                    | Self::SqliteStartQueryI32
                    | Self::SqlitePoll
                    | Self::SqliteCancel
            ) =>
            {
                ["std", "sqlite", self.name()]
            }
            3 if matches!(self, Self::Spawn | Self::TryWait | Self::Terminate) => {
                ["std", "process", self.name()]
            }
            3 => ["std", "fs", self.name()],
            4 => ["std", "env", self.name()],
            5 => ["std", "process", self.name()],
            6 => ["std", "time", self.name()],
            7 => ["std", "random", self.name()],
            _ => ["std", "io", self.name()],
        }
    }
    pub fn function(self) -> Option<Function> {
        Some(match self {
            Self::New => Function::New,
            Self::Len => Function::Len,
            Self::Capacity => Function::Capacity,
            Self::Reserve => Function::Reserve,
            Self::Push => Function::Push,
            Self::Extend => Function::Extend,
            Self::Resize => Function::Resize,
            Self::Truncate => Function::Truncate,
            Self::ReadSome => Function::ReadSome,
            Self::WriteSome => Function::WriteSome,
            Self::Take => Function::Take,
            Self::OpenRead => Function::OpenRead,
            Self::OpenRegularRead => Function::OpenRegularRead,
            Self::ReadVariable => Function::ReadVariable,
            Self::Create => Function::Create,
            Self::CreateNew => Function::CreateNew,
            Self::TryOpenLocked => Function::TryOpenLocked,
            Self::OpenAsync => Function::OpenAsync,
            Self::TryReadSome => Function::TryReadSome,
            Self::WaitReadable => Function::WaitReadable,
            Self::ListenLoopback => Function::ListenLoopback,
            Self::TryAccept => Function::TryAccept,
            Self::EnableTls => Function::EnableTls,
            Self::SqliteOpen => Function::SqliteOpen,
            Self::SqliteExecute => Function::SqliteExecute,
            Self::SqliteQueryI32 => Function::SqliteQueryI32,
            Self::SqliteStartExecute => Function::SqliteStartExecute,
            Self::SqliteStartQueryI32 => Function::SqliteStartQueryI32,
            Self::SqlitePoll => Function::SqlitePoll,
            Self::SqliteCancel => Function::SqliteCancel,
            Self::Terminate => Function::Terminate,
            Self::ConnectIpv4 => Function::ConnectIpv4,
            Self::PollConnect => Function::PollConnect,
            Self::ConnectTlsIpv4 => Function::ConnectTlsIpv4,
            Self::ConnectTlsHost => Function::ConnectTlsHost,
            Self::ConnectTlsHostAsync => Function::ConnectTlsHostAsync,
            Self::TryWait => Function::TryWait,
            Self::Spawn => Function::Spawn,
            Self::AllocationId => Function::AllocationId,
            Self::FileReadSome => Function::FileReadSome,
            Self::FileWriteSome => Function::FileWriteSome,
            Self::SyncAll => Function::SyncAll,
            Self::Close => Function::Close,
            Self::ArgCount => Function::ArgCount,
            Self::ArgBytes => Function::ArgBytes,
            Self::SeekAbsolute => Function::SeekAbsolute,
            Self::OpenAppend => Function::OpenAppend,
            Self::WriteStderr => Function::WriteStderr,
            Self::EnableTermination => Function::EnableTermination,
            Self::TerminationRequested => Function::TerminationRequested,
            Self::WaitForTermination => Function::WaitForTermination,
            Self::WaitForStdin => Function::WaitForStdin,
            Self::MonotonicMillis => Function::MonotonicMillis,
            Self::SleepMillis => Function::SleepMillis,
            Self::UnixMillis => Function::UnixMillis,
            Self::RandomU32 => Function::RandomU32,

            _ => return None,
        })
    }
    pub fn enumeration(self) -> Option<Enumeration> {
        match self {
            Self::GrowStatus => Some(Enumeration::Grow),
            Self::ReadSomeStatus => Some(Enumeration::Read),
            Self::WriteSomeStatus => Some(Enumeration::Write),
            Self::OpenResult => Some(Enumeration::Open),
            Self::FileStatus => Some(Enumeration::File),
            Self::ArgStatus => Some(Enumeration::Arguments),
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::frontend) enum Enumeration {
    Grow,
    Read,
    Write,
    Open,
    File,
    Arguments,
}
impl Enumeration {
    pub const ALL: [Self; 6] = [
        Self::Grow,
        Self::Read,
        Self::Write,
        Self::Open,
        Self::File,
        Self::Arguments,
    ];
    pub fn item(self) -> Item {
        match self {
            Self::Grow => Item::GrowStatus,
            Self::Read => Item::ReadSomeStatus,
            Self::Write => Item::WriteSomeStatus,
            Self::Open => Item::OpenResult,
            Self::File => Item::FileStatus,
            Self::Arguments => Item::ArgStatus,
        }
    }
    pub fn members(self) -> &'static [&'static str] {
        match self {
            Self::Grow => &["Ok", "CapacityOverflow", "AllocationFailed", "MemoryLimit"],
            Self::Read => &["Data", "Eof", "Error"],
            Self::Write => &["Written", "Error"],
            Self::Open => &["Opened", "Error", "MemoryLimit", "AllocationFailed"],
            Self::File => &["Ok", "Error"],
            Self::Arguments => &["Copied", "TooSmall", "Missing", "TooLong"],
        }
    }
    pub fn payload(self, member: usize) -> Option<Ty> {
        match (self, member) {
            (Self::Read, 0 | 2) | (Self::Write, 0 | 1) | (Self::Open | Self::File, 1) => {
                Some(Ty::I32)
            }
            (Self::Arguments, 0 | 1) => Some(Ty::I32),
            _ => None,
        }
    }
    pub fn value_payload(self, member: usize) -> Option<ValueTy> {
        if self == Self::Open && member == 0 {
            Some(ValueTy::Owned(AggregateTy::File))
        } else {
            self.payload(member).map(ValueTy::Scalar)
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::frontend) enum Function {
    New,
    Len,
    Capacity,
    Reserve,
    Push,
    Extend,
    Resize,
    Truncate,
    ReadSome,
    WriteSome,
    Take,
    OpenRead,
    Create,
    FileReadSome,
    FileWriteSome,
    SyncAll,
    Close,
    ArgCount,
    ArgBytes,
    SeekAbsolute,
    EnableTermination,
    TerminationRequested,
    WaitForTermination,
    MonotonicMillis,
    SleepMillis,
    UnixMillis,
    OpenAppend,
    WriteStderr,
    WaitForStdin,
    OpenRegularRead,
    ReadVariable,
    CreateNew,
    AllocationId,
    RandomU32,
    TryOpenLocked,
    OpenAsync,
    TryReadSome,
    WaitReadable,
    ListenLoopback,
    TryAccept,
    EnableTls,
    SqliteOpen,
    SqliteExecute,
    SqliteQueryI32,
    SqliteStartExecute,
    SqliteStartQueryI32,
    SqlitePoll,
    SqliteCancel,
    Spawn,
    TryWait,
    Terminate,
    ConnectIpv4,
    PollConnect,
    ConnectTlsIpv4,
    ConnectTlsHost,
    ConnectTlsHostAsync,
}
impl Function {
    pub const PROCESS_IO: [Self; 4] = [
        Self::ReadSome,
        Self::WriteSome,
        Self::WriteStderr,
        Self::ReadVariable,
    ];
    pub const BINARY_DELIVERY: [Self; 4] = [
        Self::ReadSome,
        Self::WriteSome,
        Self::WriteStderr,
        Self::ArgBytes,
    ];

    pub fn is_binary_delivery(self) -> bool {
        matches!(
            self,
            Self::ReadSome | Self::WriteSome | Self::WriteStderr | Self::ArgBytes
        )
    }
    pub fn process(self) -> Option<super::termination::Function> {
        match self {
            Self::EnableTermination => Some(super::termination::Function::Enable),
            Self::TerminationRequested => Some(super::termination::Function::Requested),
            Self::WaitForTermination => Some(super::termination::Function::Wait),
            Self::WaitForStdin => Some(super::termination::Function::WaitStdin),
            Self::MonotonicMillis => Some(super::termination::Function::MonotonicMillis),
            Self::SleepMillis => Some(super::termination::Function::SleepMillis),
            Self::UnixMillis => Some(super::termination::Function::UnixMillis),
            Self::RandomU32 => Some(super::termination::Function::RandomU32),
            _ => None,
        }
    }
    pub fn is_file(self) -> bool {
        self.item().family() == 3
    }
    pub fn is_reference_delivery(self) -> bool {
        self.is_file() || self == Self::ReadVariable
    }
    pub fn is_arguments(self) -> bool {
        self.item().family() == 4
    }
    pub const ALL: [Self; 48] = [
        Self::New,
        Self::Len,
        Self::Capacity,
        Self::Reserve,
        Self::Push,
        Self::Extend,
        Self::Resize,
        Self::Truncate,
        Self::ReadSome,
        Self::WriteSome,
        Self::Take,
        Self::OpenRead,
        Self::Create,
        Self::FileReadSome,
        Self::FileWriteSome,
        Self::SyncAll,
        Self::Close,
        Self::ArgCount,
        Self::ArgBytes,
        Self::SeekAbsolute,
        Self::OpenAppend,
        Self::WriteStderr,
        Self::OpenRegularRead,
        Self::ReadVariable,
        Self::CreateNew,
        Self::AllocationId,
        Self::TryOpenLocked,
        Self::OpenAsync,
        Self::TryReadSome,
        Self::WaitReadable,
        Self::ListenLoopback,
        Self::TryAccept,
        Self::EnableTls,
        Self::SqliteOpen,
        Self::SqliteExecute,
        Self::SqliteQueryI32,
        Self::SqliteStartExecute,
        Self::SqliteStartQueryI32,
        Self::SqlitePoll,
        Self::SqliteCancel,
        Self::Spawn,
        Self::TryWait,
        Self::Terminate,
        Self::ConnectIpv4,
        Self::PollConnect,
        Self::ConnectTlsIpv4,
        Self::ConnectTlsHost,
        Self::ConnectTlsHostAsync,
    ];
    pub fn item(self) -> Item {
        match self {
            Self::New => Item::New,
            Self::Len => Item::Len,
            Self::Capacity => Item::Capacity,
            Self::Reserve => Item::Reserve,
            Self::Push => Item::Push,
            Self::Extend => Item::Extend,
            Self::Resize => Item::Resize,
            Self::Truncate => Item::Truncate,
            Self::ReadSome => Item::ReadSome,
            Self::WriteSome => Item::WriteSome,
            Self::Take => Item::Take,
            Self::OpenRead => Item::OpenRead,
            Self::OpenRegularRead => Item::OpenRegularRead,
            Self::ReadVariable => Item::ReadVariable,
            Self::Create => Item::Create,
            Self::CreateNew => Item::CreateNew,
            Self::TryOpenLocked => Item::TryOpenLocked,
            Self::OpenAsync => Item::OpenAsync,
            Self::TryReadSome => Item::TryReadSome,
            Self::WaitReadable => Item::WaitReadable,
            Self::ListenLoopback => Item::ListenLoopback,
            Self::TryAccept => Item::TryAccept,
            Self::EnableTls => Item::EnableTls,
            Self::SqliteOpen => Item::SqliteOpen,
            Self::SqliteExecute => Item::SqliteExecute,
            Self::SqliteQueryI32 => Item::SqliteQueryI32,
            Self::SqliteStartExecute => Item::SqliteStartExecute,
            Self::SqliteStartQueryI32 => Item::SqliteStartQueryI32,
            Self::SqlitePoll => Item::SqlitePoll,
            Self::SqliteCancel => Item::SqliteCancel,
            Self::Terminate => Item::Terminate,
            Self::ConnectIpv4 => Item::ConnectIpv4,
            Self::PollConnect => Item::PollConnect,
            Self::ConnectTlsIpv4 => Item::ConnectTlsIpv4,
            Self::ConnectTlsHost => Item::ConnectTlsHost,
            Self::ConnectTlsHostAsync => Item::ConnectTlsHostAsync,
            Self::TryWait => Item::TryWait,
            Self::Spawn => Item::Spawn,
            Self::AllocationId => Item::AllocationId,
            Self::FileReadSome => Item::FileReadSome,
            Self::FileWriteSome => Item::FileWriteSome,
            Self::SyncAll => Item::SyncAll,
            Self::Close => Item::Close,
            Self::ArgCount => Item::ArgCount,
            Self::ArgBytes => Item::ArgBytes,
            Self::SeekAbsolute => Item::SeekAbsolute,
            Self::OpenAppend => Item::OpenAppend,
            Self::WriteStderr => Item::WriteStderr,
            Self::EnableTermination => Item::EnableTermination,
            Self::TerminationRequested => Item::TerminationRequested,
            Self::WaitForTermination => Item::WaitForTermination,
            Self::WaitForStdin => Item::WaitForStdin,
            Self::MonotonicMillis => Item::MonotonicMillis,
            Self::SleepMillis => Item::SleepMillis,
            Self::UnixMillis => Item::UnixMillis,
            Self::RandomU32 => Item::RandomU32,
        }
    }
    pub fn result_enum(self) -> Option<Enumeration> {
        match self {
            Self::Reserve | Self::Push | Self::Extend | Self::Resize => Some(Enumeration::Grow),
            Self::ReadSome
            | Self::FileReadSome
            | Self::TryReadSome
            | Self::SqliteQueryI32
            | Self::SqlitePoll
            | Self::TryWait
            | Self::ReadVariable => Some(Enumeration::Read),
            Self::WriteSome | Self::WriteStderr | Self::FileWriteSome => Some(Enumeration::Write),
            Self::OpenRead
            | Self::OpenRegularRead
            | Self::Create
            | Self::CreateNew
            | Self::TryOpenLocked
            | Self::OpenAsync
            | Self::ListenLoopback
            | Self::TryAccept
            | Self::SqliteOpen
            | Self::Spawn
            | Self::ConnectIpv4
            | Self::ConnectTlsIpv4
            | Self::ConnectTlsHost
            | Self::ConnectTlsHostAsync
            | Self::OpenAppend => Some(Enumeration::Open),
            Self::SyncAll
            | Self::Close
            | Self::SeekAbsolute
            | Self::WaitReadable
            | Self::SqliteExecute
            | Self::SqliteStartExecute
            | Self::SqliteStartQueryI32
            | Self::SqliteCancel
            | Self::Terminate
            | Self::PollConnect
            | Self::EnableTls => Some(Enumeration::File),
            Self::ArgBytes => Some(Enumeration::Arguments),
            _ => None,
        }
    }
    /// Fixed canonical parameters, with no allocation or source-provided type.
    pub fn signature(self, mut enumeration: impl FnMut(Enumeration) -> EnumId) -> Signature {
        use Function::*;
        let unit = ParameterTy::Value(ValueTy::Scalar(Ty::Unit));
        let shared = ParameterTy::Reference {
            referent: BorrowedTy::Exact(AggregateTy::ByteBuf),
            kind: BorrowKind::Shared,
        };
        let exclusive = ParameterTy::Reference {
            referent: BorrowedTy::Exact(AggregateTy::ByteBuf),
            kind: BorrowKind::Exclusive,
        };
        let bytes = |kind| ParameterTy::Reference {
            referent: BorrowedTy::ScalarSlice(Ty::U8),
            kind,
        };
        let file = ParameterTy::Reference {
            referent: BorrowedTy::Exact(AggregateTy::File),
            kind: BorrowKind::Exclusive,
        };
        let scalar = |ty| ParameterTy::Value(ValueTy::Scalar(ty));
        let (parameters, count) = match self {
            New | ArgCount | EnableTermination | TerminationRequested | MonotonicMillis
            | UnixMillis | RandomU32 => ([unit; 3], 0),
            ListenLoopback | WaitForTermination | WaitForStdin | SleepMillis => {
                ([scalar(Ty::I32), unit, unit], 1)
            }
            Take => ([exclusive, unit, unit], 1),
            Len | Capacity | AllocationId => ([shared, unit, unit], 1),
            Reserve | Truncate => ([exclusive, scalar(Ty::I32), unit], 2),
            Push => ([exclusive, scalar(Ty::U8), unit], 2),
            Extend => ([exclusive, bytes(BorrowKind::Shared), unit], 2),
            Resize => ([exclusive, scalar(Ty::I32), scalar(Ty::U8)], 3),
            ReadSome => ([bytes(BorrowKind::Exclusive), unit, unit], 1),
            WriteSome | WriteStderr | OpenRead | OpenRegularRead | Create | CreateNew
            | TryOpenLocked | OpenAsync | OpenAppend | SqliteOpen | Spawn | ConnectIpv4
            | ConnectTlsIpv4 | ConnectTlsHost | ConnectTlsHostAsync => {
                ([bytes(BorrowKind::Shared), unit, unit], 1)
            }
            ReadVariable => (
                [
                    bytes(BorrowKind::Shared),
                    bytes(BorrowKind::Exclusive),
                    unit,
                ],
                2,
            ),
            FileReadSome | TryReadSome => ([file, bytes(BorrowKind::Exclusive), unit], 2),
            FileWriteSome | EnableTls | SqliteExecute | SqliteQueryI32 | SqliteStartExecute
            | SqliteStartQueryI32 => ([file, bytes(BorrowKind::Shared), unit], 2),
            TryAccept | SyncAll | Close | SqlitePoll | SqliteCancel | TryWait | Terminate
            | PollConnect => ([file, unit, unit], 1),
            WaitReadable => ([file, scalar(Ty::I32), unit], 2),
            SeekAbsolute => ([file, scalar(Ty::I64), unit], 2),
            ArgBytes => ([scalar(Ty::I32), bytes(BorrowKind::Exclusive), unit], 2),
        };
        let result = match self {
            New | Take => ValueTy::Owned(AggregateTy::ByteBuf),
            Len | Capacity | ArgCount => ValueTy::Scalar(Ty::I32),
            MonotonicMillis | UnixMillis | AllocationId | RandomU32 => ValueTy::Scalar(Ty::I64),
            Truncate => ValueTy::Scalar(Ty::Unit),
            EnableTermination | TerminationRequested | WaitForTermination | WaitForStdin
            | SleepMillis => ValueTy::Scalar(Ty::Bool),
            _ => ValueTy::Owned(AggregateTy::Enum(enumeration(
                self.result_enum().expect("enum result"),
            ))),
        };
        Signature {
            parameters,
            count,
            result,
        }
    }
}
pub(in crate::frontend) struct Signature {
    parameters: [ParameterTy; 3],
    count: usize,
    pub result: ValueTy,
}
impl Signature {
    pub fn parameters(&self) -> &[ParameterTy] {
        &self.parameters[..self.count]
    }
}

/// Only admit can set bits, and it installs all signature dependencies first.
/// The byte-aligned bitset preserves existing item ordinals. Its storage and
/// each actual iterator are included in compiler_carrier_bytes.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
#[repr(transparent)]
pub(in crate::frontend) struct Inventory([u8; 8]);
#[path = "inventory_encoding.rs"]
mod encoding;
struct VectorItemCursor {
    mask: u16,
    wanted: usize,
    offset: usize,
}
impl VectorItemCursor {
    fn split(&mut self, width: usize) {
        let lower = self.mask & ((1u16 << width) - 1);
        let count = lower.count_ones() as usize;
        if self.wanted >= count {
            self.wanted -= count;
            self.mask >>= width;
            self.offset += width;
        } else {
            self.mask = lower;
        }
    }
}
// The original vector namespace occupies bits 27..36. Extending the fixed
// catalog must not reinterpret those existing packed authorities.
const VECTOR_ITEM_START: usize = 27;
const SEEK_ITEM_BIT: usize = 37;
const OWNED_VECTOR_ITEM_START: usize = 38;
// Process selectors occupy their own byte in BuiltinSet. The four
// reserved bits below hold the legacy selector only while packed.
pub(super) const SELECTOR_BYTE: usize = 5;
const SELECTOR_MASK: u64 = 15 << (8 * SELECTOR_BYTE);
const CONNECT_ITEM_BIT: usize = 44;
const POLL_CONNECT_ITEM_BIT: usize = 45;
const FILE_APPEND_ITEM_BIT: usize = 46;
const STDERR_ITEM_BIT: usize = 47;
const CONNECT_TLS_ITEM_BIT: usize = 48;
const FILE_REGULAR_READ_ITEM_BIT: usize = 49;
const READ_VARIABLE_ITEM_BIT: usize = 50;
const FILE_CREATE_NEW_ITEM_BIT: usize = 51;
const ALLOCATION_ID_ITEM_BIT: usize = 52;
const TLS_HOST_ITEM_BIT: usize = 53;
const FILE_TRY_LOCK_ITEM_BIT: usize = 54;
const FILE_OPEN_ASYNC_ITEM_BIT: usize = 55;
const FILE_TRY_READ_ITEM_BIT: usize = 56;
const FILE_WAIT_ITEM_BIT: usize = 57;
const NET_LISTEN_ITEM_BIT: usize = 58;
const NET_ACCEPT_ITEM_BIT: usize = 59;
const NET_TLS_ITEM_BIT: usize = 60;
const SQLITE_OPEN_ITEM_BIT: usize = 61;
const SQLITE_EXECUTE_ITEM_BIT: usize = 62;
const SQLITE_QUERY_ITEM_BIT: usize = 63;
impl Item {
    const fn inventory_bit(self) -> usize {
        match self {
            Self::SeekAbsolute => SEEK_ITEM_BIT,
            Self::OpenAppend => FILE_APPEND_ITEM_BIT,
            Self::OpenRegularRead => FILE_REGULAR_READ_ITEM_BIT,
            Self::ReadVariable => READ_VARIABLE_ITEM_BIT,
            Self::CreateNew => FILE_CREATE_NEW_ITEM_BIT,
            Self::TryOpenLocked => FILE_TRY_LOCK_ITEM_BIT,
            Self::OpenAsync => FILE_OPEN_ASYNC_ITEM_BIT,
            Self::TryReadSome => FILE_TRY_READ_ITEM_BIT,
            Self::WaitReadable => FILE_WAIT_ITEM_BIT,
            Self::ListenLoopback => NET_LISTEN_ITEM_BIT,
            Self::TryAccept => NET_ACCEPT_ITEM_BIT,
            Self::EnableTls => NET_TLS_ITEM_BIT,
            Self::SqliteOpen => SQLITE_OPEN_ITEM_BIT,
            Self::SqliteExecute => SQLITE_EXECUTE_ITEM_BIT,
            Self::SqliteQueryI32 => SQLITE_QUERY_ITEM_BIT,
            Self::SqliteStartExecute => 64,
            Self::SqliteStartQueryI32 => 65,
            Self::SqlitePoll => 66,
            Self::SqliteCancel => 67,
            Self::Spawn => 68,
            Self::TryWait => 69,
            Self::Terminate => 70,
            Self::ConnectIpv4 => CONNECT_ITEM_BIT,
            Self::PollConnect => POLL_CONNECT_ITEM_BIT,
            Self::ConnectTlsIpv4 => CONNECT_TLS_ITEM_BIT,
            Self::ConnectTlsHost => TLS_HOST_ITEM_BIT,
            Self::ConnectTlsHostAsync => 71,
            Self::AllocationId => ALLOCATION_ID_ITEM_BIT,
            Self::WriteStderr => STDERR_ITEM_BIT,
            Self::EnableTermination
            | Self::TerminationRequested
            | Self::WaitForTermination
            | Self::WaitForStdin
            | Self::MonotonicMillis
            | Self::SleepMillis
            | Self::UnixMillis
            | Self::RandomU32 => panic!("process imports have a separate selector"),
            _ => self as usize,
        }
    }
}
impl Inventory {
    pub(in crate::frontend) fn contains_owned_vector(
        self,
        item: super::owned_vector::Item,
    ) -> bool {
        self.bits() & (1u128 << (OWNED_VECTOR_ITEM_START + item as usize)) != 0
    }
    /// Candidate-only presence facts. These two explicit bits preserve the
    /// original 0..37 domains and the packed catalog size.
    pub(in crate::frontend) fn admit_owned_vector(self, item: super::owned_vector::Item) -> Self {
        let vec = VECTOR_ITEM_START + super::vector::Item::Vec as usize;
        Self::from_bits(
            self.bits() | (1u128 << vec) | (1u128 << (OWNED_VECTOR_ITEM_START + item as usize)),
        )
    }
    pub(in crate::frontend) fn owned_vector_templates(self) -> usize {
        ((self.bits() >> OWNED_VECTOR_ITEM_START) & 3).count_ones() as usize
    }
    pub(in crate::frontend) fn owned_vector_item_rank(
        self,
        item: super::owned_vector::Item,
    ) -> Option<usize> {
        self.contains_owned_vector(item).then(|| {
            let lower = (1u128 << (OWNED_VECTOR_ITEM_START + item as usize)) - 1;
            ((self.bits() & lower) >> OWNED_VECTOR_ITEM_START).count_ones() as usize
        })
    }
    pub(in crate::frontend) fn owned_vector_item_at(
        self,
        rank: usize,
    ) -> Option<super::owned_vector::Item> {
        let first = self.contains_owned_vector(super::owned_vector::Item::PushReserved);
        if first && rank == 0 {
            return Some(super::owned_vector::Item::PushReserved);
        }
        if self.contains_owned_vector(super::owned_vector::Item::PopLast)
            && rank == usize::from(first)
        {
            return Some(super::owned_vector::Item::PopLast);
        }
        None
    }
    // The final byte is left for process imports.
    // Only dependency-complete inventories reach this path.
    pub(super) fn pack(self, legacy: u8) -> [u8; 9] {
        const {
            assert!(
                Item::ALL.len()
                    + super::vector::Item::ALL.len()
                    + super::owned_vector::Item::ALL.len()
                    + SELECTOR_MASK.count_ones() as usize
                    == encoding::LOGICAL_BITS
            );
            assert!(VECTOR_ITEM_START + super::vector::Item::ALL.len() <= SEEK_ITEM_BIT);
            assert!(
                OWNED_VECTOR_ITEM_START + super::owned_vector::Item::ALL.len() <= SELECTOR_BYTE * 8
            );
            assert!(SELECTOR_BYTE * 8 + 4 <= CONNECT_ITEM_BIT);
            assert!(CONNECT_ITEM_BIT < POLL_CONNECT_ITEM_BIT);
            assert!(POLL_CONNECT_ITEM_BIT < FILE_APPEND_ITEM_BIT);
            assert!(
                FILE_APPEND_ITEM_BIT < STDERR_ITEM_BIT && STDERR_ITEM_BIT < CONNECT_TLS_ITEM_BIT
            );
            assert!(CONNECT_TLS_ITEM_BIT < FILE_REGULAR_READ_ITEM_BIT);
            assert!(FILE_REGULAR_READ_ITEM_BIT < READ_VARIABLE_ITEM_BIT);
            assert!(READ_VARIABLE_ITEM_BIT < FILE_CREATE_NEW_ITEM_BIT);
            assert!(FILE_CREATE_NEW_ITEM_BIT < ALLOCATION_ID_ITEM_BIT);
            assert!(ALLOCATION_ID_ITEM_BIT < TLS_HOST_ITEM_BIT);
            assert!(TLS_HOST_ITEM_BIT < FILE_TRY_LOCK_ITEM_BIT);
            assert!(FILE_TRY_LOCK_ITEM_BIT < FILE_OPEN_ASYNC_ITEM_BIT);
            assert!(FILE_OPEN_ASYNC_ITEM_BIT < FILE_TRY_READ_ITEM_BIT);
            assert!(FILE_TRY_READ_ITEM_BIT < FILE_WAIT_ITEM_BIT);
            assert!(FILE_WAIT_ITEM_BIT < NET_LISTEN_ITEM_BIT);
            assert!(NET_LISTEN_ITEM_BIT < NET_ACCEPT_ITEM_BIT);
            assert!(NET_ACCEPT_ITEM_BIT < NET_TLS_ITEM_BIT);
            assert!(NET_TLS_ITEM_BIT < SQLITE_OPEN_ITEM_BIT);
            assert!(SQLITE_OPEN_ITEM_BIT < SQLITE_EXECUTE_ITEM_BIT);
            assert!(SQLITE_EXECUTE_ITEM_BIT < SQLITE_QUERY_ITEM_BIT);
            assert!(SQLITE_QUERY_ITEM_BIT < u64::BITS as usize);
        }
        debug_assert!(legacy < 9);
        debug_assert_eq!(u64::from_le_bytes(self.0) & SELECTOR_MASK, 0);
        let mut packed = [0; 9];
        packed[..8].copy_from_slice(&self.0);
        packed[SELECTOR_BYTE] |= legacy;
        packed
    }
    pub(super) fn unpack(packed: [u8; 9]) -> (Self, u8) {
        let mut inventory = Self::default();
        inventory.0.copy_from_slice(&packed[..8]);
        inventory.0[SELECTOR_BYTE] &= !15;
        (inventory, packed[SELECTOR_BYTE] & 15)
    }
    pub fn contains(self, item: Item) -> bool {
        if matches!(
            item,
            Item::EnableTermination
                | Item::TerminationRequested
                | Item::WaitForTermination
                | Item::WaitForStdin
                | Item::MonotonicMillis
                | Item::SleepMillis
                | Item::UnixMillis
                | Item::RandomU32
        ) {
            return false;
        }
        self.bits() & (1u128 << item.inventory_bit()) != 0
    }
    pub fn contains_vector(self, item: super::vector::Item) -> bool {
        if let Some(item) = item.owned_item() {
            return self.contains_owned_vector(item);
        }
        let bit = VECTOR_ITEM_START + item as usize;
        self.bits() & (1u128 << bit) != 0
    }
    pub fn admit_vector(self, item: super::vector::Item) -> Self {
        if let Some(item) = item.owned_item() {
            return self.admit_owned_vector(item);
        }
        let mut inventory = self;
        if item
            .operation()
            .is_some_and(|operation| operation.requires_grow_status())
        {
            inventory = inventory.admit(Item::GrowStatus);
        }
        let bit = VECTOR_ITEM_START + item as usize;
        let vector = VECTOR_ITEM_START + super::vector::Item::Vec as usize;
        Self::from_bits(inventory.bits() | (1u128 << bit) | (1u128 << vector))
    }
    /// Import templates do not create executable functions. Concrete vector
    /// keys are retained and charged by the authenticated generic plan.
    pub fn vector_templates(self) -> usize {
        let start = VECTOR_ITEM_START + super::vector::Item::New as usize;
        ((self.bits() >> start) & 0x1ff).count_ones() as usize
    }
    pub fn vector_template_rank(self, operation: super::vector::Operation) -> Option<usize> {
        let start = VECTOR_ITEM_START + super::vector::Item::New as usize;
        let bit = VECTOR_ITEM_START + operation.item() as usize;
        self.contains_vector(operation.item()).then(|| {
            let preceding = ((1u128 << bit) - 1) & !((1u128 << start) - 1);
            (self.bits() & preceding).count_ones() as usize
        })
    }
    pub fn vector_item_rank(self, item: super::vector::Item) -> Option<usize> {
        if let Some(item) = item.owned_item() {
            return self.owned_vector_item_rank(item).map(|rank| {
                ((self.bits() >> VECTOR_ITEM_START) & 0x3ff).count_ones() as usize + rank
            });
        }
        let start = VECTOR_ITEM_START;
        let bit = start + item as usize;
        self.contains_vector(item).then(|| {
            let preceding = ((1u128 << bit) - 1) & !((1u128 << start) - 1);
            (self.bits() & preceding).count_ones() as usize
        })
    }
    /// Select an imported item with four fixed-width bit partitions. This
    /// inspects one catalog row, without scanning the other imported rows.
    pub fn vector_item_at(self, rank: usize) -> Option<super::vector::Item> {
        let old_count = ((self.bits() >> VECTOR_ITEM_START) & 0x3ff).count_ones() as usize;
        if rank >= old_count {
            return self
                .owned_vector_item_at(rank - old_count)
                .map(super::vector::Item::from_owned);
        }
        let mask = ((self.bits() >> VECTOR_ITEM_START) & 0x3ff) as u16;
        if rank >= mask.count_ones() as usize {
            return None;
        }
        let mut cursor = VectorItemCursor {
            mask,
            wanted: rank,
            offset: 0,
        };
        cursor.split(8);
        cursor.split(4);
        cursor.split(2);
        cursor.split(1);
        super::vector::Item::ALL.get(cursor.offset).copied()
    }
    pub fn admit(self, item: Item) -> Self {
        if matches!(
            item,
            Item::EnableTermination
                | Item::TerminationRequested
                | Item::WaitForTermination
                | Item::WaitForStdin
                | Item::MonotonicMillis
                | Item::SleepMillis
                | Item::UnixMillis
                | Item::RandomU32
        ) {
            return self;
        }
        let mut bits = self.bits() | (1u128 << item.inventory_bit());
        if item.family() == 0 {
            bits |= 1 << Item::ByteBuf as u8;
        }
        if let Some(enumeration) = item.function().and_then(Function::result_enum) {
            bits |= 1 << enumeration.item() as u8;
        }
        if item.family() == 3 {
            bits |= 1 << Item::File as u8;
        }
        Self::from_bits(bits)
    }
    pub fn union(self, other: Self) -> Self {
        Self::from_bits(self.bits() | other.bits())
    }
    pub fn is_empty(self) -> bool {
        self.0 == [0; 8]
    }
    pub fn enums(self) -> usize {
        Enumeration::ALL
            .into_iter()
            .filter(|item| self.contains(item.item()))
            .count()
    }
    pub fn functions(self) -> usize {
        Function::ALL
            .into_iter()
            .filter(|item| self.contains(item.item()))
            .count()
    }
    pub fn enum_rank(self, item: Enumeration) -> Option<usize> {
        self.contains(item.item()).then(|| {
            Enumeration::ALL
                .into_iter()
                .take_while(|current| *current != item)
                .filter(|current| self.contains(current.item()))
                .count()
        })
    }
    pub fn function_rank(self, item: Function) -> Option<usize> {
        self.contains(item.item()).then(|| {
            Function::ALL
                .into_iter()
                .take_while(|current| *current != item)
                .filter(|current| self.contains(current.item()))
                .count()
        })
    }
}

/// Supplemental catalog control storage, charged only when this experimental
/// suffix exists. Index admission growth is charged separately in its plan.
/// This conservative envelope includes independent lookup/return/iteration roles
/// across collection, typing, descriptor validation, and association.
#[allow(dead_code)]
struct CompilerCarriers {
    vector_cursor: VectorItemCursor,
    vector_cursor_receiver: &'static mut VectorItemCursor,
    vector_split_width: usize,
    vector_lower_bits: u16,
    vector_count: usize,
    vector_mask: u128,
    selected_item_bit: usize,
    vector_preceding_mask: u128,
    vector_rank_return: Option<usize>,
    vector_selected: Option<super::vector::Item>,
    vector_caller_selected: Option<super::vector::Item>,
    template_operations: std::array::IntoIter<super::vector::Operation, 9>,
    template_next_operation: Option<super::vector::Operation>,
    template_selected: Option<super::vector::Operation>,
    template_selector_return:
        Result<Option<super::vector::Operation>, Box<crate::frontend::diagnostic::Diagnostic>>,
    template_caller_return:
        Result<Option<super::vector::Operation>, Box<crate::frontend::diagnostic::Diagnostic>>,
    template_caller_selected: Option<super::vector::Operation>,
    signatures: [Signature; 4],
    signature_results: [Result<Signature, Box<crate::frontend::diagnostic::Diagnostic>>; 4],
    item_iterations: [std::array::IntoIter<Item, { Item::ALL.len() }>; 4],
    enumeration_iterations: [std::array::IntoIter<Enumeration, 6>; 4],
    function_iterations: [std::array::IntoIter<Function, { Function::ALL.len() }>; 4],
    path_iterations: [std::iter::Zip<
        std::array::IntoIter<&'static str, 3>,
        std::slice::Iter<'static, crate::frontend::source::Span>,
    >; 2],
    ranks: [Option<usize>; 8],
    anchors: [crate::frontend::source::Span; 9],
    parameters: [ParameterTy; 6],
    file_parameter: ParameterTy,
    bit_conversions: [BitConversionCarriers; 3],
    inventory: [Inventory; 8],
    packed_conversions: [PackedInventoryCarriers; 2],
}
#[allow(dead_code)]
struct PackedInventoryCarriers {
    inventory: Inventory,
    encoded: [u8; 8],
    returned: (Inventory, u8),
    words: [u64; 3],
    legacy: u8,
}
/// Independent complete conversion roles for bits(), admit(), and union().
/// Iterator growth does not account for the independent mask conversions.
#[allow(dead_code)]
struct BitConversionCarriers {
    operands: [u128; 2],
    mask: u128,
    combined: u128,
    returned_bits: u128,
    decoded: [u8; 8],
    encoded: [u8; 8],
    returned_inventory: Inventory,
    encoded_mask: u64,
    groups: [u64; 6],
    selectors: [usize; 2],
}
pub(in crate::frontend) const fn compiler_carrier_bytes() -> usize {
    std::mem::size_of::<CompilerCarriers>()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn seek_preserves_old_ordinals_and_vector_inventory_bits() {
        use super::super::vector::Item as VectorItem;
        assert_eq!(Item::ArgBytes as usize, 26);
        assert_eq!(Function::ArgBytes as usize, 18);
        assert_eq!(Item::SeekAbsolute as usize, 27);
        assert_eq!(Function::SeekAbsolute as usize, 19);
        let seek = Inventory::default().admit(Item::SeekAbsolute);
        assert_eq!(seek.bits(), (1 << 37) | (1 << 15) | (1 << 17));
        for item in VectorItem::ALL {
            let old = Inventory::default().admit_vector(item);
            assert_eq!(
                old.bits() & (0x3ff << 27),
                (1 << 27) | (1 << (27 + item as usize))
            );
            assert!(!old.contains(Item::SeekAbsolute));
            assert!(!seek.contains_vector(item));
            let both = old.union(seek);
            assert!(both.contains_vector(item));
            assert!(both.contains(Item::SeekAbsolute));
            for legacy in 0..9 {
                assert_eq!(Inventory::unpack(both.pack(legacy)), (both, legacy));
            }
        }
        let signature = Function::SeekAbsolute.signature(|enumeration| {
            assert_eq!(enumeration, Enumeration::File);
            EnumId(7)
        });
        assert_eq!(
            signature.parameters[0],
            ParameterTy::Reference {
                kind: BorrowKind::Exclusive,
                referent: BorrowedTy::Exact(AggregateTy::File),
            }
        );
        assert_eq!(
            signature.parameters[1],
            ParameterTy::Value(ValueTy::Scalar(Ty::I64))
        );
        assert_eq!(
            signature.result,
            ValueTy::Owned(AggregateTy::Enum(EnumId(7)))
        );
    }
    #[test]
    fn vector_catalog_selection_and_ranks_cover_all_operation_subsets() {
        for mask in 0usize..512 {
            let mut inventory = Inventory::default();
            for (bit, operation) in super::super::vector::Operation::ALL.into_iter().enumerate() {
                if mask & (1 << bit) != 0 {
                    inventory = inventory.admit_vector(operation.item());
                }
            }
            let expected: Vec<_> = super::super::vector::Item::ALL
                .into_iter()
                .filter(|item| inventory.contains_vector(*item))
                .collect();
            assert_eq!(inventory.vector_templates(), mask.count_ones() as usize);
            for (rank, item) in expected.iter().copied().enumerate() {
                assert_eq!(inventory.vector_item_rank(item), Some(rank));
                assert_eq!(inventory.vector_item_at(rank), Some(item));
            }
            assert_eq!(inventory.vector_item_at(expected.len()), None);
            assert_eq!(inventory.vector_item_at(usize::MAX), None);
            let operations: Vec<_> = super::super::vector::Operation::ALL
                .into_iter()
                .filter(|operation| inventory.contains_vector(operation.item()))
                .collect();
            for operation in super::super::vector::Operation::ALL {
                assert_eq!(
                    inventory.vector_template_rank(operation),
                    operations
                        .iter()
                        .position(|candidate| *candidate == operation)
                );
            }
        }
    }
    #[test]
    fn vector_templates_do_not_create_concrete_functions_or_change_status_identity() {
        use super::super::vector::{Item as VectorItem, Operation};
        let empty = Inventory::default();
        let new = empty.admit_vector(VectorItem::New);
        assert!(new.contains_vector(VectorItem::Vec));
        assert!(new.contains_vector(VectorItem::New));
        assert!(!new.contains(Item::ByteBuf));
        assert_eq!(
            (new.enums(), new.functions(), new.vector_templates()),
            (0, 0, 1)
        );
        let push = empty.admit_vector(VectorItem::TryPush);
        assert!(push.contains(Item::GrowStatus));
        assert_eq!(push.enum_rank(Enumeration::Grow), Some(0));
        assert_eq!(
            (push.enums(), push.functions(), push.vector_templates()),
            (1, 0, 1)
        );
        let both = new.union(push);
        assert_eq!(both.vector_template_rank(Operation::New), Some(0));
        assert_eq!(both.vector_template_rank(Operation::TryPush), Some(1));
        assert_eq!(both.vector_template_rank(Operation::TryResize), None);
        for legacy in 0..9 {
            assert_eq!(Inventory::unpack(both.pack(legacy)), (both, legacy));
        }
        let old = empty.admit(Item::New).admit(Item::WriteSome);
        let union = old.union(both);
        assert_eq!(union.functions(), 2);
        assert!(union.contains(Item::New));
        assert!(union.contains(Item::WriteSome));
        assert!(union.contains_vector(VectorItem::New));
        assert!(union.contains_vector(VectorItem::TryPush));
        assert!(!union.contains_vector(VectorItem::Truncate));
        for legacy in 0..9 {
            assert_eq!(Inventory::unpack(union.pack(legacy)), (union, legacy));
        }
    }
    #[test]
    fn asynchronous_host_lookup_has_a_distinct_import_and_preserves_the_other_slots() {
        let selected = Inventory::default().admit(Item::ConnectTlsHostAsync);
        for item in Item::ALL {
            assert_eq!(
                selected.contains(item),
                matches!(
                    item,
                    Item::File | Item::OpenResult | Item::ConnectTlsHostAsync
                ),
                "{item:?}"
            );
        }
        assert_eq!(selected.functions(), 1);
        assert_eq!(
            selected.function_rank(Function::ConnectTlsHostAsync),
            Some(0)
        );
        assert_eq!(selected.function_rank(Function::ConnectTlsHost), None);
        let combined = selected.admit(Item::ConnectTlsHost).admit(Item::Terminate);
        assert_eq!(
            combined.function_rank(Function::ConnectTlsHostAsync),
            Some(2)
        );
        assert_eq!(Inventory::unpack(combined.pack(8)), (combined, 8));
    }

    #[test]
    fn experimental_catalog_dependencies_and_signatures() {
        for item in Item::ALL {
            let inventory = Inventory::default().admit(item);
            assert!(inventory.contains(item));
            assert_eq!(inventory.contains(Item::ByteBuf), item.family() == 0);
            assert_eq!(inventory.contains(Item::File), item.family() == 3);
            assert_eq!(inventory.admit(item), inventory);
            if let Some(function) = item.function() {
                let signature = function.signature(|_| EnumId(7));
                assert_eq!(inventory.functions(), 1);
                assert_eq!(inventory.function_rank(function), Some(0));
                if let Some(enumeration) = function.result_enum() {
                    assert!(inventory.contains(enumeration.item()));
                    assert_eq!(
                        signature.result,
                        ValueTy::Owned(AggregateTy::Enum(EnumId(7)))
                    );
                }
            }
        }
        let all = Item::ALL
            .into_iter()
            .fold(Inventory::default(), Inventory::admit);
        assert_eq!((all.enums(), all.functions()), (6, 48));
        for (index, item) in Function::ALL.into_iter().enumerate() {
            assert_eq!(all.function_rank(item), Some(index));
        }
        assert_eq!(std::mem::size_of::<Inventory>(), 8);
        assert_eq!(std::mem::align_of::<Inventory>(), 1);
    }
}
