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

    /// Build the Sunrise argument vector only for the subset we can honour.
    /// Never pass through shell quoting, and never silently drop CS host input,
    /// display overrides or appearances that are not wired yet.
    pub fn sunrise_arguments(&self) -> Result<Vec<String>, &'static str> {
        use std::path::Path;
        for (label, value) in [("home", &self.home), ("game_home", &self.game_home), ("resources", &self.resources)] {
            if value.is_empty() || !Path::new(value).is_absolute() {
                return Err(match label {
                    "home" => "home must be an absolute path",
                    "game_home" => "game_home must be an absolute path",
                    _ => "Sunrise resources must be an explicit absolute path",
                });
            }
        }
        if self.host_input { return Err("CS host input is not implemented"); }
        if self.render_scale != 0 || !self.renderer.is_empty() { return Err("CS display overrides are not implemented"); }
        if !self.skin.is_empty() || !self.skin_model.is_empty() || !self.cape.is_empty() {
            return Err("CS appearance overrides are not implemented");
        }
        if !self.session_file.is_empty() && !Path::new(&self.session_file).is_absolute() {
            return Err("session_file must be an absolute path");
        }
        // These options determine identity, storage or whether startup occurs.
        // A trailing duplicate must not override the validated launcher fields.
        const RESERVED: &[&str] = &["--resources", "--game-dir", "--home", "--player-dir", "--session-file", "--session-stdin", "--name", "--server", "--quickPlayMultiplayer", "--launch-api", "--help", "-h"];
        if self.extra_arguments.iter().any(|arg| RESERVED.iter().any(|flag| arg == flag || arg.starts_with(&format!("{flag}=")))) {
            return Err("extra arguments contain a reserved launch option");
        }
        let mut args = vec!["--resources".into(), self.resources.clone(), "--game-dir".into(), self.game_home.clone(), "--home".into(), self.home.clone()];
        if !self.session_file.is_empty() {
            args.extend(["--session-file".into(), self.session_file.clone()]);
        } else if !self.offline_name.is_empty() {
            args.extend(["--name".into(), self.offline_name.clone()]);
        }
        if !self.server.is_empty() { args.extend(["--server".into(), self.server.clone()]); }
        args.extend(self.extra_arguments.iter().cloned());
        Ok(args)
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
    #[test]
    fn maps_paths_and_session_without_shell_interpretation() {
        let mut l = Launch::parse(r#"{"home":"/engine","game_home":"/my profile","resources":"/prepared data","session_file":"/private/session.json","offline_name":"unused","server":"example.invalid","extra_arguments":["--render-distance","8"]}"#).unwrap();
        let args = l.sunrise_arguments().unwrap();
        assert!(args.windows(2).any(|w| w == ["--resources", "/prepared data"]));
        assert!(args.windows(2).any(|w| w == ["--game-dir", "/my profile"]));
        assert!(args.windows(2).any(|w| w == ["--session-file", "/private/session.json"]));
        assert!(!args.iter().any(|s| s == "--name"));
        l.extra_arguments.push("--game-dir=/other".into());
        assert!(l.sunrise_arguments().is_err());
    }

    #[test]
    fn rejects_unsupported_controls_and_unprepared_legacy_defaults() {
        let mut l = Launch::parse(r#"{"home":"/engine","game_home":"/profile"}"#).unwrap();
        assert!(l.sunrise_arguments().is_err());
        l.resources = "/sunrise-data".into();
        l.host_input = true;
        assert_eq!(l.sunrise_arguments().unwrap_err(), "CS host input is not implemented");
        l.host_input = false;
        l.render_scale = 80;
        assert!(l.sunrise_arguments().is_err());
    }

}
