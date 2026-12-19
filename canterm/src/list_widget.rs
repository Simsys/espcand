use crate::tecalor::Tecalor;
use ratatui::{
    Frame,
    layout::Rect,
    style::Stylize,
    widgets::{Block, List, ListItem},
};
use std::io::{self, Write};
use std::fs::File;
use std::collections::VecDeque;
use std::{
    path::Path,
};

#[derive(Debug)]
pub struct ListWidget<const CAP: usize> {
    content: VecDeque<String>,
    border_title: &'static str,
}

impl<const CAP: usize> ListWidget<CAP> {
    pub fn new(border_title: &'static str) -> Self {
        let content = VecDeque::<String>::with_capacity(CAP);
        Self {
            content,
            border_title,
        }
    }

    pub fn render(&mut self, frame: &mut Frame, area: &Rect, footer: Option<&str>, decode: impl Fn(&str) -> String) {
        let line_count = area.height.saturating_sub(2) as usize;
        let start_idx = if self.content.len() > line_count {
            self.content.len() - line_count
        } else {
            0
        };
        let content: Vec<ListItem> = self
            .content
            .range(start_idx..)
            .map(|s| {
                let mut item = ListItem::new(decode(s));
                if s.len() >= 3 {
                    if &s.as_bytes()[..3] == b"<= " {
                        item = item.green();
                    }
                    if &s.as_bytes()[..3] == b"=> " {
                        item = item.yellow();
                    }
                    if s.starts_with("$fts,") { item = item.green(); }
                    if &s.as_bytes()[..3] == b"$rf" {
                        item = item.blue();
                    }
                }
                if ["=> $err", "=> $txerr,", "=> $rxerr,", "=> $canerr,", "=> $canecc,", "=> $canstate,busoff,", "=> $canstate,passive,"].iter().any(|prefix| s.starts_with(*prefix)) {
                    item = item.red();
                }
                item
            })
            .collect();
        let mut block = Block::bordered().title(self.border_title);
        if let Some(footer) = footer { block = block.title_bottom(footer); }
        let content = List::new(content).block(block);
        frame.render_widget(content, *area);
    }

    pub fn add_item(&mut self, item: String) {
        if self.content.len() == CAP {
            let _ = self.content.pop_front();
        }
        self.content.push_back(item);
    }
}

#[derive(Debug)]
pub struct ListWidgets<const CAP: usize> {
    can_widget: ListWidget<CAP>,
    cmd_widget: ListWidget<CAP>,
    pending: Vec<u8>,
    log: Option<File>,
    capture: crate::capture::CaptureReceiver,
    pub tecalor: Tecalor,
    pub elster: crate::elster_table::ElsterTable,
    show_elster: bool,
    pub stats: crate::statistics::Statistics,
}

impl<const CAP: usize> Default for ListWidgets<CAP> {
    fn default() -> Self {
        Self {
            can_widget: ListWidget::new(" CAN Data Traffic "),
            cmd_widget: ListWidget::new(" Commands and Messages "),
            pending: Vec::new(),
            log: None,
            capture: Default::default(),
            tecalor: Tecalor::default(),
            elster: Default::default(),
            show_elster: true,
            stats: Default::default(),
        }
    }
}

impl<const CAP: usize> ListWidgets<CAP> {
    pub fn toggle_elster(&mut self) {
        self.show_elster = !self.show_elster;
    }

    fn traffic_display(elster: &crate::elster_table::ElsterTable, enabled: bool, line: &str) -> String {
        if enabled {
            if let Some(decoded) = elster.describe(line) {
                let prefix = if line.starts_with("$fts,") { "$fts" } else { "$rf" };
                return format!("{prefix} {decoded}");
            }
        }
        line.to_owned()
    }

    // Called after successful TCP submission, not after CAN acknowledgement.
    pub fn sent(&mut self, line: &str) {
        let line = crate::mqtt_upload::redacted(line.trim_end());
        self.cmd_widget.add_item(format!("<= {line}"));
        if line.starts_with("$fts,") {
            self.can_widget.add_item(line.to_owned());
        }
    }

    pub fn cmd(&mut self) -> &mut ListWidget<CAP> {
        &mut self.cmd_widget
    }

    pub fn render(&mut self, frame: &mut Frame, can_area: &Rect, cmd_area: &Rect) {
        let elster = &self.elster;
        let enabled = self.show_elster;
        self.can_widget.render(frame, can_area,
            Some(if enabled { " Elster Decoder " } else { " Raw " }),
            |line| Self::traffic_display(elster, enabled, line));
        self.cmd_widget.render(frame, cmd_area, None, str::to_owned);
    }
}

impl<const CAP: usize> ListWidgets<CAP> {
    pub fn start_log(&mut self, path: &Path) -> io::Result<()> {
        self.log = Some(std::fs::OpenOptions::new().create(true).append(true).open(path)?);
        Ok(())
    }

    pub fn stop_log(&mut self) {
        self.log = None;
    }

    pub fn reset_receive(&mut self) {
        self.pending.clear();
        if let Some(msg) = self.capture.interrupt("disconnected") {
            self.cmd_widget.add_item(msg);
        }
        self.tecalor.reset();
    }

    pub fn expire_capture(&mut self) {
        if let Some(msg) = self.capture.expire() {
            self.cmd_widget.add_item(msg);
        }
    }

    pub fn log_event(&mut self, line: &str) -> io::Result<()> {
        let line = crate::mqtt_upload::redacted(line);
        if let Some(log) = &mut self.log {
            let timestamp = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(io::Error::other)?;
            if let Err(err) = writeln!(log, "{}.{:03},{line}", timestamp.as_secs(), timestamp.subsec_millis()) {
                self.log = None;
                self.cmd_widget.add_item(format!("<Logging stopped: {err}>"));
            }
        }
        Ok(())
    }

    pub fn replay_line(&mut self, line: &str, stamp: f64) -> io::Result<()> {
        self.tecalor.advance_replay(stamp);
        if let Some(tx) = line.strip_prefix("TX,") {
            self.sent(tx);
        } else {
            let mut bytes = line.as_bytes().to_vec();
            bytes.push(b'\n');
            self.receive_at(&bytes, Some(stamp))?;
        }
        Ok(())
    }

    pub fn receive(&mut self, buf: &[u8]) -> io::Result<Vec<String>> {
        self.receive_at(buf, None)
    }

    fn receive_at(&mut self, buf: &[u8], stamp: Option<f64>) -> io::Result<Vec<String>> {
        let mut events = Vec::new();
        for &byte in buf {
            if byte != b'\n' {
                self.pending.push(byte);
                continue;
            }
            let line = String::from_utf8_lossy(&self.pending).into_owned();
            self.pending.clear();
            let line = crate::mqtt_upload::redacted(line.trim_end_matches('\r'));
            self.log_event(line)?;
            if stamp.is_none() {
                let (handled, message) = self.capture.receive(line);
                if let Some(message) = message { self.cmd_widget.add_item(message); }
                if handled { continue; }
            } else if line.starts_with("$cp,") {
                // Replaying a recording must not generate a new capture file.
                continue;
            }
            events.push(line.to_owned());
            if line.starts_with("$rf,") {
                let t = stamp.unwrap_or_else(|| std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs_f64());
                self.stats.observe(line, t);
                self.tecalor.receive(line);
                self.can_widget.add_item(line.to_owned());
            } else {
                let description = match line {
                    "$config!,current" => "Current configuration:",
                    "$config!,saved" => "Saved configuration (flash):",
                    "$config!,unchanged" => "Unsaved changes: NO",
                    "$config!,unsaved" => "Unsaved changes: YES",
                    "$config!,no_valid_saved_config" => "No valid saved configuration",
                    "$config!,flash_read_error" => "Flash read error; comparison unavailable",
                    "$config!,save_ok" => "Configuration saved and verified",
                    "$config!,end" => "End of configuration",
                    _ => line,
                };
                self.cmd_widget.add_item(format!("=> {description}"));
            }
        }
        Ok(events)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fragmented_and_combined_lines() {
        let mut widgets = ListWidgets::<300>::default();
        widgets.receive(b"$rf,480,").unwrap();
        assert!(widgets.can_widget.content.is_empty());
        widgets.receive(b"7,01020304050607\n$echo\n$rf,1").unwrap();
        assert_eq!(widgets.can_widget.content[0], "$rf,480,7,01020304050607");
        assert_eq!(widgets.cmd_widget.content[0], "=> $echo");
        widgets.receive(b"80,1,00\n").unwrap();
        assert_eq!(widgets.can_widget.content[1], "$rf,180,1,00");
    }

    #[test]
    fn traffic_modes_and_replay() {
        let mut widgets = ListWidgets::<300>::default();
        widgets.elster = crate::elster_table::ElsterTable::from_toml(include_str!("../elster.toml")).unwrap();
        assert!(widgets.show_elster);
        let tx = "$fts,680,7,6101fa00050000";
        widgets.sent(tx);
        widgets.sent("$config?");
        widgets.receive(b"$rf,301,7,d200fa000500d2\n").unwrap();
        assert_eq!(widgets.can_widget.content.len(), 2);
        assert!(ListWidgets::<300>::traffic_display(&widgets.elster, true, tx).contains("ESP>FEK"));
        widgets.toggle_elster();
        assert_eq!(ListWidgets::<300>::traffic_display(&widgets.elster, widgets.show_elster, tx), tx);
        widgets.replay_line(&format!("TX,{tx}"), 1.0).unwrap();
        assert_eq!(widgets.can_widget.content.len(), 3);
    }

    #[test]
    fn disconnect_discards_partial_line() {
        let mut widgets = ListWidgets::<300>::default();
        widgets.receive(b"$rf,480,").unwrap();
        widgets.reset_receive();
        widgets.receive(b"$echo\n").unwrap();
        assert!(widgets.can_widget.content.is_empty());
        assert_eq!(widgets.cmd_widget.content[0], "=> $echo");
    }
}
