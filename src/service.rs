use serde::Serialize;

pub struct LocalService;

#[derive(Serialize)]
pub struct Capabilities {
    product: &'static str,
    api_version: &'static str,
    read_source: &'static str,
    datasets: &'static [&'static str],
    operations: &'static [&'static str],
}

#[derive(Serialize)]
pub struct Example {
    id: &'static str,
    label: &'static str,
}

impl LocalService {
    pub fn capabilities(&self) -> Capabilities {
        Capabilities {
            product: env!("CARGO_PKG_NAME"),
            api_version: "v1",
            read_source: "local",
            datasets: &["examples"],
            operations: &["getCapabilities", "listExamples"],
        }
    }

    pub fn list_examples(&self) -> &'static [Example] {
        &[
            Example {
                id: "alpha",
                label: "Local example A",
            },
            Example {
                id: "beta",
                label: "Local example B",
            },
        ]
    }
}
