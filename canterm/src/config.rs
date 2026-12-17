use serde::{Deserialize, Serialize};
use std::collections::HashMap;

#[derive(Serialize, Deserialize, Debug)]
pub struct Config {
    pub ip: String,
    #[serde(default = "default_can_id")]
    pub own_can_id: u16,
    #[serde(default)]
    pub elster_tx: ElsterTxConfig,
    pub commands: HashMap<String, Command>,
}

#[derive(Serialize, Deserialize, Debug, Clone, Copy)]
#[serde(default)]
pub struct ElsterTxConfig {
    pub min_interval_ms: u64,
    pub response_timeout_ms: u64,
    pub busload_window_ms: u64,
    pub busload_limit_percent: u64,
    pub max_busload_wait_ms: u64,
    pub retries: u8,
    pub bitrate: u32,
}
impl Default for ElsterTxConfig {
    fn default() -> Self { Self { min_interval_ms:600,response_timeout_ms:2000,busload_window_ms:250,busload_limit_percent:11,max_busload_wait_ms:2000,retries:0,bitrate:20000 } }
}
impl ElsterTxConfig {
    pub fn valid(&self)->bool { (1..=60000).contains(&self.min_interval_ms) && (1..=60000).contains(&self.response_timeout_ms) && (10..=2500).contains(&self.busload_window_ms) && self.busload_window_ms%10==0 && (1..=100).contains(&self.busload_limit_percent) && self.max_busload_wait_ms<=60000 && self.retries<=3 && (1000..=1000000).contains(&self.bitrate) }
}

fn default_can_id() -> u16 { 0x680 }

#[derive(Serialize, Deserialize, Debug)]
pub struct Command {
    pub help: String,
    pub cmds: Vec<String>,
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;
    use toml::to_string;

    #[test]
    fn own_id_default() {
        let c: Config = toml::from_str("ip = \"localhost:1234\"\n[commands]\n").unwrap();
        assert_eq!(c.own_can_id, 0x680);
    }
    #[test]
    fn read_config() {
        let toml_str = fs::read_to_string("config.toml").expect("Failed to read config.toml file");
        let config: Result<Config, _> = toml::from_str(&toml_str);
        assert!(config.is_ok());
        //println!("{:#?}", config.unwrap());
    }

    #[test]
    fn write_config() {
        let mut cmds = Vec::<String>::new();
        cmds.push("cmd1".to_owned());
        cmds.push("cmd2".to_owned());
        let mut commands = HashMap::new();
        commands.insert(
            "test_cmd".to_owned(),
            Command {
                help: "help".to_owned(),
                cmds,
            },
        );
        let ip = "192.168.178.170:1234".to_owned();
        let config = Config { ip, commands, own_can_id: default_can_id(), elster_tx: ElsterTxConfig::default() };
        assert!(to_string(&config).is_ok());
    }
}
