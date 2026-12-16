use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};
use ratatui::{Frame, layout::{Constraint, Layout}, style::{Color, Modifier, Style}, text::{Line, Span}, widgets::{Block, Clear, Paragraph}};
use unicode_width::UnicodeWidthStr;

const HELP: &str = include_str!("../../doc/CANTERM-Befehlsreferenz.md");

#[derive(Debug, Default)]
pub struct Help {
    pub open: bool,
    scroll: usize,
    max_scroll: usize,
    page: usize,
}

impl Help {
    pub fn toggle(&mut self) { self.open = !self.open; }
    pub fn key(&mut self, key: ratatui::crossterm::event::KeyCode) {
        use ratatui::crossterm::event::KeyCode::*;
        self.scroll = match key {
            Esc => { self.open = false; self.scroll }
            Up => self.scroll.saturating_sub(1),
            Down => self.scroll.saturating_add(1),
            PageUp => self.scroll.saturating_sub(self.page.max(1)),
            PageDown => self.scroll.saturating_add(self.page.max(1)),
            Home => 0,
            End => self.max_scroll,
            _ => self.scroll,
        }.min(self.max_scroll);
    }
    pub fn render(&mut self, frame: &mut Frame) {
        let area = frame.area();
        frame.render_widget(Clear, area);
        let block = Block::bordered().title(" CANterm – Hilfe (F1 / Esc) ");
        let inner = block.inner(area);
        frame.render_widget(block, area);
        if inner.width == 0 || inner.height < 2 { return; }
        let areas = Layout::vertical([Constraint::Fill(1), Constraint::Length(1)]).split(inner);
        let lines = markdown(HELP, areas[0].width as usize);
        self.page = areas[0].height as usize;
        self.max_scroll = lines.len().saturating_sub(self.page);
        self.scroll = self.scroll.min(self.max_scroll);
        frame.render_widget(Paragraph::new(lines.into_iter().skip(self.scroll).take(self.page).collect::<Vec<_>>()), areas[0]);
        frame.render_widget(Paragraph::new(format!("↑↓ PgUp/PgDn Home/End · {}/{} · F1/Esc", self.scroll + 1, self.max_scroll + 1)).style(Style::default().fg(Color::Gray)), areas[1]);
    }
}

// Wrap styled spans by terminal cell width, preserving code and emphasis.
fn wrap(spans: Vec<Span<'static>>, width: usize) -> Vec<Line<'static>> {
    let width = width.max(1);
    let mut lines = Vec::new();
    let mut row = Vec::new();
    let mut used = 0;
    for span in spans {
        for part in span.content.split_inclusive(char::is_whitespace) {
            let n = part.width();
            if used > 0 && used + n > width {
                lines.push(Line::from(std::mem::take(&mut row))); used = 0;
            }
            for ch in part.chars() {
                if ch == '\n' { lines.push(Line::from(std::mem::take(&mut row))); used = 0; continue; }
                let s = ch.to_string(); let n = s.width();
                if used > 0 && used + n > width { lines.push(Line::from(std::mem::take(&mut row))); used = 0; }
                row.push(Span::styled(s, span.style)); used += n;
            }
        }
    }
    lines.push(Line::from(row));
    lines
}

fn markdown(source: &str, width: usize) -> Vec<Line<'static>> {
    let mut out = Vec::new();
    let mut spans = Vec::new();
    let mut heading = false;
    let mut code = false;
    let mut strong = false;
    let mut emphasis = false;
    let mut table = false;
    let mut header = false;
    let mut cells: Vec<Vec<Span<'static>>> = Vec::new();
    let mut rows: Vec<Vec<Vec<Span<'static>>>> = Vec::new();
    let flush = |out: &mut Vec<Line<'static>>, spans: &mut Vec<Span<'static>>| {
        if !spans.is_empty() { out.extend(wrap(std::mem::take(spans), width)); }
    };
    for event in Parser::new_ext(source, Options::ENABLE_TABLES) {
        match event {
            Event::Start(Tag::Heading { .. }) => { flush(&mut out, &mut spans); heading = true; }
            Event::End(TagEnd::Heading(_)) => { flush(&mut out, &mut spans); heading = false; out.push(Line::default()); }
            Event::Start(Tag::CodeBlock(_)) => { flush(&mut out, &mut spans); code = true; }
            Event::End(TagEnd::CodeBlock) => { flush(&mut out, &mut spans); code = false; out.push(Line::default()); }
            Event::Start(Tag::Strong) => strong = true,
            Event::End(TagEnd::Strong) => strong = false,
            Event::Start(Tag::Emphasis) => emphasis = true,
            Event::End(TagEnd::Emphasis) => emphasis = false,
            Event::Start(Tag::Item) => spans.push(Span::raw("• ")),
            Event::End(TagEnd::Item) | Event::End(TagEnd::Paragraph) => { flush(&mut out, &mut spans); out.push(Line::default()); }
            Event::Start(Tag::Table(_)) => { flush(&mut out, &mut spans); table = true; rows.clear(); }
            Event::Start(Tag::TableHead) => header = true,
            Event::End(TagEnd::TableHead) => { rows.push(std::mem::take(&mut cells)); header = false; }
            Event::End(TagEnd::TableRow) => rows.push(std::mem::take(&mut cells)),
            Event::End(TagEnd::TableCell) => cells.push(std::mem::take(&mut spans)),
            Event::End(TagEnd::Table) => {
                render_table(&mut out, &rows, width); table = false; out.push(Line::default());
            }
            Event::Code(text) => spans.push(Span::styled(text.to_string(), Style::default().fg(Color::Yellow))),
            Event::Text(text) => {
                let mut style = Style::default();
                if heading { style = style.fg(Color::Cyan).add_modifier(Modifier::BOLD); }
                if code { style = style.fg(Color::Yellow); }
                if strong || header { style = style.add_modifier(Modifier::BOLD); }
                if emphasis { style = style.add_modifier(Modifier::ITALIC); }
                spans.push(Span::styled(text.to_string(), style));
            }
            Event::SoftBreak => spans.push(Span::raw(" ")),
            Event::HardBreak => { if table { spans.push(Span::raw(" ")); } else { flush(&mut out, &mut spans); } }
            Event::Rule => { flush(&mut out, &mut spans); out.push(Line::raw("─".repeat(width))); }
            _ => {}
        }
    }
    flush(&mut out, &mut spans);
    out
}

fn render_table(out: &mut Vec<Line<'static>>, rows: &[Vec<Vec<Span<'static>>>], width: usize) {
    let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
    if cols == 0 { return; }
    if width < cols * 8 + (cols - 1) * 3 {
        for row in rows { for cell in row { out.extend(wrap(cell.clone(), width)); } out.push(Line::default()); }
        return;
    }
    let available = width - (cols - 1) * 3;
    let mut widths = vec![available / cols; cols];
    if cols == 2 {
        let preferred = rows.iter().filter_map(|r| r.first()).map(|c| c.iter().map(|s| s.content.width()).sum::<usize>()).max().unwrap_or(8);
        widths[0] = preferred.clamp(8, available / 2); widths[1] = available - widths[0];
    } else { widths[cols - 1] += available % cols; }
    for (index, row) in rows.iter().enumerate() {
        let wrapped: Vec<_> = (0..cols).map(|i| wrap(row.get(i).cloned().unwrap_or_default(), widths[i])).collect();
        let height = wrapped.iter().map(Vec::len).max().unwrap_or(0);
        for y in 0..height {
            let mut line = Vec::new();
            for i in 0..cols {
                if i > 0 { line.push(Span::styled(" │ ", Style::default().fg(Color::DarkGray))); }
                let cell = wrapped[i].get(y);
                let used = cell.map(|l| l.width()).unwrap_or(0);
                if let Some(cell) = cell { line.extend(cell.spans.clone()); }
                if i + 1 < cols { line.push(Span::raw(" ".repeat(widths[i].saturating_sub(used)))); }
            }
            out.push(Line::from(line));
        }
        if index == 0 { out.push(Line::styled("─".repeat(width), Style::default().fg(Color::DarkGray))); }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn help_wraps_tables_and_unicode() {
        let lines = markdown("# Hilfe\n\n| Befehl | Wirkung |\n|---|---|\n| `save` | Ändert die Konfiguration |\n", 24);
        assert!(lines.iter().all(|l| l.width() <= 24));
        assert!(lines.iter().any(|l| l.to_string().contains("save")));
    }
    #[test]
    fn help_navigation_clamps() {
        use ratatui::crossterm::event::KeyCode;
        let mut h = Help { open: true, max_scroll: 10, page: 4, ..Default::default() };
        h.key(KeyCode::End); assert_eq!(h.scroll, 10);
        h.key(KeyCode::PageUp); assert_eq!(h.scroll, 6);
        h.key(KeyCode::Home); assert_eq!(h.scroll, 0);
        h.key(KeyCode::Esc); assert!(!h.open);
    }
}
