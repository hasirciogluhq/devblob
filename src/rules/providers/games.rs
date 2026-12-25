//! Game engines.

use crate::rules::Category::Games;
use crate::rules::Marker::{Ext, File};
use crate::rules::builder::{Provider, Rule, artifact, cache, electron};

pub fn providers() -> Vec<Provider> {
    vec![
        Provider::new("Unity", Games)
            .bins(["unity"])
            .rule(artifact("unity-library", "Unity Library/", ["Library"]).near([File("ProjectSettings")]).caution())
            .rule(artifact("unity-temp", "Unity temp files", ["Temp", "Logs", "obj"]).near([File("ProjectSettings")]))
            .rule(cache("unity-cache", "Unity package cache", ["Library/Unity/cache", "Library/Caches/com.unity3d.UnityEditor"]))
            .rule(cache("unity-templates", "Unity Hub templates", ["Library/Application Support/UnityHub/Templates"]).caution())
            .rule(electron("unity-hub", "Unity Hub caches", "UnityHub")),
        Provider::new("Unreal Engine", Games)
            .bins(["UnrealEditor"])
            .rule(artifact("unreal-build", "Unreal intermediate files", ["Intermediate", "DerivedDataCache"]).near([Ext("uproject")]))
            .rule(
                cache("unreal-ddc", "Unreal derived data", ["Library/Application Support/Epic/UnrealEngine/Common/DerivedDataCache"])
                    .caution(),
            ),
        Provider::new("Godot", Games)
            .bins(["godot"])
            .rule(artifact("godot-project", "Godot import cache", [".godot"]).near([File("project.godot")]))
            .rule(cache("godot-cache", "Godot cache", ["Library/Caches/Godot"])),
    ]
}
