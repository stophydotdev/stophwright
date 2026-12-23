//! How much memory the machine has free, and how much one browser holds. In a cgroup with a
//! limit, as in a container, free memory is the cgroup's, not the host's; and as a cgroup's
//! limit binds every cgroup under it, the tightest of this process's cgroup and those above
//! it counts.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use crate::process;

/// The memory free for more reads, in bytes, with reclaimable page cache counted as free.
pub(crate) fn available() -> Option<u64> {
    let machine = meminfo("MemAvailable:");
    let cgroup = headroom(cgroups());
    match (machine, cgroup) {
        (Some(machine), Some(cgroup)) => Some(machine.min(cgroup)),
        (machine, cgroup) => machine.or(cgroup),
    }
}

/// The memory this process may use at most, in bytes.
pub(crate) fn total() -> u64 {
    let limit = limit(cgroups());
    let machine = meminfo("MemTotal:");
    match (limit, machine) {
        (Some(limit), Some(machine)) => limit.min(machine),
        (limit, machine) => limit.or(machine).unwrap_or(u64::MAX),
    }
}

fn meminfo(name: &str) -> Option<u64> {
    process::kilobytes("/proc/meminfo", name)
}

/// This process's cgroup v2 folder and each folder above it, up to the cgroup root.
fn cgroups() -> &'static [PathBuf] {
    static GROUPS: OnceLock<Vec<PathBuf>> = OnceLock::new();
    GROUPS.get_or_init(|| {
        process::own_cgroup().map_or_else(Vec::new, |own| within(&own, Path::new(process::CGROUPS)))
    })
}

fn within(leaf: &Path, root: &Path) -> Vec<PathBuf> {
    leaf.ancestors()
        .take_while(|dir| dir.starts_with(root))
        .map(Path::to_path_buf)
        .collect()
}

fn headroom(cgroups: &[PathBuf]) -> Option<u64> {
    cgroups.iter().filter_map(|dir| cgroup_available(dir)).min()
}

fn limit(cgroups: &[PathBuf]) -> Option<u64> {
    let max = |dir: &PathBuf| fs::read_to_string(dir.join("memory.max")).ok();
    let parsed = |text: String| text.trim().parse::<u64>().ok();
    cgroups
        .iter()
        .filter_map(|dir| max(dir).and_then(parsed))
        .min()
}

/// The cgroup's limit less what it holds, or `None` when it has no limit.
///
/// All its page cache counts as free: counting only inactive cache took the browser's own mapped
/// binary for used memory and kept sessions from waking on a machine with room for them. Shared
/// memory does not, as Chromium keeps it in `/dev/shm` and the kernel cannot drop it.
fn cgroup_available(dir: &Path) -> Option<u64> {
    let read = |name: &str| fs::read_to_string(dir.join(name)).ok();
    let limit: u64 = read("memory.max")?.trim().parse().ok()?;
    let current: u64 = read("memory.current")?.trim().parse().ok()?;
    let stat = read("memory.stat").unwrap_or_default();
    let field = |name: &str| {
        stat.lines()
            .find_map(|line| line.strip_prefix(name)?.strip_prefix(' '))
            .and_then(|bytes| bytes.trim().parse::<u64>().ok())
            .unwrap_or(0)
    };
    let cache = field("file").saturating_sub(field("shmem"));
    Some(limit.saturating_sub(current.saturating_sub(cache)))
}

/// Proportional set size of every process in `cgroup` (or process group `group`), in bytes, so
/// memory Chromium's processes share counts once.
pub(crate) fn group_pss(group: i32, cgroup: Option<&Path>) -> u64 {
    if let Some(cgroup) = cgroup {
        process::processes_in(cgroup).into_iter().map(pss).sum()
    } else {
        process::members(group).map(pss).sum()
    }
}

/// The process's PSS, or its RSS where the kernel gives no `smaps_rollup`, so a browser's
/// memory never reads as nothing.
fn pss(pid: i32) -> u64 {
    let field = |file: &str, name: &str| process::kilobytes(&format!("/proc/{pid}/{file}"), name);
    field("smaps_rollup", "Pss:")
        .or_else(|| field("status", "VmRSS:"))
        .unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::path::Path;

    use super::{cgroup_available, headroom, limit, within};

    #[test]
    fn page_cache_counts_as_free_and_shared_memory_does_not() {
        let dir = std::env::temp_dir().join(format!("stophwright-cgroup-{}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        let mib = 1 << 20;
        fs::write(dir.join("memory.max"), format!("{}\n", 2048 * mib)).unwrap();
        fs::write(dir.join("memory.current"), format!("{}\n", 1600 * mib)).unwrap();
        let stat = format!(
            "anon {}\nfile {}\nshmem {}\ninactive_file {}\n",
            900 * mib,
            700 * mib,
            200 * mib,
            100 * mib
        );
        fs::write(dir.join("memory.stat"), stat).unwrap();
        assert_eq!(cgroup_available(&dir), Some((2048 - 1600 + 500) * mib));
        fs::remove_dir_all(dir).ok();
    }

    #[test]
    fn an_unlimited_cgroup_under_a_full_one_has_no_room() {
        let root = std::env::temp_dir().join(format!("stophwright-cgroups-{}", std::process::id()));
        let (parent, child) = (root.join("machine"), root.join("machine/app"));
        fs::create_dir_all(&child).unwrap();
        let mib: u64 = 1 << 20;
        let write = |dir: &Path, max: &str, current: u64| {
            fs::write(dir.join("memory.max"), format!("{max}\n")).unwrap();
            fs::write(dir.join("memory.current"), format!("{current}\n")).unwrap();
        };
        write(&parent, &(1024 * mib).to_string(), 1024 * mib);
        write(&child, "max", 300 * mib);
        let cgroups = within(&child, &root);
        assert_eq!(cgroups, [child, parent, root.clone()]);
        assert_eq!(headroom(&cgroups), Some(0));
        assert_eq!(limit(&cgroups), Some(1024 * mib));
        fs::remove_dir_all(root).ok();
    }
}
