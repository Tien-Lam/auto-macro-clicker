//! Runs Tesseract in a second copy of this program. Tesseract cannot be
//! interrupted, and some of its internal failures end the process they are in.
//! Ending the copy stops a read at once and leaves the app unharmed.
use super::{Enlarged, Word};
use parking_lot::Mutex;
use std::{
    io::{self, BufRead, BufReader, Read, Write},
    process::{Child, ChildStdin, ChildStdout, Command, Stdio},
    sync::mpsc::{self, RecvTimeoutError},
    thread,
    time::{Duration, Instant},
};
use tesseract_rs::{TessPageSegMode, TesseractAPI, TesseractError};

const TIME_LIMIT: Duration = Duration::from_secs(10);
const MAX_PIXELS: usize = 32_000_000;
const MAX_REPLY: usize = 16_000_000;
/// Starts a reply. Anything the program prints before it is skipped.
const REPLY: &str = "amc-text-reply";

/// The engine needs more than the 1 MB that Windows gives a main thread.
const STACK_SIZE: usize = 8 * 1024 * 1024;

/// Kept between reads, because starting it takes longer than a small read. It
/// ends when this process does, even during a read, because its input closes.
static WORKER: Mutex<Option<Worker>> = Mutex::new(None);

struct Worker {
    process: Child,
    pipes: Option<Pipes>,
}
struct Pipes {
    requests: ChildStdin,
    replies: BufReader<ChildStdout>,
}
impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.process.kill();
        let _ = self.process.wait();
    }
}
impl Worker {
    fn start() -> io::Result<Self> {
        let mut command = command()?;
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
        }
        let mut process = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        let pipes = process.stdin.take().zip(process.stdout.take());
        Ok(Self {
            process,
            pipes: pipes.map(|(requests, replies)| Pipes {
                requests,
                replies: BufReader::new(replies),
            }),
        })
    }
}

#[cfg(not(test))]
fn command() -> io::Result<Command> {
    let mut command = Command::new(std::env::current_exe()?);
    command.arg(crate::TEXT_READER_ARGUMENT);
    Ok(command)
}
/// Tests have no app to start, so the test program serves its own requests.
#[cfg(test)]
fn command() -> io::Result<Command> {
    let mut command = Command::new(std::env::current_exe()?);
    command
        .args([tests::WORKER_TEST, "--exact", "--nocapture"])
        .env(tests::WORKER_VARIABLE, "1");
    Ok(command)
}

/// The time limit counts from `started`, when the picture was first worked on.
pub fn recognize(
    image: &Enlarged,
    started: Instant,
    cancelled: &dyn Fn() -> bool,
) -> Result<Vec<Vec<Word>>, String> {
    let time_limit = TIME_LIMIT.saturating_sub(started.elapsed());
    let table = request(image, time_limit, cancelled)?;
    parse_table(&table, image).ok_or("text reading returned an unknown result".into())
}

fn request(
    image: &Enlarged,
    time_limit: Duration,
    cancelled: &dyn Fn() -> bool,
) -> Result<String, String> {
    let deadline = Instant::now() + time_limit;
    let stop = || {
        if cancelled() {
            Some("text reading cancelled")
        } else if Instant::now() >= deadline {
            Some("text reading took too long; select a smaller area")
        } else {
            None
        }
    };
    // Only one read runs at a time, and each ends soon after it is cancelled.
    let mut slot = loop {
        if let Some(reason) = stop() {
            return Err(reason.into());
        }
        if let Some(slot) = WORKER.try_lock_for(Duration::from_millis(5)) {
            break slot;
        }
    };
    if let Some(worker) = slot.take() {
        match ask(worker, image, &stop) {
            Ok((worker, table)) => {
                *slot = Some(worker);
                return Ok(table);
            }
            // The kept worker may have ended since the last read: try a new one.
            Err(error) => stop().map_or(Ok(()), |_| Err(error))?,
        }
    }
    let worker = Worker::start().map_err(failed)?;
    let (worker, table) = ask(worker, image, &stop)?;
    *slot = Some(worker);
    Ok(table)
}

fn failed(error: io::Error) -> String {
    format!("text reading failed: {error}")
}

/// Any error drops the worker, which ends its process.
fn ask(
    mut worker: Worker,
    image: &Enlarged,
    stop: &dyn Fn() -> Option<&'static str>,
) -> Result<(Worker, String), String> {
    let mut pipes = worker.pipes.take().ok_or("text reading could not start")?;
    let mut message = Vec::with_capacity(image.grey.len() + 12);
    for field in [image.width, image.height, 96 * image.scale] {
        message.extend(field.to_le_bytes());
    }
    message.extend(&image.grey);
    let (sender, reply) = mpsc::channel();
    thread::Builder::new()
        .name("text-reading".into())
        .spawn(move || {
            let reply = pipes
                .requests
                .write_all(&message)
                .and_then(|()| pipes.requests.flush())
                .and_then(|()| read_reply(&mut pipes.replies));
            let _ = sender.send((reply, pipes));
        })
        .map_err(failed)?;
    loop {
        if let Some(reason) = stop() {
            return Err(reason.into());
        }
        match reply.recv_timeout(Duration::from_millis(5)) {
            Ok((reply, pipes)) => {
                let table = reply.map_err(failed)?;
                worker.pipes = Some(pipes);
                return Ok((worker, table));
            }
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => {
                return Err("text reading ended unexpectedly".into())
            }
        }
    }
}

fn read_reply(replies: &mut impl BufRead) -> io::Result<String> {
    let invalid = |text: &str| io::Error::new(io::ErrorKind::InvalidData, text.to_owned());
    loop {
        let mut line = String::new();
        if replies.read_line(&mut line)? == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        let Some((_, header)) = line.split_once(REPLY) else {
            continue;
        };
        let (kind, length) = header.trim().split_once(' ').ok_or(invalid("bad reply"))?;
        let length = length.parse().ok().filter(|length| *length <= MAX_REPLY);
        let mut body = vec![0; length.ok_or(invalid("bad reply length"))?];
        replies.read_exact(&mut body)?;
        let body = String::from_utf8(body).map_err(|_| invalid("bad reply text"))?;
        return if kind == "ok" {
            Ok(body)
        } else {
            Err(invalid(&body))
        };
    }
}

/// The second copy: answers requests until its input closes. Requests are read
/// apart from the engine, so that closing the input also ends a running read.
pub(crate) fn serve() -> io::Result<()> {
    // If the engine fails, the app reports it. Windows must not show a dialog.
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Diagnostics::Debug as debug;
        debug::SetErrorMode(debug::SEM_FAILCRITICALERRORS | debug::SEM_NOGPFAULTERRORBOX);
    }
    let (sender, requests) = mpsc::channel();
    thread::Builder::new()
        .stack_size(STACK_SIZE)
        .spawn(move || {
            let _ = answer(&requests);
            end_process();
        })?;
    let mut input = io::stdin().lock();
    while let Ok(request) = read_request(&mut input) {
        if sender.send(request).is_err() {
            break;
        }
    }
    end_process()
}

/// Ends without the usual clean-up, which is unsafe while the engine runs.
fn end_process() -> ! {
    #[cfg(windows)]
    unsafe {
        use windows_sys::Win32::System::Threading::{GetCurrentProcess, TerminateProcess};
        TerminateProcess(GetCurrentProcess(), 0);
    }
    std::process::exit(0)
}

struct Request {
    width: u32,
    height: u32,
    resolution: u32,
    grey: Vec<u8>,
}

fn read_request(input: &mut impl Read) -> io::Result<Request> {
    let mut field = || {
        let mut bytes = [0; 4];
        input.read_exact(&mut bytes)?;
        io::Result::Ok(u32::from_le_bytes(bytes))
    };
    let (width, height, resolution) = (field()?, field()?, field()?);
    let pixels = (width as usize).saturating_mul(height as usize);
    if pixels == 0 || pixels > MAX_PIXELS {
        return Err(io::ErrorKind::InvalidData.into());
    }
    let mut grey = vec![0; pixels];
    input.read_exact(&mut grey)?;
    Ok(Request {
        width,
        height,
        resolution,
        grey,
    })
}

fn answer(requests: &mpsc::Receiver<Request>) -> io::Result<()> {
    let mut replies = io::stdout().lock();
    let mut engine = None;
    for request in requests {
        let (kind, body) = match read(&mut engine, &request) {
            Ok(table) => ("ok", table),
            Err(error) => ("error", error.to_string()),
        };
        write!(replies, "\n{REPLY} {kind} {}\n{body}", body.len())?;
        replies.flush()?;
        if kind != "ok" {
            break; // The next read starts afresh.
        }
    }
    Ok(())
}

fn read(engine: &mut Option<TesseractAPI>, request: &Request) -> Result<String, TesseractError> {
    if engine.is_none() {
        let new = TesseractAPI::new();
        new.init_embedded("eng")?;
        new.set_page_seg_mode(TessPageSegMode::PSM_SINGLE_BLOCK)?;
        *engine = Some(new);
    }
    let engine = engine.as_ref().ok_or(TesseractError::InitError)?;
    let (width, height) = (request.width as i32, request.height as i32);
    engine.set_image(&request.grey, width, height, 1, width)?;
    engine.set_source_resolution(request.resolution as i32)?;
    engine.get_tsv_text(0)
}

/// Reads one row per word: level, page, block, paragraph, line, word, left,
/// top, width, height, confidence, text. Other levels are not words.
fn parse_table(table: &str, image: &Enlarged) -> Option<Vec<Vec<Word>>> {
    let mut lines: Vec<Vec<Word>> = Vec::new();
    let mut current = Vec::new();
    for row in table.lines().filter(|row| row.starts_with("5\t")) {
        let fields: Vec<&str> = row.splitn(12, '\t').collect();
        let [_, page, block, paragraph, line, _, place @ .., confidence, text] = fields.as_slice()
        else {
            return None;
        };
        let place: Vec<i32> = place
            .iter()
            .map(|v| v.parse())
            .collect::<Result<_, _>>()
            .ok()?;
        let [left, top, width, height] = place[..] else {
            return None;
        };
        let confidence = confidence.parse().ok()?;
        if text.trim().is_empty() {
            continue;
        }
        let line = vec![*page, *block, *paragraph, *line];
        if line != current {
            lines.push(Vec::new());
            current = line;
        }
        lines.last_mut()?.push(Word {
            text: text.trim().into(),
            rect: image.desktop_rect((left, top, left + width, top + height)),
            confidence,
        });
    }
    Some(lines)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::visual::Rect;
    use std::sync::atomic::{AtomicUsize, Ordering};

    pub const WORKER_TEST: &str = "text_recognition::engine::tests::worker_process";
    pub const WORKER_VARIABLE: &str = "AMC_TEXT_READER_TEST";

    /// Not a test: the second process that the tests start.
    #[test]
    fn worker_process() {
        if std::env::var_os(WORKER_VARIABLE).is_some() {
            serve().unwrap();
        }
    }

    /// Noise keeps the engine busy for a long time.
    fn picture(width: u32, height: u32) -> Enlarged {
        let mut state = 1u32;
        let mut noise = || {
            state = state.wrapping_mul(1_103_515_245).wrapping_add(12_345);
            if state >> 30 == 0 {
                0
            } else {
                255
            }
        };
        Enlarged {
            width,
            height,
            grey: (0..width * height).map(|_| noise()).collect(),
            shrink: 1,
            scale: 1,
            source: Rect {
                x: 0,
                y: 0,
                width,
                height,
            },
        }
    }

    #[test]
    fn a_stopped_read_ends_at_once_and_does_not_delay_the_next_one() {
        let slow = picture(3000, 3000);
        let checks = AtomicUsize::new(0);
        let start = Instant::now();
        let cancelled = || checks.fetch_add(1, Ordering::SeqCst) > 40;
        let error = request(&slow, TIME_LIMIT, &cancelled).unwrap_err();
        assert!(error.contains("cancelled"), "{error}");
        let error = request(&slow, Duration::from_millis(300), &|| false).unwrap_err();
        assert!(error.contains("too long"), "{error}");
        request(&picture(40, 40), TIME_LIMIT, &|| false).unwrap();
        assert!(start.elapsed() < TIME_LIMIT, "{:?}", start.elapsed());

        // A kept worker that ended by itself is replaced without an error.
        let ended = |slot: &mut Option<Worker>| slot.as_mut().unwrap().process.kill();
        ended(&mut WORKER.lock()).unwrap();
        request(&picture(40, 40), TIME_LIMIT, &|| false).unwrap();
    }

    #[test]
    fn a_running_read_ends_when_the_app_does() {
        let mut worker = Worker::start().unwrap();
        let Pipes {
            mut requests,
            replies,
        } = worker.pipes.take().unwrap();
        let slow = picture(3000, 3000);
        for field in [slow.width, slow.height, 96] {
            requests.write_all(&field.to_le_bytes()).unwrap();
        }
        requests.write_all(&slow.grey).unwrap();
        thread::sleep(Duration::from_millis(500));
        assert!(worker.process.try_wait().unwrap().is_none());
        drop(requests); // Windows closes it when the app ends, however it ends.
        let start = Instant::now();
        while worker.process.try_wait().unwrap().is_none() {
            assert!(start.elapsed() < Duration::from_secs(3));
            thread::sleep(Duration::from_millis(5));
        }
        drop(replies);
    }

    #[test]
    fn replies_are_found_after_other_output_and_checked() {
        let reply = |text: &str| read_reply(&mut text.as_bytes());
        assert_eq!(
            reply("running 1 test\nx amc-text-reply ok 3\nabc").unwrap(),
            "abc"
        );
        assert!(reply("amc-text-reply error 4\nfull")
            .unwrap_err()
            .to_string()
            .contains("full"));
        for broken in [
            "",
            "amc-text-reply ok 9\nabc",
            "amc-text-reply ok 99999999999\n",
            "amc-text-reply\n",
        ] {
            assert!(reply(broken).is_err(), "{broken}");
        }
        let image = picture(40, 40);
        assert!(parse_table("5\t1\t1\t1\t1\t1\t9\t9\t9\t9\tx\thello", &image).is_none());
        assert!(parse_table("5\t1\t1", &image).is_none());
        assert!(parse_table("4\t1\t1", &image).unwrap().is_empty());
    }
}
