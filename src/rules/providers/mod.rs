//! Every tool devblob knows, one file per ecosystem. To add a tool, add a `Provider` to the file it
//! belongs to; the scanner, the CLI, the dashboard and `devblob tools` pick it up from here.

mod apple;
mod containers;
mod editors;
mod games;
mod infra;
mod jvm;
mod langs;
mod ml;
mod native;
mod python;
mod web;

use super::builder::Provider;

pub fn all() -> Vec<Provider> {
    [
        native::providers(),
        web::providers(),
        python::providers(),
        jvm::providers(),
        apple::providers(),
        langs::providers(),
        containers::providers(),
        infra::providers(),
        ml::providers(),
        editors::providers(),
        games::providers(),
    ]
    .into_iter()
    .flatten()
    .collect()
}
