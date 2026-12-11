mod config;
mod input_widget;
mod interpret;
mod list_widget;
mod tecalor;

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
        }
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
        let config: Config = toml::from_str(&toml_str).expect("Failed to deserialize Cargo.toml");

        smol::block_on(async {
            let mut stream = Some(TcpStream::connect(&config.ip).await?);
            let mut retry_at = std::time::Instant::now();
            let mut buf = [0u8; 4096];
            self.widgets.cmd().add_item("<Connected>".to_owned());

            while !self.should_exit {
                if stream.is_none() && std::time::Instant::now() >= retry_at {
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
                            self.widgets.reset_receive();
                            self.widgets.cmd().add_item("<Disconnected>".to_owned());
                            retry_at = std::time::Instant::now() + Duration::from_secs(1);
                        }
                        Some(Ok(n)) => self.widgets.receive(&buf[..n])?,
                        None => {}
                    }
                } else {
                    Timer::after(Self::TICK_RATE).await;
                }

                self.handle_events()?;
                let input = self.get_input();
                if input == "log stop" {
                    self.widgets.stop_log();
                    self.widgets.cmd().add_item("<Logging stopped>".to_owned());
                } else if let Some(path) = input.strip_prefix("log start ") {
                    let message = match self.widgets.start_log(std::path::Path::new(path.trim())) {
                        Ok(()) => format!("<Logging to {}>", path.trim()),
                        Err(err) => format!("<Logging error: {err}>"),
                    };
                    self.widgets.cmd().add_item(message);
                } else {
                    if input == "help" {
                        self.widgets.cmd().add_item("log start <file> / log stop".to_owned());
                    }
                    for (send_to_stream, cmd) in interpret(input, &config) {
                        if send_to_stream {
                            if let Some(socket) = stream.as_mut() {
                                if let Err(err) = socket.write_all(cmd.as_bytes()).await {
                                    stream = None;
                                    self.widgets.reset_receive();
                                    retry_at = std::time::Instant::now() + Duration::from_secs(1);
                                    self.widgets.cmd().add_item(format!("<Disconnected: {err}>"));
                                } else {
                                    self.widgets.cmd().add_item(format!("<= {}", cmd.as_str()));
                                }
                            } else {
                                self.widgets.cmd().add_item("<Not connected; command not sent>".to_owned());
                            }
                        } else {
                            self.widgets.cmd().add_item(cmd);
                        }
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
                    match key.code {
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
