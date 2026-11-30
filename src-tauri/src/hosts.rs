use std::fs;
use std::path::PathBuf;
use std::process::Command;

pub const DEFAULT_MITM_HOSTS: &[&str] = &[
    "daily-cloudcode-pa.googleapis.com",
    "cloudcode-pa.googleapis.com",
];

const TAG: &str = "# celestial-mitm";

#[must_use]
pub fn system_hosts_path() -> PathBuf {
    #[cfg(target_os = "windows")]
    {
        let root = std::env::var("SystemRoot").unwrap_or_else(|_| r"C:\Windows".to_owned());
        PathBuf::from(root)
            .join("System32")
            .join("drivers")
            .join("etc")
            .join("hosts")
    }
    #[cfg(not(target_os = "windows"))]
    {
        PathBuf::from("/etc/hosts")
    }
}

#[must_use]
pub fn has_celestial_hosts_entries() -> bool {
    fs::read_to_string(system_hosts_path())
        .is_ok_and(|content| content.lines().any(|l| l.contains(TAG)))
}

const LINE_ENDING: &str = if cfg!(target_os = "windows") {
    "\r\n"
} else {
    "\n"
};

pub fn enable_hosts_redirect(include_ipv6: bool) -> Result<(), String> {
    let path = system_hosts_path();
    let existing = fs::read_to_string(&path).map_err(|e| {
        format!(
            "failed reading {}: {e} (run Celestial with elevated privileges to edit hosts)",
            path.display()
        )
    })?;

    let mut lines: Vec<String> = existing
        .lines()
        .filter(|l| !l.contains(TAG))
        .map(str::to_owned)
        .collect();

    for host in DEFAULT_MITM_HOSTS {
        lines.push(format!("127.0.0.1 {host} {TAG}"));
        if include_ipv6 {
            lines.push(format!("::1 {host} {TAG}"));
        }
    }

    let mut out = lines.join(LINE_ENDING);
    out.push_str(LINE_ENDING);
    fs::write(&path, out).map_err(|e| {
        format!(
            "failed writing {}: {e} (run Celestial as Administrator / sudo to toggle MITM hosts)",
            path.display()
        )
    })?;
    flush_dns();
    Ok(())
}

pub fn disable_hosts_redirect() -> Result<(), String> {
    let path = system_hosts_path();
    let existing = fs::read_to_string(&path)
        .map_err(|e| format!("failed reading {}: {e}", path.display()))?;
    let filtered: Vec<String> = existing
        .lines()
        .filter(|l| !l.contains(TAG))
        .map(str::to_owned)
        .collect();
    let mut out = filtered.join(LINE_ENDING);
    if !out.is_empty() {
        out.push_str(LINE_ENDING);
    }
    fs::write(&path, out).map_err(|e| {
        format!(
            "failed cleaning {}: {e} (run Celestial as Administrator / sudo to edit hosts)",
            path.display()
        )
    })?;
    flush_dns();
    Ok(())
}

fn flush_dns() {
    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let _ = Command::new("ipconfig")
            .arg("/flushdns")
            .creation_flags(CREATE_NO_WINDOW)
            .output();
    }
    #[cfg(target_os = "macos")]
    {
        let _ = Command::new("dscacheutil").arg("-flushcache").output();
        let _ = Command::new("killall")
            .args(["-HUP", "mDNSResponder"])
            .output();
    }
    #[cfg(target_os = "linux")]
    {
        let _ = Command::new("resolvectl").arg("flush-caches").output();
    }
}
