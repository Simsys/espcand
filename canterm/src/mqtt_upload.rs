use std::time::{Duration, Instant};
use smol::{Timer, future::FutureExt, io::{AsyncReadExt,AsyncWriteExt}, net::TcpStream};
use crate::list_widget::ListWidgets;

pub fn is_password(line: &str) -> bool {
    let line = line.trim_start_matches('$');
    line == "mqtt,password" || line.starts_with("mqtt,password,")
}
pub fn redacted(line: &str) -> &str {
    let candidate = line.strip_prefix("TX,").unwrap_or(line);
    if is_password(candidate) {
        if line.starts_with("TX,") { "TX,$mqtt,password,<redacted>" } else { "$mqtt,password,<redacted>" }
    } else { line }
}

async fn step<const CAP: usize>(socket: &mut TcpStream, widgets: &mut ListWidgets<CAP>,
    command: &str, expected: &str) -> Result<(), String> {
    let wire = format!("{command}\n");
    widgets.log_event(&format!("TX,{command}")).map_err(|_| "Log error")?;
    socket.write_all(wire.as_bytes()).or(async {
        Timer::after(Duration::from_secs(3)).await;
        Err(std::io::Error::new(std::io::ErrorKind::TimedOut,"Upload timeout"))
    }).await.map_err(|_| "Upload send failed")?;
    widgets.sent(command);
    let deadline = Instant::now()+Duration::from_secs(3);
    let mut buffer = [0;4096];
    loop {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() { return Err("Upload acknowledgement timeout".into()); }
        let n = socket.read(&mut buffer).or(async {
            Timer::after(remaining).await;
            Err(std::io::Error::new(std::io::ErrorKind::TimedOut,"Upload timeout"))
        }).await.map_err(|_| "Upload acknowledgement timeout or disconnect")?;
        if n == 0 { return Err("Disconnected during upload".into()); }
        let events = widgets.receive(&buffer[..n]).map_err(|_| "Read error")?;
        if events.iter().any(|l| l == "$mqtt!,error" || l.starts_with("$err,")) { return Err("ESP rejected upload".into()); }
        if events.iter().any(|l| l == expected) { return Ok(()); }
    }
}

/// Each row is acknowledged by the ESP; it does not change the live list until commit.
pub async fn upload<const CAP: usize>(socket: &mut TcpStream, widgets: &mut ListWidgets<CAP>, rows: &[String], own_id: u16) -> Result<(), String> {
    step(socket,widgets,&format!("$mqtt-data,begin,{},{own_id:03X}",rows.len()),"$mqtt-data!,ready").await?;
    for (i,row) in rows.iter().enumerate() {
        step(socket,widgets,row,&format!("$mqtt-data!,staged,{}",i+1)).await?;
    }
    step(socket,widgets,"$mqtt-data,commit","$mqtt-data!,committed").await
        .map_err(|e| format!("{e}; commit status unknown, inspect mqtt-data?"))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn credential_redaction() {
        assert_eq!(redacted("TX,$mqtt,password,secret,123"),"TX,$mqtt,password,<redacted>");
        assert_eq!(redacted("$mqtt,password,secret"),"$mqtt,password,<redacted>");
        assert_eq!(redacted("$mqtt!,password_set,1"),"$mqtt!,password_set,1");
        assert!(is_password("mqtt,password,secret"));
    }
}
