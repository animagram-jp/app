#![cfg(not(target_arch = "wasm32"))]

extern crate alloc;

use alloc::{
    format,
    string::{String, ToString},
    sync::Arc,
    vec,
    vec::Vec,
};
use core::time::Duration;
use std::{
    env, fs,
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    path::Path,
    sync::{Mutex, MutexGuard, PoisonError},
    thread,
    time::Instant,
};

use app::{
    Input, Output,
    event::{Event, VisualViewportEvent},
    host::{
        Command, EventType,
        dom::{Id, Tag},
    },
};
use serde_json::{Value, json};

const INDEX: &str = include_str!("host/index.html");
const APP_JS: &str = include_str!("host/app.js");
const APP_WASM: &[u8] = b"\0asm\x01\0\0\0";
const WAIT_LIMIT: Duration = Duration::from_secs(30);

struct Message {
    head: String,
    body: Vec<u8>,
}

fn read_message(stream: &mut BufReader<TcpStream>) -> Option<Message> {
    let mut head = String::new();
    let mut length = 0;
    loop {
        let mut line = String::new();
        if stream.read_line(&mut line).ok()? == 0 {
            return None;
        }
        if line == "\r\n" {
            break;
        }
        if head.is_empty() {
            head = line.trim_end().to_string();
        } else if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("content-length")
        {
            length = value.trim().parse().ok()?;
        }
    }
    let mut body = vec![0; length];
    stream.read_exact(&mut body).ok()?;
    Some(Message { head, body })
}

fn write_message(stream: &mut TcpStream, head: &str, content_type: &str, body: &[u8]) {
    let head = format!(
        "{head}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(head.as_bytes()).and_then(|()| stream.write_all(body));
}

struct Exchange {
    event:       Option<Event>,
    unread_size: usize,
}

type Application = dyn FnMut(Exchange) -> Vec<Command> + Send;

struct Site {
    origin: String,
}

impl Site {
    fn serve(application: impl FnMut(Exchange) -> Vec<Command> + Send + 'static) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let origin = format!("http://{}", listener.local_addr().unwrap());
        let application: Arc<Mutex<Application>> = Arc::new(Mutex::new(application));
        thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                let application = Arc::clone(&application);
                thread::spawn(move || Self::respond(stream, &application));
            }
        });
        Self { origin }
    }

    fn respond(mut stream: TcpStream, application: &Mutex<Application>) {
        let Some(request) = read_message(&mut BufReader::new(stream.try_clone().unwrap())) else {
            return;
        };
        let mut words = request.head.split(' ');
        let (method, target) = (words.next().unwrap_or(""), words.next().unwrap_or(""));
        let (path, query) = target.split_once('?').unwrap_or((target, ""));

        match (method, path) {
            ("GET", "/") => {
                write_message(&mut stream, "HTTP/1.1 200 OK", "text/html", INDEX.as_bytes())
            }
            ("GET", "/app/app.js") => {
                write_message(&mut stream, "HTTP/1.1 200 OK", "text/javascript", APP_JS.as_bytes())
            }
            ("GET", "/app/app_bg.wasm") => {
                write_message(&mut stream, "HTTP/1.1 200 OK", "application/wasm", APP_WASM)
            }
            ("POST", "/app/start" | "/app/event") => {
                let event = match path {
                    "/app/event" => Some(Event::decode(&mut &request.body[..]).unwrap()),
                    _ => None,
                };
                let unread_size = query.strip_prefix("unread=").unwrap().parse().unwrap();
                let commands = application.lock().unwrap()(Exchange { event, unread_size });
                let frames: Vec<Vec<u8>> = commands.iter().map(Output::to_bytes).collect();
                write_message(
                    &mut stream,
                    "HTTP/1.1 200 OK",
                    "application/json",
                    json!(frames).to_string().as_bytes(),
                );
            }
            ("GET", _) if path.ends_with(".js") && !path.contains("..") => {
                let file =
                    Path::new(env!("CARGO_MANIFEST_DIR")).join("distribution").join(&path[1..]);
                match fs::read(file) {
                    Ok(body) => {
                        write_message(&mut stream, "HTTP/1.1 200 OK", "text/javascript", &body)
                    }
                    Err(_) => {
                        write_message(&mut stream, "HTTP/1.1 404 Not Found", "text/plain", b"")
                    }
                }
            }
            _ => write_message(&mut stream, "HTTP/1.1 404 Not Found", "text/plain", b""),
        }
    }
}

struct Browser {
    remote:  String,
    session: String,
    _driver: MutexGuard<'static, ()>,
}

static DRIVER: Mutex<()> = Mutex::new(());

impl Browser {
    fn open(url: &str) -> Self {
        let driver = DRIVER.lock().unwrap_or_else(PoisonError::into_inner);
        let remote = env::var("GECKODRIVER_REMOTE").expect("GECKODRIVER_REMOTE");
        let remote = remote.trim_start_matches("http://").trim_end_matches('/').to_string();
        let capabilities = json!({ "capabilities": { "alwaysMatch": { "moz:firefoxOptions": { "args": ["-headless"] } } } });
        let session = Self::request(&remote, "POST", "/session", Some(&capabilities))["sessionId"]
            .as_str()
            .unwrap()
            .to_string();
        let browser = Self { remote, session, _driver: driver };
        browser.command("POST", "/url", Some(&json!({ "url": url })));
        browser
    }

    fn request(remote: &str, method: &str, path: &str, body: Option<&Value>) -> Value {
        let body = body.map(Value::to_string).unwrap_or_default();
        let mut stream = TcpStream::connect(remote).unwrap();
        write!(
            stream,
            "{method} {path} HTTP/1.1\r\nHost: {remote}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        )
        .unwrap();
        let response = read_message(&mut BufReader::new(stream)).unwrap();
        let mut value: Value = serde_json::from_slice(&response.body).unwrap();
        assert!(response.head.contains(" 200 "), "{method} {path}: {value}");
        value["value"].take()
    }

    fn command(&self, method: &str, path: &str, body: Option<&Value>) -> Value {
        Self::request(&self.remote, method, &format!("/session/{}{path}", self.session), body)
    }

    fn execute(&self, script: &str) -> Value {
        self.command("POST", "/execute/sync", Some(&json!({ "script": script, "args": [] })))
    }

    fn wait(&self, script: &str, passes: impl Fn(&Value) -> bool) -> Value {
        let start = Instant::now();
        loop {
            let value = self.execute(script);
            if passes(&value) {
                return value;
            }
            assert!(start.elapsed() < WAIT_LIMIT, "{script}: {value}");
            thread::sleep(Duration::from_millis(50));
        }
    }

    fn window(&self) -> Value {
        self.command("GET", "/window", None)
    }

    fn open_window(&self, url: &str) -> Value {
        let window =
            self.command("POST", "/window/new", Some(&json!({ "type": "tab" })))["handle"].take();
        self.switch_window(&window);
        self.command("POST", "/url", Some(&json!({ "url": url })));
        window
    }

    fn switch_window(&self, window: &Value) {
        self.command("POST", "/window", Some(&json!({ "handle": window })));
    }

    fn close_window(&self) {
        self.command("DELETE", "/window", None);
    }

    fn resize_window(&self, width: u32, height: u32) {
        self.command("POST", "/window/rect", Some(&json!({ "width": width, "height": height })));
    }
}

impl Drop for Browser {
    fn drop(&mut self) {
        let _ = TcpStream::connect(&self.remote).and_then(|mut stream| {
            write!(
                stream,
                "DELETE /session/{} HTTP/1.1\r\nHost: {}\r\nConnection: close\r\n\r\n",
                self.session, self.remote
            )?;
            stream.read_to_end(&mut Vec::new())
        });
    }
}

#[test]
fn commands_run_once_in_ring_order_when_commands_fire_dom_events() {
    let button = Id::new(&[(Tag::Main, 0), (Tag::Button, 0)]);
    let inputs =
        [Id::new(&[(Tag::Main, 0), (Tag::Input, 1)]), Id::new(&[(Tag::Main, 0), (Tag::Input, 2)])];
    let dialog = Id::new(&[(Tag::Dialog, 0)]);
    let output = Id::new(&[(Tag::Main, 0), (Tag::Output, 0)]);

    let text_count = Arc::new(Mutex::new(0u32));
    let amid_drain = Arc::new(Mutex::new(Vec::new()));
    let site = Site::serve({
        let (inputs, text_count, amid_drain) =
            (inputs.clone(), Arc::clone(&text_count), Arc::clone(&amid_drain));
        move |Exchange { event, unread_size }| {
            let mut text_count = text_count.lock().unwrap();
            let mut text = || {
                *text_count += 1;
                Command::SetText { id: output.clone(), value: text_count.to_string() }
            };
            let Some(event) = event else {
                return vec![text()];
            };
            let Event::Element(element) = event else {
                return Vec::new();
            };
            if unread_size > 0 {
                amid_drain.lock().unwrap().push((element.event_type, element.id.clone()));
            }
            match element.event_type {
                EventType::Click if element.id == button => vec![
                    text(),
                    Command::Focus { id: inputs[0].clone() },
                    text(),
                    Command::ShowModal { id: dialog.clone() },
                    text(),
                    Command::Close { id: dialog.clone() },
                    text(),
                ],
                EventType::FocusIn if element.id == inputs[0] => {
                    vec![text(), Command::Focus { id: inputs[1].clone() }, text()]
                }
                EventType::FocusIn => vec![text()],
                _ => Vec::new(),
            }
        }
    });

    let browser = Browser::open(&format!("{}/", site.origin));
    browser.wait("return take_texts()", |texts| texts == &json!(["1"]));
    let texts =
        browser.execute("document.getElementById('main_button').click(); return take_texts()");

    let expected: Vec<String> =
        (1..=*text_count.lock().unwrap()).map(|text| text.to_string()).collect();
    assert_eq!(texts, json!(expected));

    let amid_drain = amid_drain.lock().unwrap();
    for input in &inputs {
        assert!(amid_drain.contains(&(EventType::FocusIn, input.clone())), "{amid_drain:?}");
    }
}

#[test]
fn a_command_completes_before_the_next_one_starts() {
    let button = Id::new(&[(Tag::Main, 0), (Tag::Button, 0)]);
    let input = Id::new(&[(Tag::Main, 0), (Tag::Input, 1)]);
    let dialog = Id::new(&[(Tag::Dialog, 0)]);
    let dialog_input = Id::new(&[(Tag::Dialog, 0), (Tag::Input, 0)]);
    let output = Id::new(&[(Tag::Main, 0), (Tag::Output, 0)]);

    let focused = Arc::new(Mutex::new(Vec::new()));
    let site = Site::serve({
        let focused = Arc::clone(&focused);
        move |Exchange { event, .. }| match event {
            None => vec![Command::SetText { id: output.clone(), value: "1".to_string() }],
            Some(Event::Element(element)) => match element.event_type {
                EventType::Click if element.id == button => vec![
                    Command::Focus { id: input.clone() },
                    Command::ShowModal { id: dialog.clone() },
                    Command::Close { id: dialog.clone() },
                ],
                EventType::FocusIn => {
                    focused.lock().unwrap().push(element.id);
                    Vec::new()
                }
                _ => Vec::new(),
            },
            Some(_) => Vec::new(),
        }
    });

    let browser = Browser::open(&format!("{}/", site.origin));
    browser.wait("return take_texts()", |texts| texts == &json!(["1"]));
    browser.execute("document.getElementById('main_button').click()");

    assert!(focused.lock().unwrap().contains(&dialog_input), "{:?}", focused.lock().unwrap());
}

fn wait(passes: impl Fn() -> bool) {
    let start = Instant::now();
    while !passes() {
        assert!(start.elapsed() < WAIT_LIMIT);
        thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn a_vacancy_is_told_once_every_occupant_is_gone() {
    let output = Id::new(&[(Tag::Main, 0), (Tag::Output, 0)]);
    let name = "a_vacancy_is_told_once_every_occupant_is_gone";

    let vacancies = Arc::new(Mutex::new(Vec::new()));
    let site = Site::serve({
        let vacancies = Arc::clone(&vacancies);
        let mut start_count = 0;
        move |Exchange { event, .. }| match event {
            None => {
                start_count += 1;
                let command = match start_count {
                    1 | 2 => Command::Occupancy { name: name.to_string() },
                    _ => Command::Vacancy { name: name.to_string() },
                };
                vec![command, Command::SetText { id: output.clone(), value: "1".to_string() }]
            }
            Some(Event::Vacancy { name }) => {
                vacancies.lock().unwrap().push(name);
                Vec::new()
            }
            Some(_) => Vec::new(),
        }
    });

    let url = format!("{}/", site.origin);
    let browser = Browser::open(&url);
    let mut windows = vec![browser.window()];
    browser.wait("return take_texts()", |texts| texts == &json!(["1"]));
    for _ in 0..2 {
        windows.push(browser.open_window(&url));
        browser.wait("return take_texts()", |texts| texts == &json!(["1"]));
    }

    browser.switch_window(&windows[0]);
    browser.close_window();
    browser.switch_window(&windows[2]);
    browser.execute("return new Promise((resolve) => setTimeout(resolve, 500))");
    assert!(vacancies.lock().unwrap().is_empty());

    browser.switch_window(&windows[1]);
    browser.close_window();
    browser.switch_window(&windows[2]);
    wait(|| !vacancies.lock().unwrap().is_empty());
    assert_eq!(*vacancies.lock().unwrap(), [name]);
}

#[test]
fn a_page_that_awaits_a_vacancy_stops_occupying() {
    let output = Id::new(&[(Tag::Main, 0), (Tag::Output, 0)]);
    let name = "a_page_that_awaits_a_vacancy_stops_occupying";

    let vacancies = Arc::new(Mutex::new(Vec::new()));
    let site = Site::serve({
        let vacancies = Arc::clone(&vacancies);
        move |Exchange { event, .. }| match event {
            None => vec![
                Command::Occupancy { name: name.to_string() },
                Command::Occupancy { name: name.to_string() },
                Command::Vacancy { name: name.to_string() },
                Command::SetText { id: output.clone(), value: "1".to_string() },
            ],
            Some(Event::Vacancy { name }) => {
                vacancies.lock().unwrap().push(name);
                Vec::new()
            }
            Some(_) => Vec::new(),
        }
    });

    let browser = Browser::open(&format!("{}/", site.origin));
    browser.wait("return take_texts()", |texts| texts == &json!(["1"]));
    wait(|| !vacancies.lock().unwrap().is_empty());
    assert_eq!(*vacancies.lock().unwrap(), [name]);
}

#[test]
fn the_visual_viewport_tells_its_size_and_scale_once_it_is_resized() {
    let output = Id::new(&[(Tag::Main, 0), (Tag::Output, 0)]);

    let resizes = Arc::new(Mutex::new(Vec::new()));
    let site = Site::serve({
        let resizes = Arc::clone(&resizes);
        move |Exchange { event, .. }| match event {
            None => vec![Command::SetText { id: output.clone(), value: "1".to_string() }],
            Some(Event::VisualViewport(VisualViewportEvent::Resize {
                width_in_px,
                height_in_px,
                scale,
            })) => {
                resizes.lock().unwrap().push([width_in_px, height_in_px, scale]);
                Vec::new()
            }
            Some(_) => Vec::new(),
        }
    });

    let browser = Browser::open(&format!("{}/", site.origin));
    browser.wait("return take_texts()", |texts| texts == &json!(["1"]));
    browser.resize_window(640, 480);
    wait(|| {
        let viewport = browser.execute(
            "return [visualViewport.width, visualViewport.height, visualViewport.scale].map(Math.fround)",
        );
        let viewport: Vec<_> = viewport.as_array().unwrap().iter().map(Value::as_f64).collect();
        let resizes = resizes.lock().unwrap();
        viewport[0] == Some(640.0)
            && resizes.last().is_some_and(|resize| resize.map(Some)[..] == viewport[..])
    });
}
