use super::*;

pub const LOG_BUFFER_CAP: usize = 2000;

pub const FINISHED_CAP: usize = 50;

pub const BROADCAST_CAP: usize = 256;

pub const TAIL_POLL: Duration = Duration::from_millis(150);

pub struct ProcessManager {
    pub(crate) inner: Mutex<Inner>,
    pub(crate) log_limit_mb: AtomicU32,
    pub(crate) pids: RunPidIndex,
}

pub struct Inner {
    pub(crate) runs: HashMap<String, RunRecord>,
    pub(crate) overrides: Vec<PortOverride>,
    /// Set when the persisted run registry was present but unreadable or
    /// corrupt at restore time; surfaced by the server as a warning.
    pub(crate) restore_error: Option<CoreError>,
}

pub struct RunRecord {
    pub(crate) info: Run,
    pub(crate) buffer: VecDeque<LogLine>,
    pub(crate) tx: broadcast::Sender<RunEvent>,
    pub(crate) next_seq: u64,
    pub(crate) stop_requested: bool,
    pub(crate) tail_offset: u64,
}

pub struct Subscription {
    pub run: Run,
    pub lines: Vec<LogLine>,
    pub rx: broadcast::Receiver<RunEvent>,
}

#[derive(Debug)]
pub enum StartError {
    AlreadyRunning,
    Message(String),
}
