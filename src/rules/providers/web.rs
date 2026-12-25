//! JavaScript runtimes, package managers, frameworks and browsers for tests.

use crate::rules::Category::{Mobile, Node};
use crate::rules::Marker::{File, Inside};
use crate::rules::builder::{Provider, Rule, artifact, cache};

pub fn providers() -> Vec<Provider> {
    vec![
        Provider::new("Node.js / npm", Node)
            .bins(["node", "npm"])
            .rule(artifact("node-modules", "node_modules", ["node_modules"]).hint("npm install"))
            .rule(cache("npm-cache", "npm cache", [".npm/_cacache"]).hint("npm cache clean --force"))
            .rule(cache("npx-cache", "npx cache", [".npm/_npx"]))
            .rule(cache("npm-logs", "npm logs", [".npm/_logs"]))
            .rule(cache("node-gyp", "node-gyp headers", ["Library/Caches/node-gyp", ".node-gyp"]))
            .rule(cache("corepack", "Corepack downloads", [".cache/node/corepack", "Library/Caches/node/corepack"]))
            .rule(cache("ts-cache", "TypeScript typings cache", ["Library/Caches/typescript"])),
        Provider::new("pnpm", Node)
            .bins(["pnpm"])
            .rule(
                cache("pnpm-store", "pnpm store", ["Library/pnpm/store", ".pnpm-store", ".local/share/pnpm/store"])
                    .hint("pnpm store prune"),
            )
            .rule(cache("pnpm-cache", "pnpm metadata cache", ["Library/Caches/pnpm"])),
        Provider::new("Yarn", Node)
            .bins(["yarn"])
            .rule(cache("yarn-cache", "Yarn cache", ["Library/Caches/Yarn", ".yarn/berry/cache", ".cache/yarn"]).hint("yarn cache clean")),
        Provider::new("Bun", Node)
            .bins(["bun"])
            .rule(cache("bun-cache", "Bun install cache", [".bun/install/cache"]).hint("bun pm cache rm"))
            .rule(cache("bun-transpiler", "Bun transpiler cache", ["Library/Caches/bun"]))
            .rule(cache("bun-build-cache", "Bun source build cache", [".bun/build-cache"])),
        Provider::new("Deno", Node).bins(["deno"]).rule(cache("deno-cache", "Deno cache", ["Library/Caches/deno"]).hint("deno clean")),
        Provider::new("Web frameworks and bundlers", Node)
            .bins(["next", "vite", "turbo", "nx", "wrangler", "vercel"])
            .rule(artifact("next", "Next.js .next", [".next"]))
            .rule(artifact("nuxt", "Nuxt / Nitro build", [".nuxt", ".output", ".nitro"]).near([
                File("nuxt.config.ts"),
                File("nuxt.config.js"),
                File("app.config.ts"),
                File("vite.config.ts"),
                File("vite.config.js"),
            ]))
            .rule(artifact(
                "js-tool-caches",
                "JS tool cache",
                [
                    ".turbo",
                    ".svelte-kit",
                    ".parcel-cache",
                    ".angular",
                    ".docusaurus",
                    ".astro",
                    ".vite",
                    ".vinxi",
                    ".tanstack",
                    ".rsbuild",
                    ".rspack-cache",
                    ".rpt2_cache",
                    ".nyc_output",
                    ".swc",
                    ".contentlayer",
                    ".cache-loader",
                ],
            ))
            // Only the build halves: `.vercel/project.json` links the project, `.wrangler/state` holds local databases.
            .rule(artifact("vercel-output", "Vercel build output", ["output"]).near([Inside(".vercel")]))
            .rule(artifact("wrangler-tmp", "Wrangler temp files", ["tmp"]).near([Inside(".wrangler")]))
            .rule(artifact("nx-cache", "Nx cache", ["cache"]).near([Inside(".nx")]).hint("nx reset"))
            .rule(
                artifact("js-dist", "JS build output", ["dist", "build", "out", "storybook-static", "coverage"])
                    .near([File("package.json")])
                    .caution(),
            )
            .rule(artifact("serverless", "Serverless build output", [".serverless", ".aws-sam", "cdk.out"]))
            .rule(cache("turbo-cache", "Turborepo cache", ["Library/Caches/turbo"])),
        Provider::new("Electron", Node).bins(["electron", "electron-builder"]).rule(cache(
            "electron",
            "Electron downloads",
            ["Library/Caches/electron", "Library/Caches/electron-builder"],
        )),
        Provider::new("Test browsers (Playwright, Puppeteer, Cypress)", Node)
            .bins(["playwright", "cypress"])
            .rule(
                cache("playwright", "Playwright browsers", ["Library/Caches/ms-playwright"])
                    .caution()
                    .hint("npx playwright uninstall --all"),
            )
            .rule(cache("puppeteer", "Puppeteer browsers", [".cache/puppeteer"]).caution())
            .rule(cache("cypress", "Cypress binaries", ["Library/Caches/Cypress"]).hint("cypress cache clear"))
            .rule(cache("selenium", "Selenium drivers", [".cache/selenium", ".wdm"])),
        Provider::new("Prisma", Node).bins(["prisma"]).rule(cache("prisma", "Prisma engines", [".cache/prisma"])),
        Provider::new("HyperFrames", Node).bins(["hyperframes"]).rule(cache(
            "hyperframes",
            "HyperFrames cache",
            [
                ".cache/hyperframes/chrome",
                ".cache/hyperframes/fonts",
                ".cache/hyperframes/node-compile-cache",
                ".cache/hyperframes/registry",
            ],
        )),
        Provider::new("React Native / Expo", Mobile)
            .bins(["eas", "expo"])
            .rule(artifact("expo-project", "Expo .expo", [".expo"]).near([File("app.json"), File("app.config.ts"), File("app.config.js")]))
            .rule(cache("react-native", "React Native downloads", ["Library/Caches/ReactNative"]))
            .rule(cache(
                "expo-cache",
                "Expo Go and simulator apps",
                [
                    ".expo/ios-simulator-app-cache",
                    ".expo/android-apk-cache",
                    ".expo/expo-go",
                    ".expo/schema-cache",
                    ".expo/versions-cache",
                    ".expo/native-modules-cache",
                    ".expo/template-cache",
                ],
            )),
    ]
}
