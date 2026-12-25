//! Xcode, Swift and Homebrew.

use crate::rules::Category::{Apple, Homebrew};
use crate::rules::Marker::File;
use crate::rules::builder::{Provider, Rule, artifact, cache};

pub fn providers() -> Vec<Provider> {
    vec![
        Provider::new("Homebrew", Homebrew)
            .bins(["brew"])
            .rule(cache("brew-cache", "Homebrew download cache", ["Library/Caches/Homebrew"]).hint("brew cleanup --prune=all"))
            .rule(cache("brew-logs", "Homebrew logs", ["Library/Logs/Homebrew"])),
        Provider::new("Xcode", Apple)
            .bins(["xcodebuild"])
            .rule(artifact("xcode-local-dd", "Local DerivedData", ["DerivedData"]))
            .rule(cache("xcode-deriveddata", "Xcode DerivedData", ["Library/Developer/Xcode/DerivedData"]).each_child())
            // Archives hold the dSYMs of shipped builds; nothing can regenerate those.
            .rule(
                cache("xcode-archives", "Xcode Archives", ["Library/Developer/Xcode/Archives"])
                    .report_only()
                    .hint("Xcode → Window → Organizer"),
            )
            .rule(cache("xcode-previews", "SwiftUI previews", ["Library/Developer/Xcode/UserData/Previews"]))
            .rule(cache("xcode-docs", "Xcode documentation cache", ["Library/Developer/Xcode/DocumentationCache"]))
            .rule(cache("xcode-ios-support", "iOS DeviceSupport", ["Library/Developer/Xcode/iOS DeviceSupport"]).each_child())
            .rule(cache("xcode-macos-support", "macOS DeviceSupport", ["Library/Developer/Xcode/macOS DeviceSupport"]).each_child())
            .rule(cache("xcode-watch-support", "watchOS DeviceSupport", ["Library/Developer/Xcode/watchOS DeviceSupport"]).each_child())
            .rule(cache("xcode-tv-support", "tvOS DeviceSupport", ["Library/Developer/Xcode/tvOS DeviceSupport"]).each_child())
            .rule(cache("xcode-cache", "Xcode app cache", ["Library/Caches/com.apple.dt.Xcode"])),
        Provider::new("iOS Simulator", Apple)
            .bins(["simctl"])
            .rule(cache("simulator-caches", "CoreSimulator caches", ["Library/Developer/CoreSimulator/Caches"]))
            .rule(
                cache("simulator-devices", "Simulator devices", ["Library/Developer/CoreSimulator/Devices"])
                    .report_only()
                    .hint("xcrun simctl delete unavailable"),
            )
            .rule(cache("xctest-devices", "XCTest device clones", ["Library/Developer/XCTestDevices"]).caution()),
        Provider::new("Swift", Apple)
            .bins(["swift"])
            .rule(artifact("swiftpm-build", "SwiftPM .build", [".build"]).near([File("Package.swift")]).hint("swift package clean"))
            .rule(cache("swiftpm", "SwiftPM cache", ["Library/Caches/org.swift.swiftpm"]).hint("swift package purge-cache")),
        Provider::new("CocoaPods / Carthage / Tuist", Apple)
            .bins(["pod", "carthage", "tuist"])
            .rule(artifact("pods", "CocoaPods Pods/", ["Pods"]).near([File("Podfile")]).caution().hint("pod install"))
            .rule(cache("cocoapods", "CocoaPods cache", ["Library/Caches/CocoaPods"]).hint("pod cache clean --all"))
            .rule(cache("cocoapods-repos", "CocoaPods spec repos", [".cocoapods/repos"]).caution())
            .rule(cache("carthage", "Carthage cache", ["Library/Caches/org.carthage.CarthageKit"]))
            .rule(cache("tuist", "Tuist cache", [".cache/tuist", ".tuist/Cache"]).hint("tuist clean")),
    ]
}
