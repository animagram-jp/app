#[cfg(unix)]
use alloc::format;
#[cfg(all(test, unix))]
use alloc::string::String;
use alloc::{sync::Arc, vec, vec::Vec};
#[cfg(all(test, unix))]
use core::{
    cell::RefCell,
    future::{Future, ready},
};
use core::{
    fmt::{self, Display, Formatter},
    net::SocketAddr,
    num::{NonZeroU64, NonZeroUsize},
    primitive::{bool, u64},
    result::Result::{self, Err, Ok},
    time::Duration,
};
#[cfg(all(test, unix))]
use std::{env, process, thread_local};
use std::{
    eprintln,
    io::{self, ErrorKind, Read, Write},
    net::{TcpListener, TcpStream},
    sync::Mutex,
    thread::{self, JoinHandle},
    time::{SystemTime, UNIX_EPOCH},
};
#[cfg(unix)]
use std::{
    fs::{self, File as OsFile, OpenOptions},
    os::unix::fs::FileExt,
    path::{Path, PathBuf},
};

#[cfg(all(test, unix))]
use crate::file_store::Mount;
use crate::{
    Error, Output,
    bit::Zero,
    event::{
        STATUS_BAD_REQUEST, STATUS_CONFLICT, STATUS_CONTENT_TOO_LARGE, STATUS_FORBIDDEN,
        STATUS_HEADER_TOO_LARGE, STATUS_INTERNAL_SERVER_ERROR, STATUS_LENGTH_REQUIRED,
        STATUS_UNAUTHORIZED, STATUS_VERSION_NOT_SUPPORTED,
    },
    server::{
        Open,
        account::AccountError,
        event::{BODY_SIZE_MAX, Event},
        http::{self, HttpError, Response},
        meet::MeetError,
        queue::Queue,
        session::{self, Cookie, CookieName, CookiePath},
        sync::SyncError,
    },
};
#[cfg(unix)]
use crate::{
    Version,
    file_store::{File, FileStore, FileStoreError, Identifier, Index},
};

#[derive(Debug)]
pub enum HostError {
    Bind(io::Error),
    Accept(io::Error),
    Spawn(io::Error),
    Panicked,
}

impl Display for HostError {
    fn fmt(&self, f: &mut Formatter<'_>) -> fmt::Result {
        write!(f, "{:?}", self)
    }
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|elapsed| elapsed.as_secs()).unwrap_or(0)
}

pub enum Command {
    Error { error: Error },
    Response { status: u16, cookie: Option<Cookie>, body: Vec<u8> },
}

#[derive(Clone)]
pub struct Config {
    pub address:                   SocketAddr,
    pub connection_thread_count:   NonZeroUsize,
    pub http_header_count_max:     NonZeroUsize,
    pub http_header_size_max:      NonZeroUsize,
    pub maintain_interval_seconds: NonZeroU64,
    pub read_size:                 NonZeroUsize,
    pub read_timeout_seconds:      NonZeroU64,
    pub session_cookie_name:       CookieName,
    pub session_cookie_path:       CookiePath,
    pub session_lifetime_seconds:  NonZeroU64,
    pub write_timeout_seconds:     NonZeroU64,
}

#[cfg(test)]
impl Config {
    pub(crate) fn new(address: SocketAddr) -> Self {
        Self {
            address,
            connection_thread_count: NonZeroUsize::new(1).unwrap(),
            http_header_count_max: NonZeroUsize::new(32).unwrap(),
            http_header_size_max: NonZeroUsize::new(8 * 1024).unwrap(),
            maintain_interval_seconds: NonZeroU64::new(60).unwrap(),
            read_size: NonZeroUsize::new(16 * 1024).unwrap(),
            read_timeout_seconds: NonZeroU64::new(10).unwrap(),
            session_cookie_name: CookieName::parse("session").unwrap(),
            session_cookie_path: CookiePath::parse("/api").unwrap(),
            session_lifetime_seconds: NonZeroU64::new(30 * 24 * 3600).unwrap(),
            write_timeout_seconds: NonZeroU64::new(10).unwrap(),
        }
    }
}

fn status(error: &Error) -> u16 {
    match error {
        Error::Http(HttpError::HeaderTooLarge) => STATUS_HEADER_TOO_LARGE,
        Error::Http(HttpError::BodyTooLarge) => STATUS_CONTENT_TOO_LARGE,
        Error::Http(HttpError::TransferEncoding) => STATUS_LENGTH_REQUIRED,
        Error::Http(HttpError::Version) => STATUS_VERSION_NOT_SUPPORTED,
        Error::Account(AccountError::Unauthorized) => STATUS_UNAUTHORIZED,
        Error::Account(AccountError::NotAllowed) => STATUS_FORBIDDEN,
        Error::Account(AccountError::AlreadyRegistered | AccountError::Full) => STATUS_CONFLICT,
        Error::Account(AccountError::Record(_) | AccountError::Store(_)) => {
            STATUS_INTERNAL_SERVER_ERROR
        }
        Error::Session(_) => STATUS_INTERNAL_SERVER_ERROR,
        Error::Meet(MeetError::Full(_)) => STATUS_CONFLICT,
        Error::Sync(SyncError::Record(_) | SyncError::Store(_)) => STATUS_INTERNAL_SERVER_ERROR,
        Error::FileStore(_) => STATUS_INTERNAL_SERVER_ERROR,
        _ => STATUS_BAD_REQUEST,
    }
}

impl Command {
    pub fn reject(error: Error) -> Self {
        Command::Response { status: status(&error), cookie: None, body: error.to_bytes() }
    }

    pub fn response(self, config: &Config) -> Result<Response, Error> {
        match self {
            Command::Error { error } => Err(error),
            Command::Response { status, cookie, body } => {
                let response = Response::new(status).body(body);
                Ok(match cookie {
                    None => response,
                    Some(Cookie::ZERO) => response.header(
                        "Set-Cookie",
                        &session::clear_cookie(
                            &config.session_cookie_name,
                            &config.session_cookie_path,
                        ),
                    ),
                    Some(cookie) => response.header(
                        "Set-Cookie",
                        &session::set_cookie(
                            &cookie,
                            config.session_lifetime_seconds,
                            &config.session_cookie_name,
                            &config.session_cookie_path,
                        ),
                    ),
                })
            }
        }
    }
}

pub fn serve(config: Config, queue: Arc<Mutex<Queue<FsStore>>>) -> Result<(), HostError> {
    let listener = Arc::new(TcpListener::bind(config.address).map_err(HostError::Bind)?);
    let mut handles = Vec::with_capacity(config.connection_thread_count.get());
    for _ in 0..config.connection_thread_count.get() {
        let listener = Arc::clone(&listener);
        let queue = Arc::clone(&queue);
        let config = config.clone();
        let handle = thread::Builder::new()
            .spawn(move || {
                loop {
                    match listener.accept() {
                        Ok((stream, _)) => {
                            let _ = serve_connection(stream, &queue, &config);
                        }
                        Err(error) if error.kind() == ErrorKind::ConnectionAborted => {}
                        Err(error) => return Err(HostError::Accept(error)),
                    }
                }
            })
            .map_err(HostError::Spawn)?;
        handles.push(handle);
    }
    loop {
        thread::sleep(Duration::from_secs(config.maintain_interval_seconds.get()));
        let Ok(mut queue) = queue.lock() else {
            return Err(HostError::Panicked);
        };
        queue.run(now(), Event::Maintain);
        for command in queue.take_commands() {
            if let Command::Error { error } = command {
                report_error("maintain", &error);
            }
        }
        drop(queue);
        if let Some(index) = handles.iter().position(JoinHandle::is_finished) {
            return match handles.swap_remove(index).join() {
                Ok(result) => result,
                Err(_) => Err(HostError::Panicked),
            };
        }
    }
}

fn serve_connection<S: Open>(
    mut stream: TcpStream,
    queue: &Mutex<Queue<S>>,
    config: &Config,
) -> io::Result<()> {
    stream.set_read_timeout(Some(Duration::from_secs(config.read_timeout_seconds.get())))?;
    stream.set_write_timeout(Some(Duration::from_secs(config.write_timeout_seconds.get())))?;
    stream.set_nodelay(true)?;
    let mut buffer: Vec<u8> = Vec::new();
    loop {
        let (commands, keep_alive, consumed) = match http::frame(
            &buffer,
            BODY_SIZE_MAX,
            config.http_header_count_max,
            config.http_header_size_max,
        ) {
            Ok(Some(frame)) => {
                let Some(commands) = process_event(queue, &buffer[..frame.length]) else {
                    return emit(
                        &mut stream,
                        &Response::new(STATUS_INTERNAL_SERVER_ERROR).to_bytes(),
                    );
                };
                (commands, frame.keep_alive, frame.length)
            }
            Ok(None) => {
                let length = buffer.len();
                buffer.resize(length + config.read_size.get(), 0);
                let count = stream.read(&mut buffer[length..])?;
                buffer.truncate(length + count);
                if count == 0 {
                    return Ok(());
                }
                continue;
            }
            Err(error) => (vec![Command::reject(Error::Http(error))], false, buffer.len()),
        };
        flush(&mut stream, commands, keep_alive, config)?;
        if !keep_alive {
            return Ok(());
        }
        buffer.drain(..consumed);
    }
}

fn process_event<S: Open>(queue: &Mutex<Queue<S>>, frame: &[u8]) -> Option<Vec<Command>> {
    let mut queue = queue.lock().ok()?;
    queue.process(now(), frame);
    Some(queue.take_commands())
}

fn flush(
    stream: &mut TcpStream,
    commands: Vec<Command>,
    keep_alive: bool,
    config: &Config,
) -> io::Result<()> {
    for command in commands {
        match command.response(config) {
            Err(error) => report_error("request", &error),
            Ok(response) => {
                let connection = if keep_alive { "keep-alive" } else { "close" };
                emit(stream, &response.header("Connection", connection).to_bytes())?;
            }
        }
    }
    Ok(())
}

fn emit(stream: &mut TcpStream, frame: &[u8]) -> io::Result<()> {
    stream.write_all(frame)?;
    stream.flush()
}

fn report_error(origin: &str, error: &Error) {
    eprintln!("{origin}: {error}");
}

#[cfg(unix)]
fn classify_io(context: &str, error: io::Error) -> FileStoreError {
    let message = format!("{}: {}", context, error);
    match error.kind() {
        ErrorKind::NotFound => FileStoreError::NotFound(message),
        ErrorKind::StorageFull | ErrorKind::QuotaExceeded => FileStoreError::QuotaExceeded(message),
        ErrorKind::PermissionDenied | ErrorKind::ResourceBusy => {
            FileStoreError::NoModificationAllowed(message)
        }
        ErrorKind::Unsupported => FileStoreError::Unsupported(message),
        ErrorKind::InvalidInput => FileStoreError::InvalidName(message),
        _ => FileStoreError::Unknown(message),
    }
}

#[cfg(unix)]
fn locate(root: &Path, identifier: Identifier, extension: &str) -> Result<PathBuf, FileStoreError> {
    let name = identifier.name;
    let valid = !name.is_empty()
        && !name.starts_with('/')
        && name.split('/').all(|segment| {
            !segment.is_empty()
                && segment != "."
                && segment != ".."
                && segment
                    .bytes()
                    .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
        });
    if !valid {
        return Err(FileStoreError::InvalidName(format!("store name: {name}")));
    }
    Ok(root.join(identifier.file(extension)))
}

#[cfg(unix)]
pub struct FsHandles {
    snapshot: OsFile,
    log:      OsFile,
}

#[cfg(unix)]
pub struct FsStore {
    snapshot: OsFile,
    log:      OsFile,
    index:    Index,
}

#[cfg(unix)]
impl FsStore {
    pub fn open(
        root: &Path,
        identifier: Identifier,
        create: bool,
    ) -> Result<FsHandles, FileStoreError> {
        let snapshot = Self::open_file(&locate(root, identifier, "snap")?, create)?;
        let log = Self::open_file(&locate(root, identifier, "log")?, create)?;
        Ok(FsHandles { snapshot, log })
    }

    pub fn versions(root: &Path, identifier: Identifier) -> Result<Vec<Version>, FileStoreError> {
        let path = locate(root, identifier, "snap")?;
        let directory = path.parent().unwrap_or(root);
        let name = identifier.name.rsplit_once('/').map_or(identifier.name, |(_, name)| name);
        let entries = match fs::read_dir(directory) {
            Ok(entries) => entries,
            Err(error) if error.kind() == ErrorKind::NotFound => return Ok(Vec::new()),
            Err(error) => {
                return Err(classify_io(&format!("read_dir {}", directory.display()), error));
            }
        };
        let mut versions: Vec<Version> = entries
            .filter_map(|entry| Identifier::version_in(name, entry.ok()?.file_name().to_str()?))
            .collect();
        versions.sort();
        versions.dedup();
        Ok(versions)
    }

    fn select(&self, file: File) -> &OsFile {
        match file {
            File::Snapshot => &self.snapshot,
            File::Log => &self.log,
        }
    }

    fn open_file(path: &Path, create: bool) -> Result<OsFile, FileStoreError> {
        if create && let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| classify_io("create_dir_all", e))?;
        }
        OpenOptions::new()
            .read(true)
            .write(true)
            .create(create)
            .open(path)
            .map_err(|e| classify_io(&format!("open {}", path.display()), e))
    }
}

#[cfg(unix)]
impl FileStore for FsStore {
    type Handle = FsHandles;

    fn from_handle(handle: FsHandles) -> Self {
        Self { snapshot: handle.snapshot, log: handle.log, index: Index::new() }
    }

    fn index(&self) -> &Index {
        &self.index
    }

    fn index_mut(&mut self) -> &mut Index {
        &mut self.index
    }

    fn size(&self, file: File) -> Result<u32, FileStoreError> {
        let length = self.select(file).metadata().map_err(|e| classify_io("metadata", e))?.len();
        u32::try_from(length)
            .map_err(|_| FileStoreError::Unknown(format!("size {length} exceeds u32")))
    }

    fn read_at(&self, file: File, buffer: &mut [u8], at: u32) -> Result<usize, FileStoreError> {
        self.select(file).read_at(buffer, at as u64).map_err(|e| classify_io("read_at", e))
    }

    fn write_at(&self, file: File, data: &[u8], at: u32) -> Result<usize, FileStoreError> {
        self.select(file).write_at(data, at as u64).map_err(|e| classify_io("write_at", e))
    }

    fn flush(&self, file: File) -> Result<(), FileStoreError> {
        self.select(file).sync_data().map_err(|e| classify_io("sync_data", e))
    }

    fn truncate(&self, file: File, size: u32) -> Result<(), FileStoreError> {
        self.select(file).set_len(size as u64).map_err(|e| classify_io("set_len", e))
    }

    fn close(&self) {}
}

#[cfg(all(test, unix))]
thread_local! {
    static ROOT: RefCell<Option<PathBuf>> = const { RefCell::new(None) };
}

#[cfg(all(test, unix))]
impl Mount for FsStore {
    fn open(
        identifier: Identifier,
        create: bool,
    ) -> impl Future<Output = Result<FsHandles, FileStoreError>> {
        ready(ROOT.with(|root| Self::open(root.borrow().as_ref().unwrap(), identifier, create)))
    }

    fn names() -> impl Future<Output = Result<Vec<String>, FileStoreError>> {
        ready(ROOT.with(|root| {
            let entries = fs::read_dir(root.borrow().as_ref().unwrap())
                .map_err(|error| classify_io("read_dir", error))?;
            let mut names: Vec<String> =
                entries.filter_map(|entry| entry.ok()?.file_name().into_string().ok()).collect();
            names.sort();
            Ok(names)
        }))
    }
}

#[cfg(test)]
mod tests {
    use alloc::{collections::BTreeSet, string::String};
    use std::net::Shutdown;

    use super::*;
    use crate::{
        file_store::{FileStoreError, MemoryStore},
        server::handler::{self, Handler},
    };

    fn exchange(request: &[u8]) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        let request = request.to_vec();
        let client = thread::spawn(move || {
            let mut stream = TcpStream::connect(address).unwrap();
            stream.write_all(&request).unwrap();
            stream.shutdown(Shutdown::Write).unwrap();
            let mut received = Vec::new();
            stream.read_to_end(&mut received).unwrap();
            received
        });
        let handler = Handler::<MemoryStore>::open(
            (),
            0,
            b"pepper".to_vec(),
            BTreeSet::new(),
            handler::Config::new(),
        )
        .unwrap();
        let queue = Mutex::new(Queue::new(handler));
        let (stream, _) = listener.accept().unwrap();
        serve_connection(stream, &queue, &Config::new(address)).unwrap();
        String::from_utf8_lossy(&client.join().unwrap()).into_owned()
    }

    fn statuses(received: &str) -> Vec<&str> {
        received.match_indices("HTTP/1.1 ").map(|(at, _)| &received[at + 9..at + 12]).collect()
    }

    #[test]
    fn a_store_failure_is_rejected_as_an_internal_server_error() {
        let error = Error::FileStore(FileStoreError::Unknown(String::new()));
        assert!(matches!(
            Command::reject(error),
            Command::Response { status: STATUS_INTERNAL_SERVER_ERROR, .. }
        ));
    }

    #[test]
    fn pipelined_requests_are_answered_in_order_until_the_connection_closes() {
        let received = exchange(
            b"GET /v1/health HTTP/1.1\r\n\r\nGET /v1/nothing HTTP/1.1\r\n\r\nGET /v1/health HTTP/1.0\r\n\r\nGET /v1/health HTTP/1.1\r\n\r\n",
        );
        assert_eq!(statuses(&received), ["200", "400", "200"]);
        assert_eq!(received.matches("Connection: keep-alive").count(), 2);
        assert_eq!(received.matches("Connection: close").count(), 1);
    }

    #[test]
    fn a_request_that_cannot_be_delimited_is_rejected_and_closed() {
        let received = exchange(b"GET / HTTP/2\r\n\r\nGET /v1/health HTTP/1.1\r\n\r\n");
        assert_eq!(statuses(&received), ["505"]);
        assert!(received.contains("Connection: close"));
    }
}

#[cfg(all(test, unix))]
mod fs_tests {
    use super::*;
    use crate::{
        VERSION, block_on,
        event::store,
        file_store::{
            LogRecord,
            cases::{self, *},
        },
    };

    struct Root(PathBuf);

    impl Root {
        fn new(name: &str) -> Self {
            let path = env::temp_dir().join(format!("app_store_{}_{name}", process::id()));
            let _ = fs::remove_dir_all(&path);
            fs::create_dir_all(&path).unwrap();
            ROOT.with(|root| *root.borrow_mut() = Some(path.clone()));
            Self(path)
        }
    }

    impl Drop for Root {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    async fn tear_log(identifier: Identifier) {
        let path =
            locate(ROOT.with(|root| root.borrow().clone()).unwrap().as_path(), identifier, "log")
                .unwrap();
        let file = OpenOptions::new().append(true).open(path).unwrap();
        let size = file.metadata().unwrap().len();
        file.write_at(&sever_record(), size).unwrap();
        file.sync_data().unwrap();
    }

    #[test]
    fn open_creates_a_missing_store_only_when_asked() {
        let root = Root::new("missing");
        let identifier = Identifier { name: "never_created", version: Version([9, 0, 0]) };
        assert!(matches!(
            FsStore::open(&root.0, identifier, false),
            Err(FileStoreError::NotFound(_))
        ));
        assert!(FsStore::open(&root.0, identifier, true).is_ok());
        assert!(FsStore::open(&root.0, identifier, false).is_ok());
        assert!(root.0.join("never_created.000009.snap").is_file());
        assert!(root.0.join("never_created.000009.log").is_file());
    }

    #[test]
    fn versions_list_the_files_beside_a_nested_name() {
        let root = Root::new("versions");
        let nested = |version| Identifier { name: "user/42/calendar", version };
        assert_eq!(FsStore::versions(&root.0, nested(Version([1, 0, 0]))), Ok(Vec::new()));
        for version in [Version([3, 0, 0]), Version([1, 0, 0]), Version([0, 1, 0])] {
            FsStore::open(&root.0, nested(version), true).unwrap();
        }
        FsStore::open(
            &root.0,
            Identifier { name: "user/42/calendar-old", version: Version([9, 0, 0]) },
            true,
        )
        .unwrap();
        assert_eq!(
            FsStore::versions(&root.0, nested(Version([1, 0, 0]))),
            Ok(vec![Version([1, 0, 0]), Version([3, 0, 0]), Version([0, 1, 0])])
        );
        assert!(matches!(
            FsStore::versions(&root.0, Identifier { name: "a/../b", version: Version([1, 0, 0]) }),
            Err(FileStoreError::InvalidName(_))
        ));
    }

    #[test]
    fn open_accepts_nested_names_and_rejects_invalid_ones() {
        let root = Root::new("names");
        let nested = Identifier { name: "user/42/calendar", version: Version([1, 0, 0]) };
        let mut store = block_on(store::open::<FsStore>(nested)).unwrap();
        store.set(1, b"n".to_vec());
        store.save().unwrap();
        assert!(root.0.join("user/42/calendar.000001.log").is_file());
        assert_eq!(block_on(store::open::<FsStore>(nested)).unwrap().get(1), Some(&b"n"[..]));

        for name in ["", "/etc", "a/../b", "./a", "a//b", "a b", "a.b", "日本"] {
            let identifier = Identifier { name, version: Version([1, 0, 0]) };
            assert!(
                matches!(
                    FsStore::open(&root.0, identifier, true),
                    Err(FileStoreError::InvalidName(_))
                ),
                "{name:?}"
            );
        }
    }

    #[test]
    fn a_reopened_store_replays_the_log_and_cuts_a_torn_tail() {
        let _root = Root::new("reopen");
        let identifier = Identifier { name: "tenant", version: VERSION };
        let mut store = block_on(store::open::<FsStore>(identifier)).unwrap();
        let first = store.issue_id();
        store.set(first, b"payload".to_vec());
        store.save().unwrap();
        store.compact().unwrap();
        store.set(first + 1, b"second".to_vec());
        store.save().unwrap();
        store.close();
        drop(store);

        block_on(tear_log(identifier));
        let mut reopened = block_on(store::open::<FsStore>(identifier)).unwrap();
        assert_eq!(reopened.get(first), Some(&b"payload"[..]));
        assert_eq!(reopened.get(first + 1), Some(&b"second"[..]));
        let torn = reopened.size(File::Log).unwrap();
        reopened.set(first + 2, b"third".to_vec());
        reopened.save().unwrap();
        let record = LogRecord::set(first + 2, b"third".to_vec()).to_bytes().len() as u32;
        assert_eq!(reopened.size(File::Log).unwrap(), torn - sever_record().len() as u32 + record);
        drop(reopened);

        let again = block_on(store::open::<FsStore>(identifier)).unwrap();
        assert_eq!(snapshot(&again).len(), 3);
    }

    #[test]
    fn short_reads_and_writes_are_looped_to_completion() {
        let _root = Root::new("short_io");
        block_on(cases::trickle_io::<FsStore>("fs_short_io"));
    }

    #[test]
    fn stalled_io_fails_as_unknown_instead_of_looping() {
        let _root = Root::new("stalled_io");
        block_on(cases::stall_io::<FsStore>("fs_stalled_io"));
    }

    #[test]
    fn every_method_refuses_a_shrunken_log() {
        let _root = Root::new("shrunken_log");
        block_on(cases::shrink_log::<FsStore>("fs_shrunken_log"));
    }

    #[test]
    fn save_survives_a_fault_at_every_step() {
        let _root = Root::new("save_sweep");
        block_on(cases::sweep::<FsStore>("fs_save_sweep", Method::Save));
    }

    #[test]
    fn discard_survives_a_fault_at_every_step() {
        let _root = Root::new("discard_sweep");
        block_on(cases::sweep::<FsStore>("fs_discard_sweep", Method::Discard));
    }

    #[test]
    fn compact_survives_a_fault_at_every_step() {
        let _root = Root::new("compact_sweep");
        block_on(cases::sweep::<FsStore>("fs_compact_sweep", Method::Compact));
    }

    #[test]
    fn a_random_walk_with_faults_matches_the_model() {
        let _root = Root::new("model");
        block_on(cases::walk::<FsStore>("fs_model", 6, 40, tear_log));
    }

    #[test]
    fn compact_rewrites_an_untouched_snapshot_in_full() {
        let _root = Root::new("untouched");
        block_on(cases::pin_compact_rewrite::<FsStore>("fs_untouched"));
    }

    /// # names
    #[test]
    fn the_versions_of_a_store_are_listed_while_one_is_open() {
        let _root = Root::new("versions");
        block_on(cases::list_versions::<FsStore>("fs_versions"));
    }
}
