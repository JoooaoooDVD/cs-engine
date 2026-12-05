//! CS Engine's opt-in e4mc public address for a singleplayer LAN world.
//! The player must explicitly start it; anyone with the address may join.
use super::{Game, lan::LanSettings};
use sunrise_client::{Result, text::Text};
use std::time::{Duration, Instant};

pub(super) struct Sharing {
    pub(super) publish: horizon_e4mc::Publish,
    pub(super) opened_lan: bool,
    pub(super) copied: Option<Instant>,
    problem_shown: bool,
}

impl Game<'_> {
    pub(super) fn cs_public_start(&mut self) -> Result<()> {
        if self.cs_public.is_some() {
            return Ok(());
        }
        // Do not expose an external server or run two systems that would each
        // believe they own the LAN lifecycle.
        if self.title.is_some() || (self.remote.is_some() && self.integrated.is_none()) {
            return Err("open a singleplayer world first".into());
        }
        if self.friends.is_some() {
            return Err("stop invite-code sharing first".into());
        }
        let opened_lan = self.lan_port().is_none();
        if opened_lan {
            self.lan_open(LanSettings {
                port: sunrise_client::lan::available_port(),
                guest_commands: false,
                force_game_mode: true,
            })?;
        }
        let Some(port) = self.lan_port() else {
            if opened_lan { self.lan_close(true); }
            return Err("couldn't open the world to LAN".into());
        };
        let config = horizon_e4mc::PublishConfig {
            lan: std::net::SocketAddr::from(([127, 0, 0, 1], port)),
            relay: None,
        };
        match horizon_e4mc::Publish::start(config) {
            Ok(publish) => {
                self.cs_public = Some(Sharing { publish, opened_lan, copied: None, problem_shown: false });
                Ok(())
            }
            Err(error) => {
                if opened_lan { self.lan_close(true); }
                Err(error.into())
            }
        }
    }

    pub(super) fn cs_public_stop(&mut self) {
        let Some(sharing) = self.cs_public.take() else { return; };
        // The broker may still be resolving. Never join its thread on the
        // render thread; closing LAN separately stops new world connections.
        let opened_lan = sharing.opened_lan;
        std::thread::spawn(move || sharing.publish.stop());
        if opened_lan { self.lan_close(true); }
        self.system_message(Text::literal("Public address sharing stopped."));
    }

    /// Called for world exit and every LAN close, even if opened elsewhere.
    pub(super) fn cs_public_lan_closed(&mut self) {
        if let Some(sharing) = self.cs_public.take() {
            std::thread::spawn(move || sharing.publish.stop());
        }
    }

    pub(super) fn cs_public_tick(&mut self) {
        let Some(sharing) = self.cs_public.as_mut() else { return; };
        let mut lines = Vec::new();
        for event in sharing.publish.poll() {
            match event {
                horizon_e4mc::PublishEvent::Published { domain } => lines.push(format!(
                    "Public address: {domain}. Anyone with it can join."
                )),
                horizon_e4mc::PublishEvent::Broadcast(message) => lines.push(message),
                horizon_e4mc::PublishEvent::GuestNamed(name) => lines.push(format!("{name} joined through the public address.")),
                horizon_e4mc::PublishEvent::GuestLeft => lines.push("A public-address guest left.".into()),
                horizon_e4mc::PublishEvent::GuestRefused { name, reason } => lines.push(format!("{name} was refused: {reason}")),
                horizon_e4mc::PublishEvent::Problem(error) if !sharing.problem_shown => {
                    sharing.problem_shown = true;
                    lines.push(format!("Public address error: {error}"));
                }
                _ => {}
            }
        }
        for line in lines { self.system_message(Text::literal(line)); }
    }

    pub(super) fn cs_public_copy(&mut self) {
        let Some(sharing) = self.cs_public.as_mut() else { return; };
        if let Some(address) = sharing.publish.state().domain {
            use sunrise_client::clipboard::Clipboard;
            self.clipboard.set(&address);
            sharing.copied = Some(Instant::now());
        }
    }

    pub(super) fn cs_public_copied(&self) -> bool {
        self.cs_public.as_ref().and_then(|s| s.copied)
            .is_some_and(|at| at.elapsed() < Duration::from_secs(2))
    }
}
