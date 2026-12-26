//! A D-Bus of a test's own.
use std::io::{BufRead, BufReader};
use std::process::{Child, Command, Stdio};

/// Ends with the test.
pub struct Bus(Child, pub String);

impl Drop for Bus {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

pub fn bus(folder: &std::path::Path) -> Option<Bus> {
    std::fs::create_dir_all(folder).unwrap();
    let conf = folder.join("bus.conf"); // without folders of services, so that it starts nothing
    std::fs::write(&conf, format!(r#"<!DOCTYPE busconfig PUBLIC "-//freedesktop//DTD D-Bus Bus Configuration 1.0//EN" "http://www.freedesktop.org/standards/dbus/1.0/busconfig.dtd">
<busconfig><type>session</type><listen>unix:path={}/bus</listen><auth>EXTERNAL</auth><policy context="default"><allow send_destination="*" eavesdrop="true"/><allow eavesdrop="true"/><allow own="*"/></policy></busconfig>"#, folder.display())).unwrap();
    let mut child = Command::new("dbus-daemon").arg("--nofork").arg("--print-address").arg(format!("--config-file={}", conf.display())).stdout(Stdio::piped()).spawn().ok()?;
    let mut address = String::new();
    BufReader::new(child.stdout.take().unwrap()).read_line(&mut address).unwrap();
    Some(Bus(child, address.trim().into()))
}
