//! mDNS advertisement, so the tablet finds the machine without an IP typed by hand.
//!
//! A show machine's address changes with the venue's DHCP; asking an operator to type
//! `http://192.168.1.37:4040` on a phone mid-show is how mistakes happen. The service is
//! advertised as `_http._tcp` under a stable name, and the front page shows a QR code for the
//! address as the fallback.
//!
//! Advertising is best effort: a LAN with multicast disabled, a firewall, or a second copy of
//! the app must not stop the server.

use std::net::IpAddr;

/// What to advertise.
#[derive(Debug, Clone)]
pub struct Advert {
    /// The instance name the tablet shows, e.g. "HS Control — FOH".
    pub name: String,
    pub port: u16,
    /// The addresses to publish. Empty means "ask the OS", which is what the app does.
    pub addresses: Vec<IpAddr>,
}

impl Advert {
    pub fn new(name: impl Into<String>, port: u16) -> Self {
        Self {
            name: name.into(),
            port,
            addresses: Vec::new(),
        }
    }
}

/// A running advertisement. Dropping it withdraws the service.
pub struct Registration {
    service: Option<mdns_sd::ServiceDaemon>,
    fullname: String,
}

impl std::fmt::Debug for Registration {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Registration")
            .field("fullname", &self.fullname)
            .field("running", &self.service.is_some())
            .finish()
    }
}

impl Registration {
    /// The name the service is published under, for the tests and the log.
    pub fn fullname(&self) -> &str {
        &self.fullname
    }

    /// Stop advertising. Idempotent.
    pub fn stop(&mut self) {
        if let Some(daemon) = self.service.take() {
            let _ = daemon.unregister(&self.fullname);
            let _ = daemon.shutdown();
        }
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        self.stop();
    }
}

/// Publish the service, or explain why not.
///
/// The caller logs the error and carries on: the QR code on the desktop is the documented
/// fallback, and a show must not refuse to start because multicast is filtered.
pub fn advertise(
    advert: &Advert,
) -> Result<Registration, Box<dyn std::error::Error + Send + Sync>> {
    let daemon = mdns_sd::ServiceDaemon::new()?;
    let host = sys_hostname();
    let instance = instance_name(&advert.name);
    let mut info = mdns_sd::ServiceInfo::new(
        "_http._tcp.local.",
        &instance,
        &format!("{host}.local."),
        // An empty address list makes the daemon publish the interface addresses it finds,
        // which is what a machine that moves between networks wants.
        if advert.addresses.is_empty() {
            String::new()
        } else {
            advert
                .addresses
                .iter()
                .map(ToString::to_string)
                .collect::<Vec<_>>()
                .join(",")
        }
        .as_str(),
        advert.port,
        None,
    )?;
    info = info.enable_addr_auto();
    let fullname = info.get_fullname().to_owned();
    daemon.register(info)?;
    Ok(Registration {
        service: Some(daemon),
        fullname,
    })
}

/// mDNS instance names cannot contain a dot or a backslash, and a name with either would make
/// the registration fail on some responders.
fn instance_name(name: &str) -> String {
    let cleaned: String = name
        .chars()
        .map(|c| {
            if c == '.' || c == '\\' || c == '/' {
                '-'
            } else {
                c
            }
        })
        .collect();
    let trimmed = cleaned.trim();
    if trimmed.is_empty() {
        "HS Control".to_owned()
    } else {
        trimmed.to_owned()
    }
}

fn sys_hostname() -> String {
    std::env::var("HOSTNAME")
        .or_else(|_| std::env::var("COMPUTERNAME"))
        .ok()
        .map(|name| instance_name(&name).replace(' ', "-"))
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "hs-control".to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_with_forbidden_characters_is_cleaned() {
        assert_eq!(instance_name("HS Control — FOH"), "HS Control — FOH");
        assert_eq!(instance_name("FOH.1"), "FOH-1");
        assert_eq!(instance_name("a/b\\c"), "a-b-c");
        assert_eq!(instance_name("   "), "HS Control");
    }

    #[test]
    fn an_advert_defaults_to_no_explicit_addresses() {
        let advert = Advert::new("Stage", 4040);
        assert_eq!(advert.port, 4040);
        assert!(advert.addresses.is_empty(), "the OS should choose");
    }

    #[test]
    fn advertising_reports_failure_instead_of_panicking() {
        // Multicast may be unavailable in a sandbox; either answer is acceptable, and the
        // important part is that this returns rather than unwinding.
        let result = advertise(&Advert::new("hs-control-test", 0));
        match result {
            Ok(mut registration) => {
                assert!(!registration.fullname().is_empty());
                registration.stop();
            }
            Err(error) => assert!(!error.to_string().is_empty()),
        }
    }
}
