use alloc::{sync::Arc, vec, vec::Vec};
use core::{
    fmt::{self, Display, Formatter},
    net::SocketAddr,
    num::{NonZeroU64, NonZeroUsize},
    primitive::{bool, u64},
    result::Result::{self, Err, Ok},
    time::Duration,
};
use std::{
    eprintln,
    io::{self, ErrorKind, Read, Write},
    net::{TcpListener, TcpStream},
    sync::Mutex,
    thread::{self, JoinHandle},
    time::{SystemTime, UNIX_EPOCH},
};

use crate::{
    Error, Output,
    bit::Zero,
    event::{
        STATUS_BAD_REQUEST, STATUS_CONFLICT, STATUS_CONTENT_TOO_LARGE, STATUS_FORBIDDEN,
        STATUS_HEADER_TOO_LARGE, STATUS_INTERNAL_SERVER_ERROR, STATUS_LENGTH_REQUIRED,
        STATUS_UNAUTHORIZED, STATUS_VERSION_NOT_SUPPORTED,
    },
    file_store::FsStore,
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
