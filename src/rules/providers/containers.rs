//! Docker, OrbStack, Lima and friends.
//!
//! VM disks are report-only: they hold volumes, databases and whole machines. What is inside a running
//! Docker engine is measured and freed with Docker's own commands.

use crate::rules::Category::Containers;
use crate::rules::NativeRule;
use crate::rules::builder::{Provider, Rule, cache, native};

/// `12.3GB (65%)`, `353B`, `1.4kB` → bytes. Docker counts in thousands.
fn docker_size(s: &str) -> Option<u64> {
    let s = s.split_whitespace().next()?;
    let unit_at = s.find(|c: char| c.is_ascii_alphabetic())?;
    let (num, unit) = s.split_at(unit_at);
    let scale = match unit {
        "B" => 1.0,
        "kB" | "KB" => 1e3,
        "MB" => 1e6,
        "GB" => 1e9,
        "TB" => 1e12,
        _ => return None,
    };
    Some((num.parse::<f64>().ok()? * scale) as u64)
}

/// The "Reclaimable" column of one `docker system df` row.
fn docker_row(out: &str, kind: &str) -> Option<u64> {
    out.lines()
        .filter_map(|l| serde_json::from_str::<serde_json::Value>(l).ok())
        .find(|v| v["Type"] == kind)
        .and_then(|v| docker_size(v["Reclaimable"].as_str()?))
}

/// One row of `docker system df`. The Docker context may point at a server; only a local engine counts.
fn docker(id: &'static str, label: &'static str, parse: fn(&str) -> Option<u64>, clean: &'static [&'static str]) -> NativeRule {
    native(id, label, "docker", &["system", "df", "--format", "json"], parse, clean)
        .only_if(&["context", "inspect", "--format", "{{.Endpoints.docker.Host}}"], |host| host.trim().starts_with("unix://"))
}

/// Lima keeps its own state next to the machines, in directories starting with `_`.
fn is_machine(name: &str) -> bool {
    !name.starts_with('_')
}

pub fn providers() -> Vec<Provider> {
    vec![
        Provider::new("Docker", Containers)
            .bins(["docker"])
            .rule(
                docker("docker-build-cache", "Docker build cache", |o| docker_row(o, "Build Cache"), &["builder", "prune", "-af"])
                    .hint("docker builder prune -a"),
            )
            .rule(
                docker("docker-images", "Unused Docker images", |o| docker_row(o, "Images"), &["image", "prune", "-af"])
                    .caution()
                    .hint("docker image prune -a"),
            )
            .rule(
                docker("docker-containers", "Stopped Docker containers", |o| docker_row(o, "Containers"), &[])
                    .report_only()
                    .hint("docker container prune"),
            )
            .rule(
                docker("docker-volumes", "Unused Docker volumes", |o| docker_row(o, "Local Volumes"), &[])
                    .report_only()
                    .hint("docker volume prune -a"),
            )
            .rule(
                cache("docker-vm", "Docker Desktop VM disk", ["Library/Containers/com.docker.docker/Data/vms"])
                    .report_only()
                    .hint("docker system prune -a"),
            ),
        Provider::new("OrbStack", Containers)
            .bins(["orb", "orbctl"])
            .rule(
                cache(
                    "orbstack",
                    "OrbStack disk (images, volumes, machines)",
                    ["Library/Group Containers/HUAQ24HBR6.dev.orbstack/data", ".orbstack/data"],
                )
                .report_only()
                .hint("docker system prune -a"),
            )
            .rule(cache("orbstack-logs", "OrbStack logs", [".orbstack/log"])),
        Provider::new("Lima", Containers)
            .bins(["limactl", "lima"])
            .rule(cache("lima", "Lima VM", [".lima"]).only(is_machine).report_only().hint("limactl delete <name>"))
            .rule(cache("lima-cache", "Lima image downloads", ["Library/Caches/lima"]).hint("limactl prune")),
        Provider::new("Colima", Containers)
            .bins(["colima"])
            .rule(
                cache("colima", "Colima VM", [".colima/_lima", ".config/colima/_lima"])
                    .only(is_machine)
                    .report_only()
                    .hint("colima delete"),
            )
            .rule(cache("colima-cache", "Colima image downloads", ["Library/Caches/colima"]).hint("colima prune")),
        Provider::new("Apple container", Containers).bins(["container"]).rule(
            cache("apple-container", "Apple container images", ["Library/Application Support/com.apple.container"])
                .report_only()
                .hint("container image prune"),
        ),
        Provider::new("Podman", Containers).bins(["podman"]).rule(
            cache("podman", "Podman machine", [".local/share/containers/podman/machine"]).report_only().hint("podman system prune -a"),
        ),
        Provider::new("Rancher Desktop", Containers)
            .bins(["rdctl"])
            .rule(cache("rancher", "Rancher Desktop VM", ["Library/Application Support/rancher-desktop/lima"]).report_only())
            .rule(cache("rancher-cache", "Rancher Desktop downloads", ["Library/Caches/rancher-desktop"])),
        Provider::new("Virtual machines (Vagrant, UTM, zwin)", Containers)
            .bins(["vagrant", "zwin"])
            .rule(cache("vagrant", "Vagrant boxes", [".vagrant.d/boxes"]).report_only().hint("vagrant box prune"))
            .rule(cache("zwin", "zwin Windows VM", [".window-vm/img", ".window-vm/iso"]).report_only()),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_docker_system_df() {
        let out = r#"{"Active":"8","Reclaimable":"3.282GB (65%)","Size":"5.03GB","TotalCount":"35","Type":"Images"}
{"Active":"0","Reclaimable":"353B","Size":"132.1MB","TotalCount":"18","Type":"Build Cache"}"#;
        assert_eq!(docker_row(out, "Images"), Some(3_282_000_000));
        assert_eq!(docker_row(out, "Build Cache"), Some(353));
        assert_eq!(docker_row(out, "Local Volumes"), None);
        assert_eq!(docker_size("186.6kB (0%)"), Some(186_600));
    }
}
