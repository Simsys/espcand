mod config;
mod help;
mod input_widget;
mod interpret;
mod list_widget;
mod tecalor;
mod script;
mod elster_table;
mod replay;
mod scanner;
mod statistics;
mod poller;
mod writer;
mod datetime;
mod capture;
mod mqtt_upload;
use scanner::{Scanner, ScanCommand};
use replay::Replay;
use script::{Script, Step};
use std::time::Instant;

use std::time::Duration;

use color_eyre::Result;
use ratatui::{
    DefaultTerminal, Frame,
    crossterm::event::{self, Event, KeyCode, KeyEventKind, KeyModifiers, poll},
    layout::{Constraint, Layout},
};
use smol::{Timer, future::FutureExt, io::{AsyncReadExt, AsyncWriteExt}, net::TcpStream};

use config::Config;
use input_widget::InputWidget;
use interpret::interpret;
use list_widget::ListWidgets;

fn main() -> Result<()> {
    color_eyre::install()?;
    let mut app = App::new();
    app.widgets.tecalor = tecalor::Tecalor::from_toml(&std::fs::read_to_string("tecalor.toml")?)?;
    app.widgets.elster = elster_table::ElsterTable::from_toml(&std::fs::read_to_string("elster.toml")?)?;
    let terminal = ratatui::init();
    let app_result = app.run(terminal);
    ratatui::restore();
    app_result
}

#[derive(Debug)]
struct App {
    input_widget: InputWidget,
    widgets: ListWidgets<300>,

    should_exit: bool,
    input: String,
    script: Option<Script>,
    replay: Option<Replay>,
    offline: bool,
    scanner: Option<Scanner>,
    poller: poller::Poller,
    writer: Option<writer::Operation>,
    help: help::Help,
}

impl App {
    /// The duration between each tick.
    const TICK_RATE: Duration = Duration::from_millis(20);

    /// Create a new instance of the app.
    fn new() -> Self {
        Self {
            input_widget: InputWidget::new(),
            widgets: ListWidgets::default(),
            should_exit: false,
            input: String::new(),
            script: None,
            replay: None,
            offline: false,
            scanner: None,
            poller: poller::Poller::default(),
            writer: None,
            help: help::Help::default(),
        }
    }

    fn script_message(&mut self, message: &str) -> Result<()> {
        self.widgets.log_event(&format!("MARK,{message}"))?;
        self.widgets.cmd().add_item(format!("<Script: {message}>"));
        Ok(())
    }

    fn abort_script(&mut self, reason: &str) -> Result<()> {
        if self.script.take().is_some() { self.script_message(reason)?; }
        Ok(())
    }

    fn stop_write(&mut self, reason: &str) {
        if let Some(w)=self.writer.take() {
            let warning=if w.may_have_written() {"; write may have taken effect, check device"} else {"; no write sent"};
            self.widgets.cmd().add_item(format!("<{} aborted: {reason}{warning}>", w.label()));
        }
    }
    fn stop_scan(&mut self, reason: &str) {
        if let Some(s) = self.scanner.take() {
            self.widgets.cmd().add_item(format!("<{} {reason}: {} — {}>",s.label(),s.progress(),s.path));
        }
    }
    fn start_scan(&mut self, command: ScanCommand, source: u16) -> std::result::Result<(), String> {
        let s = command.start(&self.widgets.elster, source)?;
        self.widgets.cmd().add_item(format!("<{} started: {} — {}>", s.label(), s.progress(), s.path));
        self.scanner = Some(s);
        Ok(())
    }

    fn abort_scan(&mut self, reason: &str) -> Result<()> {
        self.stop_scan(reason);
        self.abort_script(&format!("Aborted: {reason}"))
    }

    fn get_input(&mut self) -> String {
        let r = self.input.clone();
        self.input.clear();
        r
    }

    /// Run the app until the user exits.
    fn run(mut self, mut terminal: DefaultTerminal) -> Result<()> {
        let toml_str =
            std::fs::read_to_string("config.toml").expect("Failed to read config.toml file");
        let config: Config = toml::from_str(&toml_str).expect("Failed to deserialize config.toml");
        if !corelib::elster::valid_unicast(config.own_can_id) { return Err(color_eyre::eyre::eyre!("Invalid own_can_id")); }
        self.widgets.elster.own_can_id = config.own_can_id;
        if !config.elster_tx.valid() {return Err(color_eyre::eyre::eyre!("Invalid elster_tx configuration"));}
        let mut tx_control=corelib::elster_tx::TxControl::default();
        let tx_epoch=Instant::now();

        smol::block_on(async {
            let mut stream = None;
            let mut retry_at = std::time::Instant::now();
            let mut buf = [0u8; 4096];
            self.widgets.cmd().add_item("<Connecting; replay,<file>[,<speed>] works offline>".to_owned());

            while !self.should_exit {
                if !self.offline && stream.is_none() && std::time::Instant::now() >= retry_at {
                    let result = TcpStream::connect(&config.ip).or(async {
                        Timer::after(Duration::from_secs(1)).await;
                        Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "Connect timeout"))
                    }).await;
                    if let Ok(new_stream) = result {
                        stream = Some(new_stream);
                        self.widgets.cmd().add_item("<Reconnected>".to_owned());
                    }
                    retry_at = std::time::Instant::now() + Duration::from_secs(1);
                }

                if let Some(socket) = stream.as_mut() {
                    let result = async { Some(socket.read(&mut buf).await) }
                        .or(async { Timer::after(Self::TICK_RATE).await; None }).await;
                    match result {
                        Some(Ok(0)) | Some(Err(_)) => {
                            stream = None;
                            self.abort_script("Aborted: disconnected")?;
                            self.stop_scan("disconnected");
                            self.poller.disconnect();
                            self.stop_write("disconnected");
                            self.widgets.log_event("INFO,Disconnected")?;
                            self.widgets.reset_receive();
                            self.widgets.cmd().add_item("<Disconnected>".to_owned());
                            retry_at = std::time::Instant::now() + Duration::from_secs(1);
                        }
                        Some(Ok(n)) => {
                            for line in self.widgets.receive(&buf[..n])? {
                                if let Some(raw)=line.strip_prefix("$rf,") {
                                    let mut fields=raw.split(',');
                                    if let (Some(_),Some(info))=(fields.next(),fields.next()) {
                                        if let Ok(info)=u8::from_str_radix(info,16) {tx_control.observe(tx_epoch.elapsed().as_millis() as u64,if info & 0x40 != 0 {0} else {info & 0x0f},info & 0x80 != 0);}
                                    }
                                }
                                // The active scanner owns its retryable TX errors.
                                // All other operations keep the existing fatal-error policy.
                                if self.scanner.as_mut().is_some_and(|s|s.receive(&line)) { continue; }
                                self.poller.receive(&line);
                                if let Some(w)=self.writer.as_mut() {w.receive(&line);}
                                if line.starts_with("$txerr,") || line.starts_with("$err,") || line.starts_with("$canstate,busoff,") {
                                    self.abort_script(&format!("Aborted: {line}"))?;
                                    self.stop_scan(&line);
                                    self.stop_write(&line);
                                    self.poller.disconnect();
                                } else if let Some(id) = line.strip_prefix("$txok,").and_then(|s| u32::from_str_radix(s, 16).ok()) {
                                    if let Some(script) = self.script.as_mut() {
                                        if script.awaiting.is_some_and(|(expected, _)| expected == id) { script.awaiting = None; }
                                    }
                                }
                            }
                        },
                        None => {}
                    }
                } else {
                    Timer::after(Self::TICK_RATE).await;
                }

                self.widgets.expire_capture();
                self.handle_events()?;
                let mut input = self.get_input();
                let manual_input = !input.is_empty();
                if self.should_exit {
                    self.stop_scan("exited");
                    self.stop_write("exited");
                    self.abort_script("Aborted: exited")?;
                    break;
                }
                if self.script.is_some() && !input.is_empty() {
                    self.widgets.cmd().add_item("<Manual commands disabled during script; F7 aborts>".into());
                    input.clear();
                } else if self.scanner.is_some() && !input.is_empty() {
                    self.widgets.cmd().add_item("<Commands disabled during scan; F7 stops>".into());
                    input.clear();
                } else if self.writer.is_some() && !input.is_empty() {
                    self.widgets.cmd().add_item("<Write/Datetime running; F7 aborts>".into()); input.clear();
                } else if input == "mqtt,upload" {
                    if self.offline || stream.is_none() || self.poller.enabled || self.poller.pending() {
                        self.widgets.cmd().add_item("<MQTT upload requires idle live connection and poll,stop>".into());
                    } else {
                        // Reload from disk, so edits to tecalor.toml need no CANterm restart.
                        let rows = std::fs::read_to_string("tecalor.toml").map_err(|_| "Cannot read tecalor.toml".to_owned())
                            .and_then(|text| tecalor::Tecalor::from_toml(&text).map_err(|e| e.to_string()))
                            .and_then(|t| t.mqtt_rows(config.own_can_id));
                        match rows {
                            Ok(rows) => {
                                self.widgets.cmd().add_item(format!("<MQTT upload: {} points>", rows.len()));
                                terminal.draw(|frame| self.render(frame))?;
                                match mqtt_upload::upload(stream.as_mut().unwrap(), &mut self.widgets, &rows, config.own_can_id).await {
                                    Ok(()) => self.widgets.cmd().add_item(format!("<MQTT upload complete: {} points; save to persist>",rows.len())),
                                    Err(e) => {
                                        self.widgets.cmd().add_item(format!("<MQTT upload aborted: {e}>"));
                                        // Disconnect resets the ESP's staging buffer even if a reply was lost.
                                        stream = None;
                                        self.widgets.reset_receive();
                                        retry_at = Instant::now()+Duration::from_secs(1);
                                    }
                                }
                            }
                            Err(e) => self.widgets.cmd().add_item(format!("<MQTT upload rejected: {e}>")),
                        }
                    }
                    input.clear();
                } else if datetime::is_command(&input) {
                    if self.offline || stream.is_none() || self.poller.enabled || self.poller.pending() {
                        self.widgets.cmd().add_item("<Datetime requires idle live connection and poll,stop>".into());
                    } else {
                        match datetime::Clock::new(&input, config.own_can_id) {
                            Ok(clock) => {
                                self.writer = Some(writer::Operation::Clock(clock));
                                self.widgets.cmd().add_item("<Datetime started>".into());
                            }
                            Err(e) => self.widgets.cmd().add_item(format!("<Datetime rejected: {e}>")),
                        }
                    }
                    input.clear();
                } else if let Some(spec)=input.strip_prefix("write,") {
                    if self.offline || stream.is_none() || self.scanner.is_some() || self.script.is_some() || self.poller.enabled || self.poller.pending() {
                        self.widgets.cmd().add_item("<Write requires idle live connection and poll,stop>".into());
                    } else {
                        let result = spec.rsplit_once(',').ok_or_else(|| "Use write,<name>,<value>".to_owned())
                            .and_then(|(name, v)| self.widgets.tecalor.write_spec(name.trim(), v.trim(), config.own_can_id));
                        match result {
                            Ok((r,i,v))=>{self.writer=Some(writer::Operation::Parameter(writer::Writer::new(config.own_can_id,r,i,v))); self.widgets.cmd().add_item(format!("<Write started: {r:03X}/{i:04X} = {v:04X}>"));}
                            Err(e)=>self.widgets.cmd().add_item(format!("<Write rejected: {e}>")),
                        }
                    }
                    input.clear();
                } else if input == "poll,start" || input == "poll,stop" || input == "poll?" {
                    if input == "poll,start" {
                        if self.offline || stream.is_none() { self.widgets.cmd().add_item("<Poll requires live connection>".into()); }
                        else { self.poller.enabled=true; }
                    } else if input == "poll,stop" { self.poller.stop(); }
                    self.widgets.cmd().add_item(self.poller.status());
                    input.clear();
                } else if self.poller.pending() && !input.is_empty() {
                    self.widgets.cmd().add_item("<Poll request pending; retry command after completion>".into());
                    input.clear();
                } else if input == "stats,clear" {
                    self.widgets.stats.clear();
                    self.widgets.cmd().add_item("<Statistics cleared>".into());
                    input.clear();
                } else if let Some(path) = input.strip_prefix("stats,save,") {
                    let message = match self.widgets.stats.save(std::path::Path::new(path.trim()), &self.widgets.elster) { Ok(()) => format!("<Statistics saved: {}>",path.trim()), Err(e) => format!("<Statistics error: {e}>") };
                    self.widgets.cmd().add_item(message);
                    input.clear();
                } else if let Some(command) = ScanCommand::parse(&input) {
                    if self.offline || stream.is_none() || self.poller.enabled || self.poller.pending() {
                        self.widgets.cmd().add_item("<Scan/Discovery requires idle live connection and poll,stop>".into());
                    } else if let Err(e) = self.start_scan(command, config.own_can_id) {
                        self.widgets.cmd().add_item(format!("<Scan/Discovery error: {e}>"));
                    }
                    input.clear();
                } else if let Some(spec) = input.strip_prefix("replay,") {
                    let (path, speed) = match spec.rsplit_once(',') {
                        Some((path, speed)) => (path, speed.trim().parse::<f64>()),
                        None => (spec, Ok(1.0)),
                    };
                    let result = speed.map_err(|e| e.to_string()).and_then(|speed| {
                        std::fs::read_to_string(path.trim()).map_err(|e| e.to_string())
                            .and_then(|text| Replay::parse(&text, speed))
                    });
                    match result {
                        Ok(replay) => {
                            self.abort_script("Aborted: replay started")?;
                            stream = None;
                            self.offline = true;
                            self.widgets.stats.clear();
                            self.widgets.stop_log();
                            self.widgets.reset_receive();
                            self.widgets.cmd().add_item(format!("<Replay: {} ({} records); offline>", path.trim(), replay.total));
                            self.replay = Some(replay);
                        }
                        Err(e) => self.widgets.cmd().add_item(format!("<Replay error: {e}>")),
                    }
                    input.clear();
                } else if self.offline {
                    if input == "live" && self.replay.is_none() {
                        self.offline = false;
                        self.widgets.stats.clear();
                        self.widgets.reset_receive();
                        retry_at = Instant::now();
                    } else if !input.is_empty() {
                        self.widgets.cmd().add_item("<Offline: replay,<file>[,<speed>] / F6 pause / F7 stop / live reconnects after stop>".into());
                    }
                    input.clear();
                } else if let Some(path) = input.strip_prefix("script,") {
                    if stream.is_none() || self.poller.enabled || self.poller.pending() {
                        self.widgets.cmd().add_item("<Script requires idle live connection and poll,stop>".into());
                    } else {
                        match std::fs::read_to_string(path.trim()).map_err(|e| e.to_string()).and_then(|s| Script::parse(&s)) {
                            Ok(script) => { self.script = Some(script); self.script_message(&format!("Started: {}", path.trim()))?; }
                            Err(e) => self.widgets.cmd().add_item(format!("<Script error: {e}>")),
                        }
                    }
                    input.clear();
                }
                if self.script.as_ref().is_some_and(|s| s.awaiting.is_some_and(|(_, deadline)| Instant::now() >= deadline)) {
                    self.abort_script("Aborted: TX confirmation timeout")?;
                }
                let mut scripted = false;
                if let Some(s) = self.script.as_mut() {
                    if s.ready(Instant::now(), self.scanner.is_some()) {
                        match s.steps.pop_front() {
                            Some(Step::Send(cmd)) => { input = cmd; scripted = true; }
                            Some(Step::Scan(command)) => {
                                if stream.is_none() || self.offline || self.poller.enabled || self.poller.pending() {
                                    self.abort_script("Aborted: scan requires idle live connection and poll,stop")?;
                                } else if let Err(e) = self.start_scan(command, config.own_can_id) {
                                    self.abort_script(&format!("Aborted: scan/discovery start failed: {e}"))?;
                                } else {
                                    let scan = self.scanner.as_ref().unwrap();
                                    self.widgets.log_event(&format!("MARK,{} started: {}", scan.label(), scan.path))?;
                                }
                            }
                            Some(Step::Wait(d)) => s.until = Instant::now() + d,
                            Some(Step::Mark(m)) => self.script_message(&m)?,
                            Some(Step::Pause(m)) => { s.paused = true; self.script_message(&format!("Paused: {m} (F6 resumes)"))?; }
                            None => self.abort_script("Finished")?,
                        }
                    }
                }
                if input == "log,stop" {
                    self.widgets.stop_log();
                    self.widgets.cmd().add_item("<Logging stopped>".to_owned());
                } else if let Some(path) = input.strip_prefix("log,start,") {
                    let message = if path.trim().is_empty() {
                        "<Usage: log,start,<file> / log,stop>".to_owned()
                    } else { match self.widgets.start_log(std::path::Path::new(path.trim())) {
                        Ok(()) => format!("<Logging to {}>", path.trim()),
                        Err(err) => format!("<Logging error: {err}>"),
                    }};
                    self.widgets.cmd().add_item(message);
                } else if input == "log" || input.starts_with("log,") || input.starts_with("log ") {
                    self.widgets.cmd().add_item("<Usage: log,start,<file> / log,stop>".to_owned());
                } else {
                    if input == "help" {
                        self.widgets.cmd().add_item("F1: full command reference / configured macros:".to_owned());
                    }
                    let commands = interpret(input, &config);
                    if scripted && commands.len() != 1 {
                        self.abort_script("Aborted: script commands must expand to exactly one command")?;
                        continue;
                    }
                    for (send_to_stream, cmd) in commands {
                        if send_to_stream {
                            if self.poller.enabled && !scripted {
                                self.widgets.cmd().add_item("<Stop polling before manual send>".into());
                                continue;
                            }
                            if let Some(socket) = stream.as_mut() {
                                self.widgets.log_event(&format!("TX,{}", cmd.trim_end()))?;
                                let result = socket.write_all(cmd.as_bytes()).or(async {
                                    Timer::after(Duration::from_secs(1)).await;
                                    Err(std::io::Error::new(std::io::ErrorKind::TimedOut, "Write timeout"))
                                }).await;
                                if let Err(err) = result {
                                    stream = None;
                                    self.abort_script("Aborted: write failed")?;
                                    self.poller.disconnect();
                                    self.widgets.log_event(&format!("INFO,Write failed: {err}"))?;
                                    self.widgets.reset_receive();
                                    retry_at = std::time::Instant::now() + Duration::from_secs(1);
                                    self.widgets.cmd().add_item(format!("<Disconnected: {err}>"));
                                } else {
                                    self.widgets.sent(&cmd);
                                    if scripted {
                                        if let Some(id) = cmd.strip_prefix("$fts,").and_then(|s| s.split(',').next()).and_then(|s| u32::from_str_radix(s, 16).ok()) {
                                            if let Some(s) = self.script.as_mut() { s.awaiting = Some((id, Instant::now() + Duration::from_secs(3))); }
                                        }
                                    }
                                }
                            } else {
                                self.widgets.cmd().add_item("<Not connected; command not sent>".to_owned());
                            }
                        } else {
                            self.widgets.cmd().add_item(cmd);
                        }
                    }
                }
                if self.scanner.is_none() && !self.poller.enabled && self.writer.is_none() {tx_control.cancel_wait();}
                if let Some(w)=self.writer.as_mut() {
                    match w.tick(Instant::now(),&mut tx_control,tx_epoch.elapsed().as_millis() as u64,config.elster_tx) {
                        Ok((Some(cmd),_))=>{
                            self.widgets.log_event(&format!("TX,{}",cmd.trim_end()))?;
                            if let Some(socket)=stream.as_mut() {
                                let result=socket.write_all(cmd.as_bytes()).or(async {
                                    Timer::after(Duration::from_secs(1)).await;
                                    Err(std::io::Error::new(std::io::ErrorKind::TimedOut,"Write timeout"))
                                }).await;
                                if result.is_err() {stream=None; self.stop_write("transport failure"); self.widgets.reset_receive(); retry_at=Instant::now()+Duration::from_secs(1);}
                                else {self.widgets.sent(&cmd);}
                            } else {self.stop_write("disconnected");}
                        }
                        Ok((None,Some(message)))=>{let label=w.label(); self.writer=None; self.widgets.cmd().add_item(format!("<{label}: {message}>"));}
                        Ok((None,None))=>{},
                        Err(e)=>self.stop_write(&e),
                    }
                }
                if self.scanner.is_none() && self.writer.is_none() {
                    let allow=stream.is_some() && !self.offline && self.script.is_none() && !manual_input;
                    match self.poller.tick(Instant::now(), &mut self.widgets.tecalor, &mut tx_control, tx_epoch.elapsed().as_millis() as u64, config.elster_tx, config.own_can_id, allow) {
                        Ok(Some(cmd)) => {
                            self.widgets.log_event(&format!("TX,{}",cmd.trim_end()))?;
                            if let Some(socket)=stream.as_mut() {
                                let result=socket.write_all(cmd.as_bytes()).or(async {
                                    Timer::after(Duration::from_secs(1)).await;
                                    Err(std::io::Error::new(std::io::ErrorKind::TimedOut,"Write timeout"))
                                }).await;
                                if result.is_err() { stream=None; self.poller.disconnect(); self.widgets.reset_receive(); retry_at=Instant::now()+Duration::from_secs(1); }
                                else { self.widgets.sent(&cmd); }
                            }
                        }
                        Ok(None) => {},
                        Err(e) => self.widgets.cmd().add_item(format!("<{e}>")),
                    }
                }
                if let Some(s) = self.scanner.as_mut() {
                    let result = s.tick(Instant::now(), &self.widgets.elster, &mut tx_control, tx_epoch.elapsed().as_millis() as u64, config.elster_tx);
                    for message in s.take_messages() { self.widgets.cmd().add_item(message); }
                    match result {
                        Ok(Some(cmd)) => {
                            self.widgets.log_event(&format!("TX,{}",cmd.trim_end()))?;
                            if let Some(socket) = stream.as_mut() {
                                let result = socket.write_all(cmd.as_bytes()).or(async {
                                    Timer::after(Duration::from_secs(1)).await;
                                    Err(std::io::Error::new(std::io::ErrorKind::TimedOut,"Write timeout"))
                                }).await;
                                if result.is_err() { stream=None; self.abort_scan("write failed")?; self.widgets.reset_receive(); retry_at=Instant::now()+Duration::from_secs(1); }
                                else { self.widgets.sent(&cmd); }
                            } else { self.abort_scan("disconnected")?; }
                        }
                        Ok(None) => {
                            if s.finished() {
                                let message = format!("{} finished: {} — {}", s.label(), s.progress(), s.path);
                                self.stop_scan("finished");
                                if self.script.is_some() { self.widgets.log_event(&format!("MARK,{message}"))?; }
                            }
                        }
                        Err(e) => self.abort_scan(&e)?,
                    }
                }
                if let Some(r) = self.replay.as_mut() {
                    for _ in 0..512 {
                        let Some((stamp, line)) = r.next_due() else { break; };
                        self.widgets.replay_line(&line, stamp)?;
                    }
                    if r.remaining() == 0 {
                        self.replay = None;
                        self.widgets.cmd().add_item("<Replay finished; offline. Type live to reconnect>".into());
                    }
                }
                terminal.draw(|frame| self.render(frame))?;
            }
            Ok(())
        })
    }

    /// Handle events from the terminal.
    fn handle_events(&mut self) -> Result<()> {
        if poll(Duration::from_micros(1))? {
            if let Event::Key(key) = event::read()? {
                if key.kind == KeyEventKind::Press {
                    self.should_exit = false;
                    if key.code == KeyCode::F(1) { self.widgets.stats.open=false; self.help.toggle(); return Ok(()); }
                    if key.code == KeyCode::F(9) { self.help.open=false; self.widgets.stats.open=!self.widgets.stats.open; return Ok(()); }
                    if self.widgets.stats.open && !matches!(key.code, KeyCode::F(6) | KeyCode::F(7)) {
                        if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) { self.should_exit=true; } else { self.widgets.stats.key(key.code); }
                        return Ok(());
                    }
                    if self.help.open && !matches!(key.code, KeyCode::F(6) | KeyCode::F(7)) {
                        if key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL) { self.should_exit = true; }
                        else { self.help.key(key.code); }
                        return Ok(());
                    }
                    match key.code {
                        KeyCode::F(8) => self.widgets.toggle_elster(),
                        KeyCode::F(6) => {
                            if let Some(s) = self.scanner.as_mut() {
                                s.paused = !s.paused;
                                // A final pending read can complete while paused. Keep the
                                // script paused too, so no subsequent step starts until F6.
                                if let Some(script) = self.script.as_mut() { script.paused = s.paused; }
                                self.widgets.cmd().add_item(format!("<{} {}: {}>",s.label(),if s.paused {"paused"} else {"resumed"},s.progress()));
                            } else if let Some(r) = self.replay.as_mut() {
                                let paused = r.toggle_pause();
                                self.widgets.cmd().add_item(format!("<Replay {}>", if paused { "paused" } else { "resumed" }));
                            } else if let Some(s) = self.script.as_mut() {
                                s.paused = !s.paused;
                                let message = if s.paused { "Paused" } else { "Resumed" };
                                self.script_message(message)?;
                            }
                        }
                        KeyCode::F(7) => {
                            if self.writer.is_some() { self.stop_write("user abort"); } else if self.scanner.is_some() { self.abort_scan("user abort")?; } else if self.replay.take().is_some() {
                                self.widgets.cmd().add_item("<Replay stopped; offline>".into());
                            } else { self.abort_script("Aborted by user")?; self.poller.stop(); }
                        },
                        KeyCode::Enter => self.input = self.input_widget.get_message(),
                        KeyCode::Char('c') => {
                            if key.modifiers == KeyModifiers::CONTROL {
                                self.should_exit = true;
                            } else {
                                self.input_widget.handle_key_input(key.code);
                            }
                        }
                        _ => self.input_widget.handle_key_input(key.code),
                    };
                }
            }
        }
        Ok(())
    }

    fn render(&mut self, frame: &mut Frame) {
        if self.help.open { self.help.render(frame); return; }
        if self.widgets.stats.open { self.widgets.stats.render(frame, &self.widgets.elster); return; }
        let outer = Layout::vertical([Constraint::Fill(2), Constraint::Fill(1), Constraint::Length(3)]).split(frame.area());
        let top = Layout::horizontal([Constraint::Percentage(50), Constraint::Percentage(50)]).split(outer[0]);
        let can_rf_area = top[0];
        let command_area = outer[1];
        let input_area = outer[2];
        self.widgets.tecalor.render(frame, top[1]);

        self.input_widget.render(frame, &input_area);
        self.widgets.render(frame, &can_rf_area, &command_area);
    }
}
