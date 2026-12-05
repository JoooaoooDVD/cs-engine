//! Parsing the existing CS Launcher Plus `cs_launch` intent contract.
//!
//! This does not launch Sunrise or enable native mods. The caller must still
//! implement the Android bridge and validate the storage and installation state.
use serde::Deserialize;

#[derive(Clone, Default, Deserialize, PartialEq, Eq)]
#[serde(default)]
pub struct Launch {
    pub home: String,
    pub cache: String,
    pub game_home: String,
    pub resources: String,
    pub engine_data: String,
    pub session_file: String,
    pub offline_name: String,
    pub server: String,
    pub renderer: String,
    pub extra_arguments: Vec<String>,
    pub host_input: bool,
    pub render_scale: u32,
    pub skin: String,
    pub skin_model: String,
    pub cape: String,
}

#[derive(Debug, PartialEq, Eq)]
pub enum ParseError {
    InvalidJson,
    MissingHome,
    MissingGameHome,
}

impl Launch {
    /// Matches the existing CS host's required fields and optional defaults.
    /// Error values intentionally do not contain the session file or JSON.
    pub fn parse(json: &str) -> Result<Self, ParseError> {
        let launch: Self = serde_json::from_str(json).map_err(|_| ParseError::InvalidJson)?;
        if launch.home.is_empty() {
            return Err(ParseError::MissingHome);
        }
        if launch.game_home.is_empty() {
            return Err(ParseError::MissingGameHome);
        }
        Ok(launch)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minimal_launcher_payload_uses_host_defaults() {
        let l = Launch::parse(r#"{"home":"/data/user/0/app/files/engine","game_home":"/data/user/0/app/files/profile"}"#).unwrap();
        assert_eq!(l.home, "/data/user/0/app/files/engine");
        assert_eq!(l.game_home, "/data/user/0/app/files/profile");
        assert_eq!(l.resources, "");
        assert!(l.extra_arguments.is_empty());
        assert!(!l.host_input);
        assert_eq!(l.render_scale, 0);
    }

    #[test]
    fn full_launcher_payload_preserves_values() {
        let l = Launch::parse(r#"{
            "home":"/engine","cache":"/cache","game_home":"/profile",
            "resources":"/resources","engine_data":"/engine-data.zip",
            "session_file":"/session.json","offline_name":"Player",
            "server":"example.org:25565","renderer":"vulkan",
            "extra_arguments":["--render-distance","8"],"host_input":true,
            "render_scale":80,"skin":"/skin.png","skin_model":"slim","cape":"/cape.png",
            "future_field":true
        }"#).unwrap();
        assert_eq!(l.session_file, "/session.json");
        assert_eq!(l.renderer, "vulkan");
        assert_eq!(l.extra_arguments, ["--render-distance", "8"]);
        assert!(l.host_input);
        assert_eq!(l.render_scale, 80);
        assert_eq!(l.skin_model, "slim");
    }

    #[test]
    fn invalid_payloads_fail_without_echoing_secrets() {
        assert!(matches!(Launch::parse("not-json"), Err(ParseError::InvalidJson)));
        assert!(matches!(Launch::parse(r#"{"game_home":"/game"}"#), Err(ParseError::MissingHome)));
        assert!(matches!(Launch::parse(r#"{"home":"/engine"}"#), Err(ParseError::MissingGameHome)));
        assert!(matches!(Launch::parse(r#"{"home":"/engine","game_home":"/game","host_input":"true"}"#), Err(ParseError::InvalidJson)));
    }
}
