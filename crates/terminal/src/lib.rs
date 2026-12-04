//! One shell in a pty, emulated by alacritty_terminal. The reader thread parses the output into
//! the grid and picks out the agent status reports (OSC 7501); the UI only reads the grid to paint.

pub mod keys;
pub mod links;
pub mod osc;
pub mod serialize;
pub mod shell;
pub mod view;

use std::io::{Read, Write};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use alacritty_terminal::event::{Event as AlacEvent, EventListener};
use alacritty_terminal::grid::Dimensions;
use alacritty_terminal::sync::FairMutex;
use alacritty_terminal::term::test::TermSize;
use alacritty_terminal::term::{Config, Term};
use alacritty_terminal::vte::ansi::Processor;
use anyhow::{Context as _, Result};
use parking_lot::Mutex;
use portable_pty::{CommandBuilder, MasterPty, PtySize, native_pty_system};

use crate::osc::Osc7501Scanner;
use agents::sessions::SavedAgent;
use agents::status::{self as agent_status, AgentMessage};

gpui_kit::actions!(terminal, [SendTab, SendBackTab]);

/// Tab and Shift-Tab belong to the shell (completion), not to focus navigation: GPUI runs key
/// bindings before key listeners, so the Root's own `tab` binding would otherwise win.
pub fn init(cx: &mut gpui_kit::App) {
    use gpui_kit::KeyBinding;
    cx.bind_keys([
        KeyBinding::new("tab", SendTab, Some("Terminal")),
        KeyBinding::new("shift-tab", SendBackTab, Some("Terminal")),
    ]);
}

/// What the reader thread tells the UI.
pub enum TerminalEvent {
    /// New output was parsed into the grid.
    Wakeup,
    Title(String),
    ResetTitle,
    Clipboard(String),
    Agent(AgentMessage),
    Bell,
    /// The shell exited, with its code when known.
    Exit(i32),
}

#[derive(Clone)]
pub struct Listener {
    events: async_channel::Sender<TerminalEvent>,
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
}

impl EventListener for Listener {
    fn send_event(&self, event: AlacEvent) {
        let event = match event {
            AlacEvent::Title(title) => TerminalEvent::Title(title),
            AlacEvent::ResetTitle => TerminalEvent::ResetTitle,
            AlacEvent::ClipboardStore(_, text) => TerminalEvent::Clipboard(text),
            AlacEvent::Bell => TerminalEvent::Bell,
            // Answers to queries (cursor position, device attributes…) go straight back to the shell.
            AlacEvent::PtyWrite(text) => {
                let mut writer = self.writer.lock();
                let _ = writer.write_all(text.as_bytes());
                let _ = writer.flush();
                return;
            }
            _ => return,
        };
        let _ = self.events.try_send(event);
    }
}

pub type SharedTerm = Arc<FairMutex<Term<Listener>>>;

/// Size in cells.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct GridSize {
    pub cols: u16,
    pub rows: u16,
}

pub struct StartOptions {
    pub cwd: String,
    pub size: GridSize,
    /// Screen and scrollback of the previous session, as escape sequences, drawn before the shell starts.
    pub restored_screen: Option<String>,
    /// Claude session to bring back: the shell starts in its folder and relaunches it once ready.
    pub resume_agent: Option<SavedAgent>,
    /// Typed into the shell once it is ready (e.g. `claude` for a new agent).
    pub startup_command: Option<String>,
}

pub struct TerminalSession {
    pub term: SharedTerm,
    master: Mutex<Box<dyn MasterPty + Send>>,
    writer: Arc<Mutex<Box<dyn Write + Send>>>,
    child: Mutex<Box<dyn portable_pty::Child + Send + Sync>>,
    pub events: async_channel::Receiver<TerminalEvent>,
    /// Set by the reader when it signals new output; cleared by the UI once it has drawn it.
    wakeup_pending: Arc<AtomicBool>,
    pub shell_pid: Option<u32>,
    /// The shell's own process name (`zsh`, `bash`…).
    pub shell_name: String,
    /// The Claude session typed at startup, until it has had time to register itself.
    relaunched: Mutex<Option<(SavedAgent, Instant)>>,
}

const SCROLLBACK_LINES: usize = 10_000;
const RESTORED_MARKER: &str = "\x1b[0m\r\n\x1b[2m── session précédente ──\x1b[0m\r\n";
// How long a relaunched Claude counts as running before it shows up in its session file.
const RELAUNCH_GRACE: Duration = Duration::from_secs(30);
const SHELL_READY_POLL: Duration = Duration::from_millis(150);
// Slow rc files (plugin managers…) get this long before the command is typed anyway.
const SHELL_READY_TIMEOUT: Duration = Duration::from_secs(10);

impl TerminalSession {
    pub fn start(options: StartOptions) -> Result<Arc<Self>> {
        let (tx, rx) = async_channel::unbounded();
        let size =
            PtySize { rows: options.size.rows.max(1), cols: options.size.cols.max(2), pixel_width: 0, pixel_height: 0 };
        let pair = native_pty_system().openpty(size).context("ouverture du pty")?;

        let spec = shell::default_shell();
        let mut cmd = CommandBuilder::new(&spec.program);
        cmd.args(&spec.args);
        // Claude finds its conversation from the folder it is started in.
        let cwd = options
            .resume_agent
            .as_ref()
            .map(|a| a.cwd.clone())
            .into_iter()
            .chain(std::iter::once(options.cwd.clone()))
            .find(|dir| store::paths::is_dir(dir))
            .unwrap_or_else(|| store::paths::home_dir().to_string_lossy().into_owned());
        cmd.cwd(&cwd);
        cmd.env_clear();
        for (key, value) in shell::shell_env() {
            cmd.env(key, value);
        }
        let child = pair.slave.spawn_command(cmd).context("lancement du shell")?;
        drop(pair.slave);

        let writer: Arc<Mutex<Box<dyn Write + Send>>> = Arc::new(Mutex::new(pair.master.take_writer()?));
        let mut reader = pair.master.try_clone_reader()?;
        let listener = Listener { events: tx.clone(), writer: writer.clone() };
        let config = Config { scrolling_history: SCROLLBACK_LINES, ..Config::default() };
        let term_size = TermSize::new(size.cols as usize, size.rows as usize);
        let term = Arc::new(FairMutex::new(Term::new(config, &term_size, listener)));

        let mut processor: Processor = Processor::new();
        // A resumed Claude conversation prints itself again, so its old screen would only repeat it.
        let resuming = options.resume_agent.as_ref().is_some_and(|a| a.session_id.is_some());
        if let Some(screen) = options.restored_screen.as_deref().filter(|s| !s.is_empty() && !resuming) {
            let mut term = term.lock();
            processor.advance(&mut *term, screen.as_bytes());
            processor.advance(&mut *term, RESTORED_MARKER.as_bytes());
        }

        let shell_name = std::path::Path::new(&spec.program)
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let wakeup_pending = Arc::new(AtomicBool::new(false));
        let session = Arc::new(Self {
            term: term.clone(),
            master: Mutex::new(pair.master),
            writer: writer.clone(),
            shell_pid: child.process_id(),
            child: Mutex::new(child),
            events: rx,
            wakeup_pending: wakeup_pending.clone(),
            shell_name,
            relaunched: Mutex::new(None),
        });

        // Reader: parse into the grid, signal the UI at most once per batch it hasn't drawn yet.
        {
            let tx = tx.clone();
            std::thread::Builder::new().name("pty-reader".into()).spawn(move || {
                let mut scanner = Osc7501Scanner::default();
                let mut buf = vec![0u8; 64 * 1024];
                loop {
                    let n = match reader.read(&mut buf) {
                        Ok(0) | Err(_) => break,
                        Ok(n) => n,
                    };
                    let chunk = &buf[..n];
                    for body in scanner.feed(chunk) {
                        match agent_status::parse(&body) {
                            Some(AgentMessage::Query) => {
                                let mut w = writer.lock();
                                let _ = w.write_all(agent_status::QUERY_REPLY.as_bytes());
                                let _ = w.flush();
                            }
                            Some(message) => {
                                let _ = tx.try_send(TerminalEvent::Agent(message));
                            }
                            None => {}
                        }
                    }
                    processor.advance(&mut *term.lock(), chunk);
                    if !wakeup_pending.swap(true, Ordering::AcqRel) {
                        let _ = tx.try_send(TerminalEvent::Wakeup);
                    }
                }
            })?;
        }

        // Waiter: report the exit code once the shell is gone.
        {
            let weak = Arc::downgrade(&session);
            std::thread::Builder::new().name("pty-wait".into()).spawn(move || {
                loop {
                    std::thread::sleep(Duration::from_millis(200));
                    let Some(session) = weak.upgrade() else { return };
                    let status = session.child.lock().try_wait();
                    match status {
                        Ok(Some(status)) => {
                            let _ = tx.try_send(TerminalEvent::Exit(status.exit_code() as i32));
                            return;
                        }
                        Ok(None) => {}
                        Err(_) => {
                            let _ = tx.try_send(TerminalEvent::Exit(-1));
                            return;
                        }
                    }
                }
            })?;
        }

        let command = match &options.resume_agent {
            Some(agent) => {
                *session.relaunched.lock() = Some((agent.clone(), Instant::now()));
                Some(agents::sessions::resume_command(agent))
            }
            None => options.startup_command.clone(),
        };
        if let Some(command) = command {
            session.type_when_ready(command);
        }
        Ok(session)
    }

    /// The UI drew the latest output: the next batch should wake it again.
    pub fn take_wakeup(&self) {
        self.wakeup_pending.store(false, Ordering::Release);
    }

    pub fn write(&self, bytes: &[u8]) {
        let mut writer = self.writer.lock();
        let _ = writer.write_all(bytes);
        let _ = writer.flush();
    }

    pub fn resize(&self, size: GridSize) {
        if size.cols < 2 || size.rows < 1 {
            return;
        }
        let _ =
            self.master.lock().resize(PtySize { rows: size.rows, cols: size.cols, pixel_width: 0, pixel_height: 0 });
        self.term.lock().resize(TermSize::new(size.cols as usize, size.rows as usize));
    }

    pub fn grid_size(&self) -> GridSize {
        let term = self.term.lock();
        GridSize { cols: term.columns() as u16, rows: term.screen_lines() as u16 }
    }

    pub fn kill(&self) {
        let _ = self.child.lock().kill();
    }

    /// The shell's current directory (None on Windows, or when it can't be read).
    pub fn cwd(&self) -> Option<String> {
        let pid = self.shell_pid?;
        process_cwd(pid)
    }

    /// Name of the process in the foreground of the terminal (the shell, `vim`, `claude`…).
    pub fn foreground_process(&self) -> Option<String> {
        #[cfg(unix)]
        {
            let pid = self.master.lock().process_group_leader()?;
            process_name(pid as u32)
        }
        #[cfg(not(unix))]
        {
            Some(self.shell_name.clone())
        }
    }

    /// The Claude session relaunched in this terminal moments ago, if it may not be visible yet.
    pub fn relaunched_agent(&self) -> Option<SavedAgent> {
        let relaunched = self.relaunched.lock();
        relaunched.as_ref().filter(|(_, at)| at.elapsed() < RELAUNCH_GRACE).map(|(agent, _)| agent.clone())
    }

    /// Whether the shell's line editor (zle, readline…) owns the terminal: it turns canonical mode off,
    /// the kernel's line discipline keeps it on while rc files run. None when it can't be told.
    fn line_editor_active(&self) -> Option<bool> {
        #[cfg(unix)]
        {
            let fd = self.master.lock().as_raw_fd()?;
            let mut termios = std::mem::MaybeUninit::<libc::termios>::uninit();
            // SAFETY: `fd` is the pty master owned by `self.master`, alive for the duration of the call.
            if unsafe { libc::tcgetattr(fd, termios.as_mut_ptr()) } != 0 {
                return None;
            }
            // SAFETY: initialised by the successful `tcgetattr` above.
            let termios = unsafe { termios.assume_init() };
            Some(termios.c_lflag & libc::ICANON == 0)
        }
        #[cfg(not(unix))]
        {
            None
        }
    }

    /// Types `command` into the shell once it is ready for input (its line editor is waiting).
    /// Typed during the rc files, the terminal would echo it once and the prompt draw it again.
    fn type_when_ready(self: &Arc<Self>, command: String) {
        let weak = Arc::downgrade(self);
        let _ = std::thread::Builder::new().name("pty-startup".into()).spawn(move || {
            let started = Instant::now();
            loop {
                std::thread::sleep(SHELL_READY_POLL);
                let Some(session) = weak.upgrade() else { return };
                let ready = match session.line_editor_active() {
                    Some(editing) => editing,
                    // Without a way to tell (Windows), give the shell a moment.
                    None => started.elapsed() > Duration::from_millis(800),
                };
                if ready || started.elapsed() > SHELL_READY_TIMEOUT {
                    session.write(format!("{command}\r").as_bytes());
                    return;
                }
            }
        });
    }
}

impl Drop for TerminalSession {
    fn drop(&mut self) {
        let _ = self.child.lock().kill();
    }
}

#[cfg(target_os = "linux")]
fn process_cwd(pid: u32) -> Option<String> {
    std::fs::read_link(format!("/proc/{pid}/cwd")).ok().map(|p| p.to_string_lossy().into_owned())
}

#[cfg(target_os = "macos")]
fn process_cwd(pid: u32) -> Option<String> {
    let output =
        std::process::Command::new("lsof").args(["-a", "-p", &pid.to_string(), "-d", "cwd", "-Fn"]).output().ok()?;
    String::from_utf8_lossy(&output.stdout).lines().find_map(|l| l.strip_prefix('n').map(String::from))
}

#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn process_cwd(_pid: u32) -> Option<String> {
    None
}

#[cfg(target_os = "linux")]
fn process_name(pid: u32) -> Option<String> {
    std::fs::read_to_string(format!("/proc/{pid}/comm")).ok().map(|n| n.trim().to_string())
}

#[cfg(target_os = "macos")]
fn process_name(pid: u32) -> Option<String> {
    let output = std::process::Command::new("ps").args(["-o", "comm=", "-p", &pid.to_string()]).output().ok()?;
    let name = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let base = std::path::Path::new(&name).file_name()?.to_string_lossy().into_owned();
    (!base.is_empty()).then_some(base)
}

#[cfg(all(unix, not(any(target_os = "linux", target_os = "macos"))))]
fn process_name(_pid: u32) -> Option<String> {
    None
}
