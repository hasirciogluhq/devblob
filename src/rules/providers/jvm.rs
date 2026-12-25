//! Java, Kotlin, Scala, Clojure, and what is built with Gradle: Android and Flutter.

use crate::rules::Category::{Jvm, Mobile};
use crate::rules::Marker::File;
use crate::rules::builder::{Provider, Rule, artifact, cache};

pub fn providers() -> Vec<Provider> {
    let gradle = || [File("build.gradle"), File("build.gradle.kts"), File("settings.gradle"), File("settings.gradle.kts")];
    vec![
        Provider::new("Java / Gradle", Jvm)
            .bins(["java", "gradle"])
            .rule(artifact("gradle-build", "Gradle build/", ["build", ".gradle", ".kotlin"]).near(gradle()).hint("gradle clean"))
            .rule(cache("gradle-caches", "Gradle caches", [".gradle/caches"]))
            .rule(cache("gradle-dists", "Gradle wrapper distributions", [".gradle/wrapper/dists"]).each_child())
            .rule(cache("gradle-jdks", "Gradle downloaded JDKs", [".gradle/jdks"]).caution())
            .rule(cache("gradle-runtime", "Gradle daemon logs", [".gradle/daemon", ".gradle/native", ".gradle/.tmp"])),
        Provider::new("Maven", Jvm)
            .bins(["mvn"])
            .rule(artifact("maven-target", "Maven target/", ["target"]).near([File("pom.xml")]).hint("mvn clean"))
            .rule(cache("maven", "Maven repository", [".m2/repository"]).caution())
            .rule(cache("maven-wrapper", "Maven wrapper distributions", [".m2/wrapper/dists"])),
        Provider::new("Scala (sbt, Coursier, Metals)", Jvm)
            .bins(["sbt", "scala", "cs"])
            .rule(artifact("sbt-target", "sbt target/", ["target"]).near([File("build.sbt")]))
            .rule(artifact("metals", "Metals / Bloop index", [".metals", ".bloop"]))
            .rule(cache("coursier", "Coursier cache", ["Library/Caches/Coursier"]))
            .rule(cache("ivy", "Ivy / sbt cache", [".ivy2/cache", ".sbt/boot"])),
        Provider::new("Clojure", Jvm)
            .bins(["clojure", "lein"])
            .rule(artifact("cpcache", "Clojure classpath cache", [".cpcache"]))
            .rule(cache("gitlibs", "Clojure git libraries", [".gitlibs"])),
        Provider::new("Kotlin/Native", Jvm).bins(["kotlinc"]).rule(cache("konan", "Kotlin/Native toolchains", [".konan"]).caution()),
        Provider::new("SDKMAN!", Jvm)
            .bins(["sdk"])
            .rule(cache("sdkman", "SDKMAN! downloads", [".sdkman/archives", ".sdkman/tmp"]).hint("sdk flush")),
        Provider::new("Android SDK", Mobile)
            .bins(["adb", "sdkmanager", "avdmanager"])
            .rule(artifact("android-cxx", "Android native build", [".cxx", ".externalNativeBuild"]).near(gradle()))
            .rule(cache("android-cache", "Android SDK cache", [".android/cache"]))
            .rule(cache("android-images", "Android system images", ["Library/Android/sdk/system-images"]).each_child().caution())
            .rule(
                cache("android-ndk", "Android NDK", ["Library/Android/sdk/ndk"])
                    .each_child()
                    .caution()
                    .hint("sdkmanager --uninstall 'ndk;<version>'"),
            )
            .rule(cache("android-avd", "Android emulators", [".android/avd"]).report_only().hint("avdmanager delete avd -n <name>")),
        Provider::new("Flutter / Dart", Mobile)
            .bins(["flutter", "dart"])
            .rule(artifact("dart-tool", "Dart .dart_tool", [".dart_tool"]).near([File("pubspec.yaml")]).hint("flutter clean"))
            .rule(artifact("flutter-build", "Flutter build/", ["build"]).near([File("pubspec.yaml")]).hint("flutter clean"))
            .rule(
                cache("pub-cache", "Dart / Flutter packages", [".pub-cache/hosted", ".pub-cache/git"])
                    .caution()
                    .hint("flutter pub cache clean"),
            )
            .rule(cache("fvm", "FVM Flutter version", ["fvm/versions"]).report_only().hint("fvm remove <version>")),
    ]
}
