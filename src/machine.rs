//! The machine a run is taken on, and how busy it is. macOS is asked with `sysctl`, Linux with `/proc`.

use std::fs;
use std::process::Command;
use std::thread::available_parallelism;

use crate::report::Machine;

const MAC: bool = cfg!(target_os = "macos");

fn sysctl(names: &[&str]) -> Result<Vec<String>, String> {
    let failed = |why: String| format!("can't ask sysctl for {}: {why}", names.join(", "));
    let out = Command::new("/usr/sbin/sysctl").arg("-n").args(names).output().map_err(|e| failed(e.to_string()))?;
    let lines: Vec<String> = String::from_utf8_lossy(&out.stdout).lines().map(str::to_string).collect();
    if out.status.success() && lines.len() == names.len() { Ok(lines) } else { Err(failed(out.status.to_string())) }
}

fn file(path: &str) -> Result<String, String> {
    fs::read_to_string(path).map_err(|e| format!("can't tell what machine this is: {path}: {e}"))
}

/// The value of the first line of `text` that is `key: value`.
fn field<'a>(text: &'a str, key: &str) -> Option<&'a str> {
    text.lines().filter_map(|line| line.split_once(':')).find(|(k, _)| k.trim() == key).map(|(_, v)| v.trim())
}

fn gib(bytes: u64) -> Result<u32, String> {
    u32::try_from((bytes + (1 << 29)) >> 30).map_err(|_| format!("{bytes} bytes of memory"))
}

/// The machine this runs on, without a label.
pub(crate) fn this() -> Result<Machine, String> {
    let (cpu, bytes) = if MAC {
        let values = sysctl(&["machdep.cpu.brand_string", "hw.memsize"])?;
        (values[0].clone(), values[1].parse().ok())
    } else {
        let info = file("/proc/cpuinfo")?;
        let memory = file("/proc/meminfo")?;
        // Arm's cpuinfo has no name for the model.
        let cpu = field(&info, "model name").unwrap_or(std::env::consts::ARCH).to_string();
        (cpu, kib(&memory).map(|k| k * 1024))
    };
    let cpus = available_parallelism().map_err(|e| format!("can't count the cpus: {e}"))?;
    Ok(Machine {
        os: std::env::consts::OS.into(),
        arch: std::env::consts::ARCH.into(),
        cpu,
        cpus: u32::try_from(cpus.get()).map_err(|e| e.to_string())?,
        memory_gib: gib(bytes.ok_or("can't read how much memory there is")?)?,
        label: None,
    })
}

fn kib(meminfo: &str) -> Option<u64> {
    field(meminfo, "MemTotal")?.strip_suffix("kB")?.trim().parse().ok()
}

/// The 1-minute load average: how many threads ran or waited to, over about the last minute.
pub(crate) fn load() -> Result<f64, String> {
    let text = if MAC { sysctl(&["vm.loadavg"])?.remove(0) } else { file("/proc/loadavg")? };
    first_number(&text).ok_or_else(|| format!("can't read the load average in {text:?}"))
}

/// `{ 5.32 6.10 7.01 }` on macOS, `5.32 6.10 7.01 3/812 4242` on Linux.
fn first_number(text: &str) -> Option<f64> {
    text.split_whitespace().find_map(|word| word.parse().ok())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn this_machine_has_a_name_and_a_load() {
        let machine = this().expect("machine");
        assert!(!machine.cpu.is_empty() && machine.cpus > 0, "{machine:?}");
        assert!(load().expect("load") >= 0.0);
    }

    #[test]
    fn reads_what_each_system_says() {
        assert_eq!(first_number("{ 5.32 6.10 7.01 }"), Some(5.32));
        assert_eq!(first_number("0.52 0.58 0.59 3/812 4242\n"), Some(0.52));
        assert_eq!(kib("MemTotal:       32795852 kB\nMemFree: 1 kB\n"), Some(32_795_852));
        assert_eq!(gib(32_795_852 * 1024), Ok(31));
        assert_eq!(field("processor\t: 0\nmodel name\t: Example CPU @ 2.20GHz\n", "model name"), Some("Example CPU @ 2.20GHz"));
    }
}
