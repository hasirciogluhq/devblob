//! Kubernetes, infrastructure as code and CI tools.

use crate::rules::Category::Infra;
use crate::rules::builder::{Provider, Rule, artifact, cache};

pub fn providers() -> Vec<Provider> {
    vec![
        Provider::new("Kubernetes (kubectl, Helm, minikube)", Infra)
            .bins(["kubectl", "helm", "minikube", "kind", "k9s"])
            .rule(cache("kube-cache", "kubectl discovery cache", [".kube/cache", ".kube/http-cache"]))
            .rule(cache("helm", "Helm cache", ["Library/Caches/helm"]))
            .rule(cache("minikube-cache", "minikube downloads", [".minikube/cache"]))
            .rule(cache("minikube", "minikube machine", [".minikube/machines"]).report_only().hint("minikube delete"))
            .rule(cache("krew", "krew plugins", [".krew/store"]).report_only().hint("kubectl krew uninstall <plugin>")),
        Provider::new("Terraform / OpenTofu / Pulumi", Infra)
            .bins(["terraform", "tofu", "pulumi", "terragrunt"])
            .rule(artifact("terraform-dir", ".terraform", [".terraform"]).hint("terraform init"))
            // With a local backend and a relative path, the state file ends up in here.
            .rule(artifact("terragrunt", "Terragrunt cache", [".terragrunt-cache"]).caution())
            .rule(cache("terraform", "Terraform plugin cache", [".terraform.d/plugin-cache"]))
            .rule(cache("pulumi", "Pulumi plugins", [".pulumi/plugins"]).caution().hint("pulumi plugin rm --all")),
        Provider::new("Scanners and CI (Trivy, act, gh)", Infra)
            .bins(["trivy", "act", "gh"])
            .rule(cache("trivy", "Trivy database", ["Library/Caches/trivy", ".cache/trivy"]).hint("trivy clean --all"))
            .rule(cache("act", "act action cache", [".cache/act", ".cache/actcache"]))
            .rule(cache("gh", "GitHub CLI cache", [".cache/gh", "Library/Caches/gh"])),
        Provider::new("Google Cloud CLI", Infra).bins(["gcloud"]).rule(cache("gcloud-logs", "gcloud logs", [".config/gcloud/logs"])),
    ]
}
