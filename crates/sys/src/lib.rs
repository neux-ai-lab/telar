//! macOS process inspection: process trees, argv, cwd and listening TCP ports.

pub mod command;

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use libproc::bsd_info::BSDInfo;
use libproc::file_info::{ListFDs, ProcFDType, pidfdinfo};
use libproc::net_info::{SocketFDInfo, SocketInfoKind, TcpSIState};
use libproc::proc_pid::{listpidinfo, pidinfo};
use libproc::processes::{ProcFilter, pids_by_type};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProcInfo {
    pub pid: u32,
    pub ppid: u32,
    /// Executable short name (e.g. `node`, `claude`).
    pub name: String,
    /// Full argv.
    pub args: Vec<String>,
}

impl ProcInfo {
    /// Lowercase executable basenames from the name and the first two argv entries
    /// (covers `node /path/to/codex.js` and similar launchers).
    pub fn candidate_names(&self) -> Vec<String> {
        let mut out = vec![self.name.to_lowercase()];
        for a in self.args.iter().take(3) {
            if a.starts_with('-') {
                continue;
            }
            if let Some(base) = std::path::Path::new(a).file_name().and_then(|s| s.to_str()) {
                let base = base.to_lowercase();
                let base = base
                    .trim_end_matches(".js")
                    .trim_end_matches(".mjs")
                    .trim_end_matches(".cjs");
                if !out.iter().any(|o| o == base) {
                    out.push(base.to_string());
                }
            }
        }
        out
    }
}

pub fn ppid(pid: u32) -> Option<u32> {
    pidinfo::<BSDInfo>(pid as i32, 0).ok().map(|i| i.pbi_ppid)
}

pub fn name(pid: u32) -> Option<String> {
    pidinfo::<BSDInfo>(pid as i32, 0).ok().map(|i| {
        let raw: Vec<u8> = i
            .pbi_comm
            .iter()
            .take_while(|c| **c != 0)
            .map(|c| *c as u8)
            .collect();
        let comm = String::from_utf8_lossy(&raw).to_string();
        // pbi_name holds the longer name when available.
        let raw: Vec<u8> = i
            .pbi_name
            .iter()
            .take_while(|c| **c != 0)
            .map(|c| *c as u8)
            .collect();
        let long = String::from_utf8_lossy(&raw).to_string();
        if long.is_empty() { comm } else { long }
    })
}

pub fn info(pid: u32) -> Option<ProcInfo> {
    let bsd = pidinfo::<BSDInfo>(pid as i32, 0).ok()?;
    Some(ProcInfo {
        pid,
        ppid: bsd.pbi_ppid,
        name: name(pid)?,
        args: args(pid),
    })
}

pub fn children(pid: u32) -> Vec<u32> {
    pids_by_type(ProcFilter::ByParentProcess { ppid: pid }).unwrap_or_default()
}

/// `pid` and all its descendants, breadth first.
pub fn tree(pid: u32) -> Vec<u32> {
    let mut out = vec![pid];
    let mut seen: HashSet<u32> = HashSet::from([pid]);
    let mut i = 0;
    while i < out.len() && out.len() < 512 {
        for c in children(out[i]) {
            if seen.insert(c) {
                out.push(c);
            }
        }
        i += 1;
    }
    out
}

/// argv via sysctl(KERN_PROCARGS2).
pub fn args(pid: u32) -> Vec<String> {
    let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid as i32];
    let mut size: libc::size_t = 0;
    // SAFETY: mib has three valid entries; size is writable and no output
    // buffer is passed for the size query.
    unsafe {
        if libc::sysctl(
            mib.as_mut_ptr(),
            3,
            std::ptr::null_mut(),
            &mut size,
            std::ptr::null_mut(),
            0,
        ) != 0
        {
            return vec![];
        }
    }
    let mut buf = vec![0u8; size];
    // SAFETY: buf owns size writable bytes and stays alive for the syscall.
    unsafe {
        if libc::sysctl(
            mib.as_mut_ptr(),
            3,
            buf.as_mut_ptr() as *mut _,
            &mut size,
            std::ptr::null_mut(),
            0,
        ) != 0
        {
            return vec![];
        }
    }
    buf.truncate(size);
    parse_procargs2(&buf)
}

fn parse_procargs2(buf: &[u8]) -> Vec<String> {
    if buf.len() < 4 {
        return vec![];
    }
    let argc = i32::from_ne_bytes([buf[0], buf[1], buf[2], buf[3]]);
    if argc < 0 || argc as usize > buf.len() - 4 {
        return vec![];
    }
    let argc = argc as usize;
    let mut i = 4;
    // skip exec path
    while i < buf.len() && buf[i] != 0 {
        i += 1;
    }
    // skip padding NULs
    while i < buf.len() && buf[i] == 0 {
        i += 1;
    }
    let mut out = Vec::with_capacity(argc);
    while out.len() < argc && i < buf.len() {
        let start = i;
        while i < buf.len() && buf[i] != 0 {
            i += 1;
        }
        out.push(String::from_utf8_lossy(&buf[start..i]).to_string());
        i += 1;
    }
    out
}

/// Current working directory (proc_pidinfo PROC_PIDVNODEPATHINFO; libproc's pidcwd is Linux-only).
pub fn cwd(pid: u32) -> Option<PathBuf> {
    // SAFETY: zero is valid for this C integer/char-array struct; proc_pidinfo
    // receives its exact writable size. We check the result before reading it.
    unsafe {
        let mut info: libc::proc_vnodepathinfo = std::mem::zeroed();
        let size = std::mem::size_of::<libc::proc_vnodepathinfo>() as i32;
        let r = libc::proc_pidinfo(
            pid as i32,
            libc::PROC_PIDVNODEPATHINFO,
            0,
            &mut info as *mut _ as *mut libc::c_void,
            size,
        );
        if r != size {
            return None;
        }
        // Bound the scan to the kernel-provided array, even if it lacks NUL.
        let bytes: Vec<u8> = info
            .pvi_cdir
            .vip_path
            .iter()
            .flatten()
            .map(|b| *b as u8)
            .collect();
        let cstr = std::ffi::CStr::from_bytes_until_nul(&bytes).ok()?;
        use std::os::unix::ffi::OsStrExt;
        (!cstr.to_bytes().is_empty())
            .then(|| PathBuf::from(std::ffi::OsStr::from_bytes(cstr.to_bytes())))
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct ListenPort {
    pub port: u16,
    pub pid: u32,
    pub ipv6: bool,
}

/// TCP ports in LISTEN state opened by `pid`.
pub fn listening_ports(pid: u32) -> Vec<ListenPort> {
    let Ok(fds) = listpidinfo::<ListFDs>(pid as i32, 4096) else {
        return vec![];
    };
    let mut out = Vec::new();
    for fd in fds {
        if !matches!(ProcFDType::from(fd.proc_fdtype), ProcFDType::Socket) {
            continue;
        }
        let Ok(sock) = pidfdinfo::<SocketFDInfo>(pid as i32, fd.proc_fd) else {
            continue;
        };
        if !matches!(SocketInfoKind::from(sock.psi.soi_kind), SocketInfoKind::Tcp) {
            continue;
        }
        // SAFETY: soi_kind was checked as Tcp, selecting this union member.
        let tcp = unsafe { sock.psi.soi_proto.pri_tcp };
        if !matches!(TcpSIState::from(tcp.tcpsi_state), TcpSIState::Listen) {
            continue;
        }
        let raw = tcp.tcpsi_ini.insi_lport as u32;
        let port = (((raw & 0xff) << 8) | ((raw >> 8) & 0xff)) as u16;
        out.push(ListenPort {
            port,
            pid,
            ipv6: sock.psi.soi_family == libc::AF_INET6,
        });
    }
    out
}

/// Every listening TCP port the current user can see, deduplicated by (port, pid).
pub fn all_listening_ports() -> Vec<ListenPort> {
    let pids = pids_by_type(ProcFilter::All).unwrap_or_default();
    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for pid in pids {
        for p in listening_ports(pid) {
            if seen.insert((p.port, p.pid)) {
                out.push(p);
            }
        }
    }
    out.sort_by_key(|p| p.port);
    out
}

/// Map each pid in `pids` to the root it descends from (`roots` are shell pids).
pub fn owning_root<T: Copy>(pid: u32, roots: &HashMap<u32, T>) -> Option<T> {
    let mut cur = pid;
    for _ in 0..64 {
        if let Some(id) = roots.get(&cur) {
            return Some(*id);
        }
        match ppid(cur) {
            Some(p) if p > 1 && p != cur => cur = p,
            _ => return None,
        }
    }
    None
}

/// A PID alone is reusable; keep the kernel birth timestamp with UI actions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ProcessIdentity {
    pub pid: u32,
    started_seconds: u64,
    started_micros: u64,
}

pub fn identity(pid: u32) -> Option<ProcessIdentity> {
    let signed = i32::try_from(pid).ok().filter(|pid| *pid > 1)?;
    let bsd = pidinfo::<BSDInfo>(signed, 0).ok()?;
    Some(ProcessIdentity {
        pid,
        started_seconds: bsd.pbi_start_tvsec,
        started_micros: bsd.pbi_start_tvusec,
    })
}

pub fn terminate_listener(expected: ProcessIdentity, port: u16) -> std::io::Result<()> {
    if identity(expected.pid) != Some(expected)
        || !listening_ports(expected.pid).iter().any(|p| p.port == port)
    {
        return Err(std::io::Error::other(
            "listener exited or process identity changed",
        ));
    }
    signal_if_same(expected, libc::SIGTERM)
}

/// Sends SIGTERM only if the PID still refers to the captured process identity.
pub fn terminate_process(expected: ProcessIdentity) -> std::io::Result<()> {
    signal_if_same(expected, libc::SIGTERM)
}

fn signal_if_same(expected: ProcessIdentity, signal: i32) -> std::io::Result<()> {
    if identity(expected.pid) != Some(expected) {
        return Err(std::io::Error::other("process identity changed"));
    }
    if kill(expected.pid, signal) {
        Ok(())
    } else {
        Err(std::io::Error::last_os_error())
    }
}

pub fn kill(pid: u32, sig: i32) -> bool {
    // kill(0, ...) and negative PIDs target process groups, not one process.
    let Ok(pid) = i32::try_from(pid) else {
        return false;
    };
    if pid <= 1 {
        return false;
    }
    // SAFETY: A strictly positive, representable PID targets only that process.
    unsafe { libc::kill(pid, sig) == 0 }
}

/// Ctrl-C: asks a program (an agent) to stop in an orderly way.
pub fn interrupt(pid: u32) -> bool {
    kill(pid, libc::SIGINT)
}

pub fn kill_term(pid: u32) -> bool {
    kill(pid, libc::SIGTERM)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_process_identity_cannot_signal_a_replacement() {
        let mut child = std::process::Command::new("/bin/sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let expected = identity(child.id()).unwrap();
        let changed = ProcessIdentity {
            started_seconds: expected.started_seconds + 1,
            ..expected
        };
        assert!(signal_if_same(changed, libc::SIGTERM).is_err());
        assert!(child.try_wait().unwrap().is_none());
        signal_if_same(expected, libc::SIGTERM).unwrap();
        assert!(!child.wait().unwrap().success());
    }

    #[test]
    fn terminate_process_signals_only_the_captured_process() {
        let mut child = std::process::Command::new("/bin/sleep")
            .arg("30")
            .spawn()
            .unwrap();
        let expected = identity(child.id()).unwrap();
        terminate_process(expected).unwrap();
        assert!(!child.wait().unwrap().success());
    }

    #[test]
    fn rejects_process_group_pids() {
        for pid in [0, 1, u32::MAX, i32::MAX as u32 + 1] {
            assert!(!kill(pid, 0));
        }
    }

    #[test]
    fn rejects_invalid_argument_counts() {
        for argc in [-1i32, i32::MAX] {
            assert!(parse_procargs2(&argc.to_ne_bytes()).is_empty());
        }
    }

    #[test]
    fn parses_procargs2() {
        let mut buf = 2i32.to_ne_bytes().to_vec();
        buf.extend_from_slice(b"/usr/bin/node\0\0\0node\0/x/codex.js\0FOO=bar\0");
        assert_eq!(parse_procargs2(&buf), vec!["node", "/x/codex.js"]);
    }

    #[test]
    fn candidate_names_from_launcher() {
        let p = ProcInfo {
            pid: 1,
            ppid: 0,
            name: "node".into(),
            args: vec!["node".into(), "/a/bin/codex.js".into()],
        };
        assert!(p.candidate_names().contains(&"codex".to_string()));
    }

    #[test]
    fn finds_own_listener() {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let ports = listening_ports(std::process::id());
        assert!(
            ports.iter().any(|p| p.port == port),
            "{ports:?} missing {port}"
        );
        let me = info(std::process::id()).unwrap();
        assert_eq!(cwd(std::process::id()), std::env::current_dir().ok());
        assert!(!me.args.is_empty());
    }
}
